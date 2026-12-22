//! What chat agents cost today, by profile, as the agents report it (ACP's
//! `usage_update` cost of a session, in USD): for a profile's daily limit.
//! Kept in `spend.json` next to the state; a session's cost is counted by
//! what it grew since last seen, so one that ran while no window was open
//! is counted when a window sees it again. Each day's is kept too, by the
//! task's folder and profile, for a project's Insights: the last days only.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use ideae_core::acp::thread::Tokens;
use serde::{Deserialize, Serialize};

/// Sessions remembered, the last ones: their cost grows from there.
const SESSIONS_KEPT: usize = 500;
/// Days of history kept.
const DAYS_KEPT: u64 = 120;

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
struct Book {
    /// The day (UTC, days since 1970) the totals are of.
    day: u64,
    by_profile: BTreeMap<String, f64>,
    /// A session's cost when last seen, and when (for keeping the last).
    seen: BTreeMap<String, (f64, u64)>,
    /// By day: by the task's folder and profile (`folder\nprofile`).
    days: BTreeMap<u64, BTreeMap<String, f64>>,
    /// The same of tokens: a session's when last seen, and each day's by
    /// folder, profile and model (`folder\nprofile\nmodel`).
    seen_tokens: BTreeMap<String, (Tokens, u64)>,
    token_days: BTreeMap<u64, BTreeMap<String, Tokens>>,
}

/// The sessions seen longest ago make room.
fn keep_last<T>(seen: &mut BTreeMap<String, (T, u64)>) {
    while seen.len() > SESSIONS_KEPT {
        let Some(oldest) = seen.iter().min_by_key(|(_, (_, at))| *at).map(|(k, _)| k.clone()) else { return };
        seen.remove(&oldest);
    }
}

fn path() -> std::path::PathBuf {
    crate::state::state_dir().join("spend.json")
}

fn today() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400)
}

fn book() -> &'static Mutex<Book> {
    static BOOK: OnceLock<Mutex<Book>> = OnceLock::new();
    BOOK.get_or_init(|| {
        let book = if cfg!(test) { None } else { std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()) };
        Mutex::new(book.unwrap_or_default())
    })
}

/// Read off the thread that asks first.
pub fn preload() {
    std::thread::spawn(|| {
        let _ = book();
    });
}

/// A session of `profile` in the task at `root` now costs `cost` (USD,
/// all of it so far): its growth is added to today's. Returns today's
/// total for the profile.
pub fn record(profile: &str, session: &str, cost: f64, root: &std::path::Path) -> f64 {
    let mut book = book().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let day = today();
    if book.day != day {
        book.day = day;
        book.by_profile.clear();
    }
    let before = book.seen.get(session).map_or(0.0, |(c, _)| *c);
    // Less than before: the agent counts it anew (a new session of that id).
    let grown = if cost >= before { cost - before } else { cost };
    book.seen.insert(session.to_string(), (cost, day));
    keep_last(&mut book.seen);
    if grown > 0.0 {
        *book.days.entry(day).or_default().entry(format!("{}\n{profile}", root.display())).or_default() += grown;
        let first = day.saturating_sub(DAYS_KEPT);
        book.days.retain(|d, _| *d >= first);
    }
    let total = book.by_profile.entry(profile.to_string()).or_default();
    *total += grown;
    let total = *total;
    if grown > 0.0 && !cfg!(test) {
        let copy = book.clone();
        std::thread::spawn(move || write(&copy));
    }
    total
}

/// A session has used `tokens` so far, all told, of `model` now: their
/// growth is counted for today. Not where the agent keeps a transcript of
/// its own that is counted (`own`, Claude Code's under its ACP adapter).
pub fn record_tokens(profile: &str, session: &str, model: &str, tokens: Tokens, root: &std::path::Path, own: impl FnOnce() -> Option<PathBuf>) {
    let mut book = book().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let day = today();
    let before = book.seen_tokens.get(session).map_or_else(Tokens::default, |(t, _)| *t);
    if before == tokens {
        return;
    }
    book.seen_tokens.insert(session.to_string(), (tokens, day));
    keep_last(&mut book.seen_tokens);
    drop(book);
    let own = own();
    let fell = tokens.input < before.input || tokens.output < before.output || tokens.cache_read < before.cache_read || tokens.cache_write < before.cache_write;
    let mut grown = tokens;
    if !fell {
        grown.take_back(&before);
    }
    let key = format!("{}\n{profile}\n{model}", root.display());
    let count = move || {
        if own.is_some_and(|file| file.is_file()) {
            return;
        }
        let mut book = self::book().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        book.token_days.entry(day).or_default().entry(key).or_default().add(&grown);
        let first = day.saturating_sub(DAYS_KEPT);
        book.token_days.retain(|d, _| *d >= first);
        let copy = book.clone();
        drop(book);
        if !cfg!(test) {
            write(&copy);
        }
    };
    if cfg!(test) { count() } else { drop(std::thread::spawn(count)) }
}

/// The session's total begins anew: what comes next is counted whole.
pub fn forget_tokens(session: &str) {
    book().lock().unwrap_or_else(std::sync::PoisonError::into_inner).seen_tokens.remove(session);
}

/// Tokens chat agents of the tasks `mine` says are a project's used, by
/// day, profile and model (empty where the agent does not say).
pub fn tokens_by_day(mine: impl Fn(&std::path::Path) -> bool) -> Vec<(u32, String, String, Tokens)> {
    let book = book().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut out = Vec::new();
    for (day, by) in &book.token_days {
        for (key, tokens) in by {
            let mut parts = key.rsplitn(3, '\n');
            let (Some(model), Some(profile), Some(root)) = (parts.next(), parts.next(), parts.next()) else { continue };
            if mine(std::path::Path::new(root)) {
                out.push((*day as u32, profile.to_string(), model.to_string(), *tokens));
            }
        }
    }
    out
}

/// What `profile` has cost today.
pub fn spent_today(profile: &str) -> f64 {
    let book = book().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if book.day != today() {
        return 0.0;
    }
    book.by_profile.get(profile).copied().unwrap_or(0.0)
}

/// What chat agents of the tasks `mine` says are a project's cost, by
/// day and profile.
pub fn by_day(mine: impl Fn(&std::path::Path) -> bool) -> Vec<(u32, String, f64)> {
    let book = book().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut out = Vec::new();
    for (day, by) in &book.days {
        for (key, usd) in by {
            let Some((root, profile)) = key.rsplit_once('\n') else { continue };
            if mine(std::path::Path::new(root)) {
                out.push((*day as u32, profile.to_string(), *usd));
            }
        }
    }
    out
}

fn write(book: &Book) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Ok(json) = serde_json::to_vec(book) else { return };
    let _ = ideae_core::fsx::write_atomic(&path(), &json);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_session_counts_what_it_grew() {
        let profile = format!("p{}", std::process::id());
        let start = super::spent_today(&profile);
        let root = std::path::Path::new("/w/spend-test");
        super::record(&profile, "s1", 0.10, root);
        super::record(&profile, "s1", 0.25, root);
        // Seen again later, unchanged: nothing more.
        super::record(&profile, "s1", 0.25, root);
        let total = super::record(&profile, "s2", 0.05, root);
        assert!((total - start - 0.30).abs() < 1e-9, "{total}");
        let days = super::by_day(|r| r == root);
        let mine: f64 = days.iter().filter(|(_, p, _)| *p == profile).map(|(_, _, usd)| usd).sum();
        assert!((mine - 0.30).abs() < 1e-9, "{days:?}");
        assert!(super::by_day(|r| r == std::path::Path::new("/elsewhere")).is_empty());
    }

    #[test]
    fn a_session_s_tokens_are_counted_once() {
        use super::{Tokens, record_tokens, tokens_by_day};
        let root = std::path::Path::new("/w/spend-tokens");
        let t = |input, output| Tokens { input, output, ..Tokens::default() };
        record_tokens("p", "ts1", "small", t(100, 10), root, || None);
        record_tokens("p", "ts1", "small", t(100, 10), root, || None);
        record_tokens("p", "ts1", "big", t(150, 30), root, || None);
        // Its count begun anew: all of it is new.
        record_tokens("p", "ts1", "big", t(20, 2), root, || None);
        // The same session under a new journal: whole, though it is more than before.
        super::forget_tokens("ts1");
        record_tokens("p", "ts1", "big", t(30, 8), root, || None);
        // Kept by the agent's own transcript: counted from there.
        record_tokens("p", "ts2", "big", t(900, 900), root, || std::env::current_exe().ok());
        let days: Vec<_> = tokens_by_day(|r| r == root).into_iter().map(|(_, p, m, t)| (p, m, t)).collect();
        assert_eq!(days, [("p".into(), "big".into(), t(100, 30)), ("p".into(), "small".into(), t(100, 10))]);
    }

    #[test]
    fn a_book_of_before_is_read() {
        let book: super::Book = serde_json::from_str(r#"{"day":20000,"by_profile":{"p":0.5},"seen":{"s":[0.5,20000]},"days":{"20000":{"/w\np":0.5}}}"#).unwrap();
        assert_eq!((book.by_profile["p"], book.seen["s"].0, book.token_days.len()), (0.5, 0.5, 0));
    }
}
