//! Production connections: a safety catch on what writes. What only reads runs
//! at once, in a session the server itself keeps read-only; anything else asks
//! first, and then that one connection is open for a while and locks again by
//! itself. It keeps a statement from changing production by mistake; it is no
//! secret, and keeps nothing from a program that has the connection's login.

use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};

use super::config::{self, Connection, Driver};

pub const LOCKED: &str = "Production is locked: only what reads runs until you unlock it";
/// How long a production connection stays unlocked; [`MANUAL`] until it is locked again by hand.
pub const MINUTES: [u32; 7] = [5, 10, 15, 30, 60, 120, MANUAL];
pub const MANUAL: u32 = 0;
/// Requests of `.http` files to a production environment: no connection, unlocked as one of their own.
pub const HTTP: &str = "http:production";

/// When it locks again by itself, and the same moment on the clock, to show; none when unlocked by hand.
type Until = Option<(Instant, SystemTime)>;

/// What is unlocked, by the connection's id.
static OPEN: Mutex<BTreeMap<String, Until>> = Mutex::new(BTreeMap::new());

/// What is unlocked now. Both clocks are asked: `Instant` stands still while
/// the machine sleeps, the wall clock does not.
fn open_now<T>(read: impl FnOnce(&mut BTreeMap<String, Until>) -> T) -> T {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    open.retain(|_, until| !until.is_some_and(|(until, clock)| Instant::now() >= until || SystemTime::now() >= clock));
    read(&mut open)
}

pub fn is_open(id: &str) -> bool {
    open_now(|open| open.contains_key(id))
}

fn said(until: Until) -> String {
    match until {
        Some((_, clock)) => format!("until {}", crate::local_time::hour_minute(clock)),
        None => "until you lock it".into(),
    }
}

/// While unlocked, until when: "until 14:30", or until it is locked by hand.
pub fn unlocked_until(id: &str) -> Option<String> {
    open_now(|open| open.get(id).copied()).map(said)
}

/// One that is unlocked, as the title bar and Settings tell it.
pub struct Opened {
    pub id: String,
    pub name: String,
    /// "until 14:30", or until locked by hand.
    pub until: String,
}

/// All that is unlocked, by name.
pub fn opened() -> Vec<Opened> {
    let open = open_now(|open| open.iter().map(|(id, until)| (id.clone(), *until)).collect::<Vec<_>>());
    let name = |id: &str| if id == HTTP { "Production requests".to_string() } else { config::find(id).map_or_else(|| "Production".to_string(), |c| c.name) };
    let mut opened: Vec<Opened> = open.into_iter().map(|(id, until)| Opened { name: name(&id), until: said(until), id }).collect();
    opened.sort_by_cached_key(|o| o.name.to_lowercase());
    opened
}

/// The same in a few words: the one by its name, several by their number.
pub fn unlocked() -> Option<String> {
    match opened().as_slice() {
        [] => None,
        [one] => Some(format!("{} unlocked {}", one.name, one.until)),
        several => Some(format!("{} production connections unlocked", several.len())),
    }
}

/// How long an unlock lasts, as a choice says it: "10 min", "1 h", "Manual".
pub fn lasts_label(minutes: u32) -> String {
    match minutes {
        MANUAL => "Manual".into(),
        m if m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{m} min"),
    }
}

/// For how long an unlock lasts, in a sentence: "for 10 minutes", "until you lock it".
pub fn lasts() -> String {
    lasts_for(config::production_minutes())
}

/// For `minutes` (or [`MANUAL`]), in a sentence.
pub fn lasts_for(minutes: u32) -> String {
    match minutes {
        MANUAL => "until you lock it again".into(),
        60 => "for an hour".into(),
        m if m % 60 == 0 => format!("for {} hours", m / 60),
        m => format!("for {m} minutes"),
    }
}

/// How long until the next of them locks again by itself.
pub fn left() -> Option<Duration> {
    open_now(|open| open.values().flatten().map(|(until, clock)| until.saturating_duration_since(Instant::now()).min(clock.duration_since(SystemTime::now()).unwrap_or_default())).min())
}

pub(super) fn unlock_for(id: &str, lasts: Option<Duration>) {
    let until = lasts.map(|lasts| (Instant::now() + lasts, SystemTime::now() + lasts));
    open_now(|open| open.insert(id.to_string(), until));
}

/// This connection unlocked for the time chosen, or until locked by hand. Each start of the app is locked.
pub fn unlock(id: &str) {
    let minutes = config::production_minutes();
    unlock_for(id, (minutes != MANUAL).then(|| Duration::from_secs(u64::from(minutes) * 60)));
}

pub fn lock(id: &str) {
    open_now(|open| open.remove(id));
    LOCKS.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

pub fn lock_all() {
    open_now(BTreeMap::clear);
    LOCKS.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// Times production was locked by hand: an [`Unlock`] of before such a lock is over.
static LOCKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Production unlocked for one task's agent queries alone (`task/db_ask.rs`), each still shown first: for the time
/// production's unlock lasts, until the task locks it or ends, or production is locked by hand. The rest of the app
/// stays locked.
#[derive(Clone, Copy, Debug)]
pub struct Unlock {
    until: Option<(Instant, SystemTime)>,
    locks: u64,
}

impl Unlock {
    pub fn now() -> Self {
        let minutes = config::production_minutes();
        let lasts = (minutes != MANUAL).then(|| Duration::from_secs(u64::from(minutes) * 60));
        Self { until: lasts.map(|lasts| (Instant::now() + lasts, SystemTime::now() + lasts)), locks: LOCKS.load(std::sync::atomic::Ordering::Acquire) }
    }

    pub fn is_open(&self) -> bool {
        self.locks == LOCKS.load(std::sync::atomic::Ordering::Acquire) && !self.until.is_some_and(|(until, clock)| Instant::now() >= until || SystemTime::now() >= clock)
    }

    /// How long until it locks by itself; none when it lasts until locked.
    pub fn left(&self) -> Option<Duration> {
        self.until.map(|(until, clock)| until.saturating_duration_since(Instant::now()).min(clock.duration_since(SystemTime::now()).unwrap_or_default()))
    }

    /// "until 14:30", or "until you lock it".
    pub fn until(&self) -> String {
        match self.until {
            Some((_, clock)) => format!("until {}", crate::local_time::hour_minute(clock)),
            None => "until you lock it".into(),
        }
    }
}

/// Whether what writes may go to this connection now. Its profile as it is
/// now, not as it was when a session took its copy.
pub fn may_write(connection: &Connection) -> Result<(), String> {
    let production = config::find(&connection.id).map_or(connection.production, |now| now.production);
    if production && !is_open(&connection.id) { Err(LOCKED.into()) } else { Ok(()) }
}

/// Whether this statement may go to this connection now.
pub fn may_run(connection: &Connection, sql: &str) -> Result<(), String> {
    may_write(connection).or_else(|locked| if reads(sql, connection.driver) { Ok(()) } else { Err(locked) })
}

/// Whether a statement only reads. What is not known to counts as a write.
pub fn reads(sql: &str, driver: Driver) -> bool {
    match driver {
        Driver::Redis => super::redis_backend::reads(sql),
        // Neither which database is used nor taking back changes anything in one.
        _ => harmless(sql) || super::for_agents::only_reads(sql, driver).is_ok(),
    }
}

/// `USE x`, and a `ROLLBACK` of this session's own: `ROLLBACK PREPARED` throws away another's, read-only or not.
fn harmless(sql: &str) -> bool {
    let words = super::statement::top_words(sql);
    let one = !sql.trim().trim_end_matches(';').contains(';') && !["/*!", "/*M!", "/*m!"].iter().any(|c| sql.contains(c));
    one && match words.first().map(String::as_str) {
        Some("use") => true,
        Some("rollback") => !words.iter().any(|w| w == "prepared"),
        _ => false,
    }
}

/// Tests that lock or unlock hold this: the state is the process's.
#[cfg(test)]
pub static TESTS: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_runs_only_while_unlocked_and_locks_again_on_time() {
        let _one = TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let connection = |production| Connection {
            id: "c".into(),
            name: "c".into(),
            driver: Default::default(),
            host: "h".into(),
            port: 1,
            user: String::new(),
            database: None,
            bastion: None,
            ssh: None,
            tls: Default::default(),
            color: None,
            production,
            agents: false,
            mask: None,
            masked_columns: None,
            password_ref: None,
            keyring_left: false,
            seen: Default::default(),
        };
        lock_all();
        assert_eq!(may_write(&connection(true)), Err(LOCKED.into()));
        assert_eq!(may_write(&connection(false)), Ok(()));
        // What reads runs all the same; what is not known to read does not.
        let locked = connection(true);
        for sql in ["select 1", "with a as (select 1) select * from a", "show tables", "explain select 1", "use app;", "rollback", "select * from t where a like '%delete%'"] {
            assert_eq!(may_run(&locked, sql), Ok(()), "{sql}");
        }
        for sql in ["delete from t where id = 1", "with a as (delete from t) select 1", "select 1 into t2", "select * from t for update", "call p()", "set x = 1", "use app; drop table t", "drop table t"] {
            assert!(may_run(&locked, sql).is_err() && may_run(&connection(false), sql).is_ok(), "{sql}");
        }
        unlock_for("other", Some(Duration::from_secs(60)));
        assert_eq!(may_write(&connection(true)), Err(LOCKED.into()), "another's unlock is not its own");
        unlock_for("c", None);
        assert_eq!(opened().into_iter().map(|o| o.id).collect::<Vec<_>>(), ["c", "other"]);
        lock("c");
        assert_eq!(opened().into_iter().map(|o| o.id).collect::<Vec<_>>(), ["other"], "one locked, the other as it was");
        lock("other");
        unlock_for("c", Some(Duration::from_secs(60)));
        assert!(may_write(&connection(true)).is_ok() && left().is_some());
        unlock_for("c", Some(Duration::ZERO));
        assert_eq!(may_write(&connection(true)), Err(LOCKED.into()));
        // By hand: open with no end, until locked.
        unlock_for("c", None);
        assert!(may_write(&connection(true)).is_ok() && left().is_none());
        assert_eq!(unlocked_until("c").as_deref(), Some("until you lock it"));
        lock_all();
        assert_eq!(may_write(&connection(true)), Err(LOCKED.into()));
        assert_eq!((lasts_label(5), lasts_label(60), lasts_label(120), lasts_label(MANUAL)), ("5 min".into(), "1 h".into(), "2 h".into(), "Manual".into()));
    }

    /// A task's unlock for its agent queries opens nothing else, and ends with its time or a lock by hand.
    #[test]
    fn a_task_s_unlock_is_its_own() {
        let _one = TESTS.lock().unwrap_or_else(|e| e.into_inner());
        lock_all();
        let unlock = Unlock::now();
        assert!(unlock.is_open() && !is_open("c"), "production stays locked for the rest");
        let over = Unlock { until: Some((Instant::now(), SystemTime::now())), ..unlock };
        assert!(!over.is_open(), "its time is up");
        lock_all();
        assert!(!unlock.is_open(), "locked by hand: every task's too");
    }

    #[test]
    fn only_this_session_s_rollback_goes_by_itself() {
        for sql in ["ROLLBACK", "rollback work;", "ROLLBACK TO SAVEPOINT a", "USE shop"] {
            assert!(reads(sql, Driver::Postgres), "{sql}");
        }
        for sql in ["ROLLBACK PREPARED 'order-42'", "rollback /* x */ prepared 'a'", "ROLLBACK; DELETE FROM t", "ROLLBACK /*! AND CHAIN */"] {
            assert!(!reads(sql, Driver::Postgres), "{sql}");
        }
    }
}
