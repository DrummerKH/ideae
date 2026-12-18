//! KeePass files left open for a while once their master password is given, as production is unlocked for a while
//! (`guard.rs`): the master password held in memory for the time the user chose (Settings, Databases), never
//! written anywhere; the file itself read again each time, so what KeePass changed in it is seen at once. Locked by
//! hand (production's Lock locks them too), when its time is up (the wall clock asked as well: time passes while the
//! machine sleeps), and with the app. Asked each time, nothing is held.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use zeroize::Zeroizing;

use crate::db::guard::{self, MANUAL};

/// Nothing held: its master password asked each time it is needed.
pub const EACH_TIME: u32 = u32::MAX;
/// How long a file stays open: asked each time, minutes, or until locked by hand ([`MANUAL`]).
pub const MINUTES: [u32; 8] = [EACH_TIME, 5, 10, 15, 30, 60, 120, MANUAL];
pub const DEFAULT: u32 = 10;

struct Open {
    file: PathBuf,
    master: Zeroizing<String>,
    /// When it locks by itself, and the same moment on the clock; none while open until locked by hand.
    until: Option<(Instant, SystemTime)>,
}

static OPEN: Mutex<Vec<Open>> = Mutex::new(Vec::new());

/// Those open now: one whose time is up is gone, and its master password with it.
fn open() -> MutexGuard<'static, Vec<Open>> {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    open.retain(|o| !o.until.is_some_and(|(until, clock)| Instant::now() >= until || SystemTime::now() >= clock));
    open
}

/// The master password of `file`, while it is open.
pub fn master(file: &Path) -> Option<Zeroizing<String>> {
    open().iter().find(|o| o.file == file).map(|o| o.master.clone())
}

pub fn is_open(file: &Path) -> bool {
    open().iter().any(|o| o.file == file)
}

/// `file` left open with `master` for `minutes` (one of [`MINUTES`]); false, nothing held, when it is asked each time.
pub fn hold(file: &Path, master: &str, minutes: u32) -> bool {
    let lasts = match minutes {
        EACH_TIME => return false,
        MANUAL => None,
        m => Some(Duration::from_secs(u64::from(m) * 60)),
    };
    hold_for(file, master, lasts);
    true
}

pub(super) fn hold_for(file: &Path, master: &str, lasts: Option<Duration>) {
    let until = lasts.map(|lasts| (Instant::now() + lasts, SystemTime::now() + lasts));
    let mut open = open();
    open.retain(|o| o.file != file);
    open.push(Open { file: file.to_path_buf(), master: Zeroizing::new(master.to_string()), until });
}

pub fn lock(file: &Path) {
    open().retain(|o| o.file != file);
}

pub fn lock_all() {
    open().clear();
}

/// The files open now, each with until when on the clock (none: until locked by hand): what the window shows.
pub fn files() -> Vec<(PathBuf, Option<SystemTime>)> {
    open().iter().map(|o| (o.file.clone(), o.until.map(|(_, clock)| clock))).collect()
}

/// How long until the first of them locks by itself.
pub fn left() -> Option<Duration> {
    open().iter().filter_map(|o| o.until).map(|(until, clock)| until.saturating_duration_since(Instant::now()).min(clock.duration_since(SystemTime::now()).unwrap_or_default())).min()
}

/// "until 14:30", or "until you lock it".
pub fn until(clock: Option<SystemTime>) -> String {
    match clock {
        Some(clock) => format!("until {}", crate::local_time::hour_minute(clock)),
        None => "until you lock it".into(),
    }
}

/// How long a file stays open, as a choice says it: "Each time", "10 min", "Manual".
pub fn lasts_label(minutes: u32) -> String {
    if minutes == EACH_TIME { "Each time".into() } else { guard::lasts_label(minutes) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_stays_open_for_its_time_and_no_longer() {
        let (a, b, c) = (Path::new("/open/a.kdbx"), Path::new("/open/b.kdbx"), Path::new("/open/c.kdbx"));
        assert!(!hold(a, "m", EACH_TIME) && master(a).is_none(), "asked each time: nothing held");
        hold_for(a, "ma", Some(Duration::from_secs(60)));
        hold_for(b, "mb", None);
        assert_eq!(master(a).as_deref().map(String::as_str), Some("ma"));
        assert!(is_open(b) && left().is_some_and(|left| left <= Duration::from_secs(60)));
        assert!(files().iter().any(|(file, until)| file == b && until.is_none()), "open until locked by hand");
        hold_for(c, "mc", Some(Duration::ZERO));
        assert!(master(c).is_none(), "its time is up: gone");
        hold_for(a, "again", Some(Duration::from_secs(60)));
        assert_eq!(master(a).as_deref().map(String::as_str), Some("again"), "given again: replaced, not added");
        lock(a);
        assert!(!is_open(a) && is_open(b));
        lock(b);
        assert!(!is_open(b));
        assert_eq!((lasts_label(EACH_TIME), lasts_label(10), lasts_label(MANUAL)), ("Each time".into(), "10 min".into(), "Manual".into()));
    }
}
