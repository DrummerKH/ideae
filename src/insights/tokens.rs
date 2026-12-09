//! What a project's agents used, by day and by model: tokens from their
//! transcripts (each answer's `usage`), read on from where the last read
//! stopped; money as the agents reported it (ACP's, acp/spend.rs) or, for
//! an agent billed by the token, tokens × a price from the table below
//! (an estimate, marked ≈). A subscription's tokens cost nothing more.

use std::collections::BTreeMap;
use std::io::{BufRead as _, Read as _, Seek as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Bumped when what is read changes: an index of before is read again.
const VERSION: u32 = 2;
/// The tail of what was read, hashed: unchanged, a grown file is read on.
const TAIL: u64 = 4096;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Tokens {
    pub input: u64,
    pub cache_write: u64,
    /// Of `cache_write`, what is kept an hour (Claude Code's): twice the input's price, not 1.25 times.
    pub cache_write_1h: u64,
    pub cache_read: u64,
    pub output: u64,
}

impl Tokens {
    /// What is shown: what the model read anew and wrote; reads of its cache are cheap and left out.
    pub fn shown(&self) -> u64 {
        self.input + self.cache_write + self.output
    }

    fn add(&mut self, other: &Tokens, sign: bool) {
        let f = |a: &mut u64, b: u64| *a = if sign { *a + b } else { a.saturating_sub(b) };
        f(&mut self.input, other.input);
        f(&mut self.cache_write, other.cache_write);
        f(&mut self.cache_write_1h, other.cache_write_1h);
        f(&mut self.cache_read, other.cache_read);
        f(&mut self.output, other.output);
    }
}

/// A transcript as last read.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Entry {
    len: u64,
    mtime: u64,
    offset: u64,
    tail: u64,
    /// An answer is written again as it grows: its last copy counts.
    last_id: String,
    last: (u32, String, Tokens),
    /// By day (since 1970, UTC), by model.
    pub days: BTreeMap<u32, BTreeMap<String, Tokens>>,
}

impl Entry {
    fn line(&mut self, line: &str) {
        if !line.contains("\"usage\"") {
            return;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return };
        let message = &v["message"];
        let u = &message["usage"];
        if v["type"] != "assistant" || !u.is_object() {
            return;
        }
        let Some(model) = message["model"].as_str().filter(|m| !m.starts_with('<')) else { return };
        let n = |key: &str| u[key].as_u64().unwrap_or(0);
        let cache_write_1h = u["cache_creation"]["ephemeral_1h_input_tokens"].as_u64().unwrap_or(0);
        let tokens = Tokens { input: n("input_tokens"), cache_write: n("cache_creation_input_tokens"), cache_write_1h, cache_read: n("cache_read_input_tokens"), output: n("output_tokens") };
        // Fast mode is priced apart: its answers counted as a model of their own.
        let model = if u["speed"] == "fast" { format!("{model} {FAST}") } else { model.to_string() };
        let model = model.as_str();
        let Some(at) = v["timestamp"].as_str().and_then(crate::usage::epoch) else { return };
        let day = (at / 86_400) as u32;
        let id = message["id"].as_str().unwrap_or_default();
        if !id.is_empty() && id == self.last_id {
            let (d, m, before) = self.last.clone();
            if let Some(t) = self.days.get_mut(&d).and_then(|by| by.get_mut(&m)) {
                t.add(&before, false);
            }
        }
        self.days.entry(day).or_default().entry(model.to_string()).or_default().add(&tokens, true);
        self.last_id = id.to_string();
        self.last = (day, model.to_string(), tokens);
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Index {
    version: u32,
    pub files: BTreeMap<PathBuf, Entry>,
}

fn hash_tail(file: &mut std::fs::File, offset: u64) -> u64 {
    let from = offset.saturating_sub(TAIL);
    let mut bytes = vec![0; (offset - from) as usize];
    if file.seek(std::io::SeekFrom::Start(from)).is_err() || file.read_exact(&mut bytes).is_err() {
        return 0;
    }
    ideae_core::sessions::hash(&bytes)
}

fn read_on(path: &Path, entry: &mut Entry) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    if entry.len == meta.len() && entry.mtime == mtime {
        return Ok(());
    }
    if meta.len() < entry.offset || hash_tail(&mut file, entry.offset) != entry.tail {
        *entry = Entry::default();
    }
    file.seek(std::io::SeekFrom::Start(entry.offset))?;
    let mut reader = std::io::BufReader::new(&mut file);
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        // A line still being written is read when it is whole.
        if read == 0 || !line.ends_with('\n') {
            break;
        }
        entry.offset += read as u64;
        entry.line(line.trim_end());
    }
    drop(reader);
    entry.tail = hash_tail(&mut file, entry.offset);
    (entry.len, entry.mtime) = (meta.len(), mtime);
    Ok(())
}

/// The index at `file`, brought up to date with `transcripts`, those gone
/// left out, and written back. Not for the UI thread.
pub fn update(file: &Path, transcripts: &[PathBuf]) -> Index {
    let mut index: Index = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(|i: &Index| i.version == VERSION).unwrap_or_default();
    index.version = VERSION;
    index.files.retain(|path, _| transcripts.contains(path));
    for path in transcripts {
        let entry = index.files.entry(path.clone()).or_default();
        if read_on(path, entry).is_err() {
            index.files.remove(path);
        }
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(bytes) = serde_json::to_vec(&index) {
        let tmp = file.with_extension("tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, file);
        }
    }
    index
}

/// A model's price, USD per million tokens: input, output, a read of the
/// cache. A write to the cache is 1.25 times the input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
}

/// Anthropic's list prices, by a part of the model's id; the first that
/// matches. None: not known here, so not estimated.
pub fn price(model: &str) -> Option<Price> {
    const TABLE: &[(&str, f64, f64, f64)] = &[
        ("fable-5-2", 8., 40., 0.20),
        ("mythos-5-2", 8., 40., 0.20),
        ("fable-5-1", 10., 50., 0.25),
        ("mythos-5-1", 10., 50., 0.25),
        ("fable-5", 10., 50., 1.0),
        ("mythos-5", 10., 50., 1.0),
        ("opus-5-5", 4., 20., 0.20),
        ("opus-5", 5., 25., 0.50),
        ("opus-4-8", 5., 25., 0.50),
        ("opus-4-7", 5., 25., 0.50),
        ("opus-4-6", 5., 25., 0.50),
        ("opus-4-5", 5., 25., 0.50),
        ("opus-4", 15., 75., 1.50),
        ("opus-3", 15., 75., 1.50),
        ("sonnet-5-5", 2., 10., 0.10),
        ("sonnet-5", 2., 10., 0.20),
        ("sonnet", 3., 15., 0.30),
        ("haiku-5-5", 0.10, 0.50, 0.01),
        ("haiku-4-5", 1., 5., 0.10),
        ("haiku-3-5", 0.80, 4., 0.08),
        ("haiku-3", 0.25, 1.25, 0.03),
    ];
    let model = model.to_lowercase();
    // `claude-3-5-sonnet-…` names the family last: as `sonnet-3-5`.
    TABLE.iter().find(|(part, ..)| model.contains(part)).map(|&(_, input, output, cache_read)| Price { input, output, cache_read })
}

/// What a model's answers in fast mode are named by, after its id.
pub const FAST: &str = "fast";

/// What `tokens` of `model` cost by the table; None when its price is not
/// known. A write to the cache is 1.25 times the input's price for five
/// minutes, twice for an hour; fast mode a multiple of the whole.
pub fn estimate(model: &str, tokens: &Tokens) -> Option<f64> {
    let p = price(model)?;
    let m = |n: u64| n as f64 / 1e6;
    let hour = tokens.cache_write_1h.min(tokens.cache_write);
    let writes = m(tokens.cache_write - hour) * p.input * 1.25 + m(hour) * p.input * 2.;
    let usd = m(tokens.input) * p.input + writes + m(tokens.cache_read) * p.cache_read + m(tokens.output) * p.output;
    // Six times on Opus 4.6, where it began; twice since (Opus 5, 5.5, Fable 5.2).
    let fast = if model.contains("opus-4-6") { 6. } else { 2. };
    Some(if model.ends_with(&format!(" {FAST}")) { usd * fast } else { usd })
}

/// How a transcript's agent is paid for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Billing {
    /// By the token, on an API key: estimated from the table.
    Tokens,
    /// A subscription: tokens shown, no money.
    Subscription,
}

/// One bar's part: a model's (or a chat agent's) share of a day.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub name: String,
    /// One a day, the oldest first.
    pub values: Vec<f64>,
    /// Of an estimate (tokens × price), not what was billed.
    pub estimated: bool,
}

/// The two charts of a project's last days, ready to draw: each day's
/// parts as shares of the highest day, and what its tooltip says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chart {
    pub series: Vec<Series>,
    /// Each day's total, and its parts as a share (0 to 1) of the highest
    /// day's total, in the order of `series`.
    pub days: Vec<(u32, f64, Vec<f32>)>,
    /// A line for each day: its date, its total, its parts.
    pub tips: Vec<String>,
    pub total: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Charts {
    /// Of input, cache writes and output: reads of the cache, many times
    /// more and a tenth of the price, are told apart, not drawn.
    pub tokens: Chart,
    /// The period's tokens by kind, all models.
    pub split: Tokens,
    pub money: Chart,
    /// Some of the money is an estimate.
    pub estimated: bool,
    /// Some tokens were of a subscription: no money for them.
    pub subscription: bool,
}

/// The date of a day since 1970: `2026-12-09`.
pub fn date(day: u32) -> String {
    crate::usage::stamp(u64::from(day) * 86_400).chars().take(10).collect()
}

pub fn tokens_label(n: f64) -> String {
    match n {
        n if n >= 1e9 => format!("{:.1}B", n / 1e9),
        n if n >= 1e6 => format!("{:.1}M", n / 1e6),
        n if n >= 1e3 => format!("{:.0}k", n / 1e3),
        n => format!("{n:.0}"),
    }
}

/// `in 1.2M · cache write 300k · cache read 45M · out 200k`.
pub fn split_label(t: &Tokens) -> String {
    let l = |n: u64| tokens_label(n as f64);
    format!("in {} · cache write {} · cache read {} · out {}", l(t.input), l(t.cache_write), l(t.cache_read), l(t.output))
}

pub fn money_label(usd: f64) -> String {
    if usd >= 100. { format!("${usd:.0}") } else { format!("${usd:.2}") }
}

fn chart(series: Vec<Series>, first: u32, label: fn(f64) -> String) -> Chart {
    let n = series.first().map_or(0, |s| s.values.len());
    let totals: Vec<f64> = (0..n).map(|d| series.iter().map(|s| s.values[d]).sum()).collect();
    let most = totals.iter().copied().fold(0., f64::max);
    let days = (0..n).map(|d| (first + d as u32, totals[d], series.iter().map(|s| if most > 0. { (s.values[d] / most) as f32 } else { 0. }).collect())).collect();
    let tips = (0..n)
        .map(|d| {
            let mut tip = format!("{}: {}", date(first + d as u32), label(totals[d]));
            for s in series.iter().filter(|s| s.values[d] > 0.) {
                tip.push_str(&format!("\n{}{}: {}", if s.estimated { "≈ " } else { "" }, s.name, label(s.values[d])));
            }
            tip
        })
        .collect();
    Chart { total: totals.iter().sum(), series, days, tips }
}

/// The last `days` days up to `today`: tokens by model from `index` (each
/// transcript paid for as `billing` says), money by model estimated where
/// billed by the token, and `reported`: what chat agents said they cost,
/// by day and agent.
pub fn charts(index: &Index, billing: impl Fn(&Path) -> Billing, reported: &[(u32, String, f64)], today: u32, days: u32) -> Charts {
    let first = today + 1 - days.min(today + 1);
    let n = (today + 1 - first) as usize;
    let mut tokens: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut kinds: BTreeMap<String, Vec<Tokens>> = BTreeMap::new();
    let mut split = Tokens::default();
    let mut money: BTreeMap<(String, bool), Vec<f64>> = BTreeMap::new();
    let mut subscription = false;
    for (path, entry) in &index.files {
        let paid = billing(path);
        for (&day, by) in entry.days.range(first..=today) {
            let d = (day - first) as usize;
            for (model, t) in by {
                tokens.entry(model.clone()).or_insert_with(|| vec![0.; n])[d] += t.shown() as f64;
                kinds.entry(model.clone()).or_insert_with(|| vec![Tokens::default(); n])[d].add(t, true);
                split.add(t, true);
                match paid {
                    Billing::Subscription => subscription |= t.shown() > 0,
                    Billing::Tokens => {
                        if let Some(usd) = estimate(model, t) {
                            money.entry((model.clone(), true)).or_insert_with(|| vec![0.; n])[d] += usd;
                        }
                    }
                }
            }
        }
    }
    for (day, agent, usd) in reported.iter().filter(|(day, ..)| (first..=today).contains(day)) {
        money.entry((agent.clone(), false)).or_insert_with(|| vec![0.; n])[(day - first) as usize] += usd;
    }
    let tokens: Vec<Series> = tokens.into_iter().map(|(name, values)| Series { name, values, estimated: false }).collect();
    let money: Vec<Series> = money.into_iter().filter(|(_, v)| v.iter().any(|x| *x > 0.)).map(|((name, estimated), values)| Series { name, values, estimated }).collect();
    let estimated = money.iter().any(|s| s.estimated);
    let empty = |n: usize| vec![Series { name: String::new(), values: vec![0.; n], estimated: false }];
    let tokens = if tokens.is_empty() { empty(n) } else { tokens };
    let money = if money.is_empty() { empty(n) } else { money };
    let mut tokens = chart(tokens, first, tokens_label);
    let mut money = chart(money, first, money_label);
    tokens.series.retain(|s| !s.name.is_empty());
    money.series.retain(|s| !s.name.is_empty());
    // A day's tokens by model, each by kind.
    for (d, tip) in tokens.tips.iter_mut().enumerate() {
        let mut lines = vec![format!("{}: {}", date(first + d as u32), split_label(&kinds.values().fold(Tokens::default(), |mut all, days| {
            all.add(&days[d], true);
            all
        })))];
        lines.extend(kinds.iter().filter(|(_, days)| days[d] != Tokens::default()).map(|(model, days)| format!("{model}: {}", split_label(&days[d]))));
        *tip = lines.join("\n");
    }
    Charts { tokens, split, money, estimated, subscription }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(id: &str, model: &str, at: &str, input: u64, output: u64) -> String {
        serde_json::json!({ "type": "assistant", "timestamp": at, "message": { "id": id, "model": model, "usage": { "input_tokens": input, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 1000, "output_tokens": output } } }).to_string()
    }

    #[test]
    fn tokens_are_counted_by_day_and_model_each_answer_once() {
        let dir = std::env::temp_dir().join(format!("ideae-tokens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (index_file, file) = (dir.join("i.json"), dir.join("s.jsonl"));
        let lines = [
            answer("m1", "claude-sonnet-4-6", "2026-12-08T10:00:00.000Z", 100, 10),
            // The same answer again, grown: its last copy counts.
            answer("m1", "claude-sonnet-4-6", "2026-12-08T10:00:01.000Z", 100, 50),
            answer("m2", "<synthetic>", "2026-12-08T10:00:02.000Z", 5, 5),
            answer("m3", "claude-opus-5-5", "2026-12-09T09:00:00.000Z", 2000, 200),
        ];
        std::fs::write(&file, lines.join("\n") + "\n").unwrap();
        let index = update(&index_file, std::slice::from_ref(&file));
        let days = &index.files[&file].days;
        let day = (crate::usage::epoch("2026-12-08T00:00:00Z").unwrap() / 86_400) as u32;
        assert_eq!(days[&day]["claude-sonnet-4-6"], Tokens { input: 100, cache_read: 1000, output: 50, ..Tokens::default() });
        assert_eq!(days[&day].len(), 1, "no synthetic model");
        // Grown: read on.
        use std::io::Write as _;
        writeln!(std::fs::OpenOptions::new().append(true).open(&file).unwrap(), "{}", answer("m4", "claude-opus-5-5", "2026-12-09T09:30:00.000Z", 1000, 100)).unwrap();
        let index = update(&index_file, std::slice::from_ref(&file));
        assert_eq!(index.files[&file].days[&(day + 1)]["claude-opus-5-5"].shown(), 3300);
        let reported = vec![(day + 1, "Gemini".to_string(), 0.5), (day - 40, "Gemini".to_string(), 9.)];
        let c = charts(&index, |_| Billing::Tokens, &reported, day + 1, 7);
        assert_eq!(c.tokens.days.len(), 7);
        assert_eq!(c.tokens.series.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["claude-opus-5-5", "claude-sonnet-4-6"]);
        let (_, total, parts) = &c.tokens.days[6];
        assert_eq!((*total, parts[0]), (3300., 1.0), "the highest day is full height");
        assert!(c.estimated && !c.subscription);
        assert_eq!(c.split, Tokens { input: 3100, cache_read: 3000, output: 350, ..Tokens::default() }, "kinds kept apart");
        assert!(c.tokens.tips[6].contains("claude-opus-5-5: in 3k · cache write 0 · cache read 2k · out 300"), "{}", c.tokens.tips[6]);
        let opus = estimate("claude-opus-5-5", &Tokens { input: 3000, cache_read: 2000, output: 300, ..Tokens::default() }).unwrap();
        assert!((c.money.days[6].1 - opus - 0.5).abs() < 1e-9, "the estimate and what the chat agent said: {:?}", c.money.days[6]);
        assert!(c.money.tips[6].contains("≈ claude-opus-5-5") && c.money.tips[6].contains("\nGemini: $0.50"), "{}", c.money.tips[6]);
        // On a subscription: tokens, no money.
        let c = charts(&index, |_| Billing::Subscription, &[], day + 1, 7);
        assert!(c.subscription && c.money.series.is_empty() && c.money.total == 0.);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prices_go_by_the_model_s_family() {
        assert_eq!(price("claude-opus-4-1-20250805").map(|p| p.input), Some(15.));
        assert_eq!(price("claude-opus-4-5").map(|p| p.input), Some(5.));
        assert_eq!(price("claude-sonnet-4-5-20250929").map(|p| p.output), Some(15.));
        assert_eq!(price("claude-haiku-4-5").map(|p| p.input), Some(1.));
        assert_eq!(price("glm-4.6"), None);
        // Opus 5.5: $4 in, a million written for five minutes and a million for an hour.
        let writes = Tokens { cache_write: 2_000_000, cache_write_1h: 1_000_000, ..Tokens::default() };
        assert_eq!(estimate("claude-opus-5-5", &writes), Some(4. * 1.25 + 4. * 2.));
        let out = Tokens { output: 1_000_000, ..Tokens::default() };
        assert_eq!(estimate(&format!("claude-opus-5-5 {FAST}"), &out), Some(40.), "fast mode: twice");
        assert_eq!(estimate(&format!("claude-opus-4-6 {FAST}"), &out), Some(150.), "six times where it began");
        assert_eq!(tokens_label(1_234_567.), "1.2M");
        assert_eq!(date(20_431), "2025-12-09");
    }
}
