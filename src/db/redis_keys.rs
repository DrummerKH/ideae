//! Redis's keys as the Database panel and a key's tab show them: read a
//! portion at a time with `SCAN`, a key with its type, time to live and size,
//! its value in pages, and changes of it that are made only if the server
//! still holds what was shown.
//!
//! A name or a value can be any bytes. One that is no plain text is shown as
//! `redis-cli` writes it, in quotes, and is taken back from that.

use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::HashMap,
    time::{Duration, Instant},
};

use redis::{Connection, Value};

use super::{
    backend::DbResult,
    redis_backend::{error, words},
};

/// Keys of one portion, about.
pub const PORTION: usize = 1000;
/// How long one portion is looked for: a pattern few keys have goes on from there when asked.
const LOOK_FOR: Duration = Duration::from_secs(2);
/// Entries of a hash, a list, a set or a stream read at a time.
pub const PAGE: usize = 500;
/// Bytes of a string that are read: a longer one is shown cut, and not changed here.
pub const MOST_TEXT: usize = 512 * 1024;

const CHANGED: &str = "It changed on the server since it was read: read it again, then change it";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    /// As shown ([`shown`]).
    pub name: String,
    pub kind: String,
}

/// Some keys; `next`: where the scan goes on, none at its end.
#[derive(Debug, Default)]
pub struct Portion {
    pub keys: Vec<Key>,
    pub next: Option<u64>,
}

fn is_plain(text: &str) -> bool {
    !text.chars().any(char::is_control)
}

pub(super) fn escaped(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    let push = |out: &mut String, c: char| match c {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        c => out.push(c),
    };
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            for c in text.chars() {
                match c {
                    c if c.is_control() && !matches!(c, '\n' | '\r' | '\t') => c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| out.push_str(&format!("\\x{b:02x}"))),
                    c => push(&mut out, c),
                }
            }
        }
        Err(_) => {
            for b in bytes {
                match b {
                    b' '..=b'~' | b'\n' | b'\r' | b'\t' => push(&mut out, *b as char),
                    b => out.push_str(&format!("\\x{b:02x}")),
                }
            }
        }
    }
    out.push('"');
    out
}

/// A name as it is shown: itself, or in quotes and escaped where it is no plain text (or begins with a quote, which
/// would be read as one that is escaped).
pub fn shown(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) if is_plain(text) && !text.starts_with('"') => text.to_string(),
        _ => escaped(bytes),
    }
}

/// The bytes of a name shown.
pub fn raw(shown: &str) -> Vec<u8> {
    if shown.starts_with('"')
        && let Ok(words) = words(shown)
        && let [one] = words.as_slice()
    {
        return one.clone();
    }
    shown.as_bytes().to_vec()
}

/// A word of a command, quoted where it has to be.
pub fn quoted(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) if !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || "_-.:/@{}+*".contains(c)) => text.to_string(),
        _ => escaped(bytes),
    }
}

/// A value to read: its text, or escaped where it is none.
pub fn text(bytes: &[u8]) -> Cow<'_, str> {
    std::str::from_utf8(bytes).map_or_else(|_| Cow::Owned(escaped(bytes)), Cow::Borrowed)
}

/// The bytes of a value typed over `was`: one that is no text was shown escaped and is read back so. None where what
/// was typed is no longer that.
pub fn typed(typed: &str, was: Option<&[u8]>) -> Option<Vec<u8>> {
    if was.is_none_or(|was| std::str::from_utf8(was).is_ok()) || !typed.starts_with('"') {
        return Some(typed.as_bytes().to_vec());
    }
    match words(typed).ok()?.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// The same of its first bytes alone, `most` of them or a few less: a long value is not looked through to draw a line.
pub fn beginning(bytes: &[u8], most: usize) -> Cow<'_, str> {
    let cut = bytes.get(..most).unwrap_or(bytes);
    match std::str::from_utf8(cut) {
        // A character parted by the cut, not one that is none.
        Err(e) if cut.len() < bytes.len() && e.error_len().is_none() => text(&cut[..e.valid_up_to()]),
        _ => text(cut),
    }
}

/// The order of names in the tree: part by part between colons, numbers by their size, so that all with the same
/// beginning are next to each other.
pub fn order(a: &str, b: &str) -> Ordering {
    let rank = |part: &str| (!part.is_empty() && part.len() < 19 && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse::<u64>().ok()).flatten();
    let (mut one, mut two) = (a.split(':'), b.split(':'));
    loop {
        let parts = match (one.next(), two.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a), Some(b)) => (a, b),
        };
        let by_size = match (rank(parts.0), rank(parts.1)) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        let order = by_size.then_with(|| parts.0.cmp(parts.1));
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// Those read before and those of another portion, in order, each once: `SCAN` can give a key twice.
pub fn merged(before: &[Key], more: Vec<Key>) -> Vec<Key> {
    let mut all: Vec<Key> = before.iter().cloned().chain(more).collect();
    all.sort_by(|a, b| order(&a.name, &b.name));
    all.dedup_by(|a, b| a.name == b.name);
    all
}

/// What the server is asked for what was typed: a pattern as it is, else any name with it, in either case.
pub fn pattern(typed: &str) -> Vec<u8> {
    if typed.contains(['*', '?', '[']) {
        return typed.as_bytes().to_vec();
    }
    let mut out = String::from("*");
    for c in typed.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            c if c.is_ascii_alphabetic() => out.push_str(&format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())),
            c => out.push(c),
        }
    }
    out.push('*');
    out.into_bytes()
}

/// How many keys each database holds that has any; none where the server does not tell.
pub fn counts(conn: &mut Connection) -> Option<HashMap<String, u64>> {
    let info: String = redis::cmd("INFO").arg("keyspace").query(conn).ok()?;
    counts_in(&info)
}

fn counts_in(info: &str) -> Option<HashMap<String, u64>> {
    let line = |line: &str| {
        let (database, about) = line.trim().strip_prefix("db")?.split_once(':')?;
        let keys = about.split(',').find_map(|part| part.strip_prefix("keys="))?.parse().ok()?;
        Some((database.to_string(), keys))
    };
    info.contains("# Keyspace").then(|| info.lines().filter_map(line).collect())
}

/// The next portion of the keys from `from` on, those like `pattern` where there is one, with their types.
pub fn portion(conn: &mut Connection, pattern: Option<&[u8]>, from: u64) -> DbResult<Portion> {
    let (began, mut cursor) = (Instant::now(), from);
    let mut names: Vec<Vec<u8>> = Vec::new();
    loop {
        let mut scan = redis::cmd("SCAN");
        scan.arg(cursor);
        if let Some(pattern) = pattern {
            scan.arg("MATCH").arg(pattern);
        }
        let (next, batch): (u64, Vec<Vec<u8>>) = scan.arg("COUNT").arg(PORTION).query(conn).map_err(error)?;
        names.extend(batch);
        cursor = next;
        if cursor == 0 || names.len() >= PORTION || began.elapsed() > LOOK_FOR {
            break;
        }
    }
    names.sort();
    names.dedup();
    let mut keys = Vec::with_capacity(names.len());
    for some in names.chunks(PORTION) {
        let mut types = redis::pipe();
        for name in some {
            types.cmd("TYPE").arg(name.as_slice());
        }
        let kinds: Vec<String> = types.query(conn).map_err(error)?;
        // Gone since the scan: of no type.
        keys.extend(some.iter().zip(kinds).filter(|(_, kind)| kind != "none").map(|(name, kind)| Key { name: shown(name), kind }));
    }
    Ok(Portion { keys, next: (cursor != 0).then_some(cursor) })
}

/// One of a hash's fields, a list's items, a set's or a sorted set's members, a stream's entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The field, the member, or the place in the list or the stream.
    pub at: Vec<u8>,
    /// The field's value, the item, the member's score, the stream entry's fields; a set's members have none.
    pub value: Vec<u8>,
}

/// Where the next entries are read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    /// A cursor of `HSCAN` or `SSCAN`.
    Cursor(u64),
    /// A place in a list or a sorted set.
    Place(usize),
    /// A stream's last entry read.
    Entry(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    /// `cut`: longer than what is read of it.
    Text { bytes: Vec<u8>, cut: bool },
    Entries { entries: Vec<Entry>, next: Option<After> },
    /// Of a type of a module: not read here.
    Other,
}

/// A key as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    pub kind: String,
    /// Milliseconds it lives on; none: until deleted.
    pub ttl: Option<u64>,
    /// Bytes of memory, where the server tells.
    pub size: Option<u64>,
    /// Its bytes for a string, else how many entries it has.
    pub length: u64,
    pub held: Held,
}

/// The key, with at least `most` of its entries where it has them; none when there is no such key.
pub fn read(conn: &mut Connection, key: &[u8], most: usize) -> DbResult<Option<Told>> {
    let one = |conn: &mut Connection, name: &str| redis::cmd(name).arg(key).query::<i64>(conn).map_err(error);
    let kind: String = redis::cmd("TYPE").arg(key).query(conn).map_err(error)?;
    if kind == "none" {
        return Ok(None);
    }
    let ttl = u64::try_from(one(conn, "PTTL")?).ok();
    let size = redis::cmd("MEMORY").arg("USAGE").arg(key).query::<Option<u64>>(conn).ok().flatten();
    let length = match kind.as_str() {
        "string" => "STRLEN",
        "hash" => "HLEN",
        "list" => "LLEN",
        "set" => "SCARD",
        "zset" => "ZCARD",
        "stream" => "XLEN",
        _ => return Ok(Some(Told { kind, ttl, size, length: 0, held: Held::Other })),
    };
    let length = one(conn, length)?.unsigned_abs();
    let held = if kind == "string" {
        let bytes: Vec<u8> = redis::cmd("GETRANGE").arg(key).arg(0).arg(MOST_TEXT - 1).query(conn).map_err(error)?;
        Held::Text { cut: length > bytes.len() as u64, bytes }
    } else {
        let (mut entries, mut next) = page(conn, key, &kind, None)?;
        while entries.len() < most
            && let Some(after) = next.take()
        {
            let (more, after) = page(conn, key, &kind, Some(after))?;
            add(&mut entries, more);
            next = after;
        }
        Held::Entries { entries, next }
    };
    Ok(Some(Told { kind, ttl, size, length, held }))
}

/// More entries after those read; one a scan gives twice stays one.
pub fn add(entries: &mut Vec<Entry>, more: Vec<Entry>) {
    let there: std::collections::HashSet<Vec<u8>> = entries.iter().map(|e| e.at.clone()).collect();
    entries.extend(more.into_iter().filter(|e| !there.contains(&e.at)));
}

/// The next page of a key's entries, and where the one after it begins.
pub fn page(conn: &mut Connection, key: &[u8], kind: &str, after: Option<After>) -> DbResult<(Vec<Entry>, Option<After>)> {
    let place = if let Some(After::Place(n)) = after { n } else { 0 };
    let cursor = if let Some(After::Cursor(c)) = after { c } else { 0 };
    let after_place = |read: usize| (read == PAGE).then_some(After::Place(place + PAGE));
    let pairs = |flat: Vec<Vec<u8>>| {
        let mut flat = flat.into_iter();
        let mut out = Vec::new();
        while let (Some(at), Some(value)) = (flat.next(), flat.next()) {
            out.push(Entry { at, value });
        }
        out
    };
    Ok(match kind {
        "hash" | "set" => {
            // A page of a scan can be empty before its end.
            let (mut cursor, mut read) = (cursor, Vec::new());
            loop {
                let (next, some): (u64, Vec<Vec<u8>>) = redis::cmd(if kind == "hash" { "HSCAN" } else { "SSCAN" }).arg(key).arg(cursor).arg("COUNT").arg(PAGE).query(conn).map_err(error)?;
                read.extend(some);
                cursor = next;
                if cursor == 0 || read.len() >= PAGE {
                    break;
                }
            }
            let entries = if kind == "hash" { pairs(read) } else { read.into_iter().map(|at| Entry { at, value: Vec::new() }).collect() };
            let mut once = Vec::new();
            add(&mut once, entries);
            once.sort_by(|a, b| order(&text(&a.at), &text(&b.at)));
            (once, (cursor != 0).then_some(After::Cursor(cursor)))
        }
        "list" => {
            let items: Vec<Vec<u8>> = redis::cmd("LRANGE").arg(key).arg(place).arg(place + PAGE - 1).query(conn).map_err(error)?;
            let read = items.len();
            (items.into_iter().enumerate().map(|(ix, value)| Entry { at: (place + ix).to_string().into_bytes(), value }).collect(), after_place(read))
        }
        "zset" => {
            let members = pairs(redis::cmd("ZRANGE").arg(key).arg(place).arg(place + PAGE - 1).arg("WITHSCORES").query(conn).map_err(error)?);
            let read = members.len();
            (members, after_place(read))
        }
        "stream" => {
            let mut from = b"-".to_vec();
            if let Some(After::Entry(last)) = &after {
                // From the one read last on, which is then left out: an open range (`(`) is of Redis 6.2.
                from = last.clone();
            }
            let answer: Vec<(Vec<u8>, Vec<Vec<u8>>)> = redis::cmd("XRANGE").arg(key).arg(&from).arg("+").arg("COUNT").arg(PAGE + 1).query(conn).map_err(error)?;
            let whole = answer.len() <= PAGE;
            let mut entries: Vec<Entry> = answer
                .into_iter()
                .map(|(at, fields)| Entry { at, value: fields.chunks(2).map(|pair| pair.iter().map(|w| quoted(w)).collect::<Vec<_>>().join("=")).collect::<Vec<_>>().join("  ").into_bytes() })
                .filter(|e| e.at != from)
                .collect();
            entries.truncate(PAGE);
            let next = if whole { None } else { entries.last().map(|e| After::Entry(e.at.clone())) };
            (entries, next)
        }
        _ => (Vec::new(), None),
    })
}

/// A change of a key, with what it was made on: made only while the server has that still.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A string's value; its time to live stays.
    Text { was: Vec<u8>, now: Vec<u8> },
    /// An entry in the place of `was`, or a new one.
    Put { kind: String, was: Option<Entry>, now: Entry },
    Remove { kind: String, was: Entry },
    /// Seconds it lives from now; none: until deleted.
    Expire(Option<u64>),
    Delete,
}

type Words = Vec<Vec<u8>>;

fn line(words: &[&[u8]]) -> Words {
    words.iter().map(|w| w.to_vec()).collect()
}

impl Change {
    /// What is sent for it.
    fn commands(&self, key: &[u8]) -> Vec<Words> {
        match self {
            // Always: another client may have set a time to live since the key was read.
            Change::Text { now, .. } => vec![line(&[b"SET", key, now, b"KEEPTTL"])],
            Change::Expire(Some(seconds)) => vec![line(&[b"EXPIRE", key, seconds.to_string().as_bytes()])],
            Change::Expire(None) => vec![line(&[b"PERSIST", key])],
            Change::Delete => vec![line(&[b"DEL", key])],
            Change::Put { kind, was, now } => {
                let moved = was.as_ref().filter(|was| was.at != now.at);
                match kind.as_str() {
                    "hash" => moved.map(|was| line(&[b"HDEL", key, &was.at])).into_iter().chain([line(&[b"HSET", key, &now.at, &now.value])]).collect(),
                    "set" => moved.map(|was| line(&[b"SREM", key, &was.at])).into_iter().chain([line(&[b"SADD", key, &now.at])]).collect(),
                    "zset" => moved.map(|was| line(&[b"ZREM", key, &was.at])).into_iter().chain([line(&[b"ZADD", key, &now.value, &now.at])]).collect(),
                    _ => vec![match was {
                        Some(was) => line(&[b"LSET", key, &was.at, &now.value]),
                        None => line(&[b"RPUSH", key, &now.value]),
                    }],
                }
            }
            Change::Remove { kind, was } => match kind.as_str() {
                "hash" => vec![line(&[b"HDEL", key, &was.at])],
                "set" => vec![line(&[b"SREM", key, &was.at])],
                "zset" => vec![line(&[b"ZREM", key, &was.at])],
                "stream" => vec![line(&[b"XDEL", key, &was.at])],
                // A list has no command to take out an item by its place: it is marked, and the mark removed.
                _ => {
                    let mark = [b"ideae:removed:".as_slice(), &was.at].concat();
                    vec![line(&[b"LSET", key, &was.at, &mark]), line(&[b"LREM", key, b"1", &mark])]
                }
            },
        }
    }

    /// The same as text, to be read before it runs.
    pub fn statements(&self, key: &[u8]) -> Vec<String> {
        self.commands(key).iter().map(|words| words.iter().map(|w| quoted(w)).collect::<Vec<_>>().join(" ")).collect()
    }

    /// What the server has to answer for it to be made: none stands for no such thing.
    fn checks(&self, key: &[u8]) -> Vec<(Words, Option<Vec<u8>>)> {
        let there = |kind: &str, entry: &Entry| match kind {
            "hash" => vec![(line(&[b"HGET", key, &entry.at]), Some(entry.value.clone()))],
            "set" => vec![(line(&[b"SISMEMBER", key, &entry.at]), Some(b"1".to_vec()))],
            "zset" => vec![(line(&[b"ZSCORE", key, &entry.at]), Some(entry.value.clone()))],
            "list" => vec![(line(&[b"LINDEX", key, &entry.at]), Some(entry.value.clone()))],
            _ => Vec::new(),
        };
        match self {
            Change::Text { was, .. } => vec![(line(&[b"GET", key]), Some(was.clone()))],
            Change::Expire(_) => vec![(line(&[b"EXISTS", key]), Some(b"1".to_vec()))],
            Change::Delete => Vec::new(),
            Change::Remove { kind, was } => there(kind, was),
            Change::Put { kind, was, .. } => was.as_ref().map(|was| there(kind, was)).unwrap_or_default(),
        }
    }

    /// The new entry's name, where another may have it already, which this would write over.
    fn taken(&self, key: &[u8]) -> Option<Words> {
        let Change::Put { kind, was, now } = self else { return None };
        if was.as_ref().is_some_and(|was| was.at == now.at) {
            return None;
        }
        match kind.as_str() {
            "hash" => Some(line(&[b"HGET", key, &now.at])),
            "zset" => Some(line(&[b"ZSCORE", key, &now.at])),
            _ => None,
        }
    }
}

fn send(conn: &mut Connection, words: &Words) -> DbResult<Value> {
    let mut command = redis::Cmd::new();
    for word in words {
        command.arg(word.as_slice());
    }
    command.query(conn).map_err(error)
}

fn bytes(value: Value) -> Option<Vec<u8>> {
    match value {
        Value::BulkString(bytes) => Some(bytes),
        Value::SimpleString(text) => Some(text.into_bytes()),
        Value::Int(n) => Some(n.to_string().into_bytes()),
        _ => None,
    }
}

/// Makes the change, whole or not at all: the key is watched from before it is compared, so what another client does meanwhile
/// is not written over.
pub fn change(conn: &mut Connection, key: &[u8], change: &Change) -> Result<(), String> {
    let made = make(conn, key, change, change.commands(key));
    // Before Redis 6 a value is set with its time to live said anew.
    if let (Err(why), Change::Text { now, .. }) = (&made, change)
        && why.contains("syntax error")
    {
        let left = redis::cmd("PTTL").arg(key).query::<i64>(conn).map_err(|e| e.to_string())?;
        let mut set = line(&[b"SET", key, now]);
        if left > 0 {
            set.extend([b"PX".to_vec(), left.to_string().into_bytes()]);
        }
        return make(conn, key, change, vec![set]);
    }
    made
}

fn make(conn: &mut Connection, key: &[u8], change: &Change, commands: Vec<Words>) -> Result<(), String> {
    let run = |conn: &mut Connection, words: &Words| send(conn, words).map_err(|e| e.to_string());
    run(conn, &line(&[b"WATCH", key]))?;
    for (question, expected) in change.checks(key) {
        if bytes(run(conn, &question)?) != expected {
            return Err(CHANGED.into());
        }
    }
    if let Some(question) = change.taken(key)
        && bytes(run(conn, &question)?).is_some()
    {
        return Err("There is one of that name already".into());
    }
    run(conn, &line(&[b"MULTI"]))?;
    for command in commands {
        run(conn, &command)?;
    }
    match run(conn, &line(&[b"EXEC"]))? {
        Value::Nil => Err(CHANGED.into()),
        Value::Array(answers) => match answers.into_iter().find_map(|a| if let Value::ServerError(e) = a { Some(e.to_string()) } else { None }) {
            Some(e) => Err(e),
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

/// How long a key is to live, as typed: "90", "15m", "2h", "7d", "1d 12h"; nothing is for good.
pub fn seconds(typed: &str) -> Result<Option<u64>, String> {
    let why = || "Seconds, or a number with s, m, h or d: 90, 15m, 2h, 7d".to_string();
    let (mut total, mut number, mut any) = (0u64, String::new(), false);
    let add = |number: &mut String, unit: u64, total: &mut u64| -> Option<()> {
        *total = number.parse::<u64>().ok()?.checked_mul(unit)?.checked_add(*total)?;
        number.clear();
        Some(())
    };
    for c in typed.trim().chars() {
        any = true;
        match c.to_ascii_lowercase() {
            c if c.is_ascii_digit() => number.push(c),
            ' ' if number.is_empty() => {}
            unit => {
                let unit = match unit {
                    's' => 1,
                    'm' => 60,
                    'h' => 3600,
                    'd' => 86400,
                    _ => return Err(why()),
                };
                add(&mut number, unit, &mut total).ok_or_else(why)?;
            }
        }
    }
    if !any {
        return Ok(None);
    }
    if !number.is_empty() {
        add(&mut number, 1, &mut total).ok_or_else(why)?;
    }
    // At once would delete it, which has a button of its own; past this the server's clock in milliseconds overflows.
    if total == 0 || total > 100 * 365 * 86400 { Err(why()) } else { Ok(Some(total)) }
}

/// The same back, in its two largest parts: "2 h 5 min".
pub fn lasts(ms: u64) -> String {
    let seconds = ms.div_ceil(1000);
    let parts = [(seconds / 86400, "d"), (seconds / 3600 % 24, "h"), (seconds / 60 % 60, "min"), (seconds % 60, "s")];
    let first = parts.iter().position(|(n, _)| *n > 0).unwrap_or(3);
    parts[first..].iter().take(2).filter(|(n, _)| *n > 0).map(|(n, unit)| format!("{n} {unit}")).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_that_are_no_text_are_typed_as_they_are_shown() {
        let was = b"\xac\xed\x00\x05t".as_slice();
        let edited = text(was).replace('t', "u");
        assert_eq!(typed(&edited, Some(was)), Some(b"\xac\xed\x00\x05u".to_vec()));
        assert_eq!(typed("\"\\xac", Some(was)), None, "its quote is gone");
        assert_eq!(typed("plain", Some(was)), Some(b"plain".to_vec()));
        assert_eq!(typed("\"a\"", Some(b"text")), Some(b"\"a\"".to_vec()), "quotes of a text are its own");
        assert_eq!(typed("\"a\"", None), Some(b"\"a\"".to_vec()));
    }

    #[test]
    fn a_name_of_any_bytes_is_shown_and_taken_back() {
        for name in [b"user:1".as_slice(), "ключ:😀".as_bytes(), b"\xac\xed\x00\x05t\x00\x03abc", b"\"quoted\"", b"two\nlines", b"a b\\c", b"", "\u{85}x".as_bytes()] {
            assert_eq!(raw(&shown(name)), name, "{}", shown(name));
            assert_eq!(words(&format!("GET {}", quoted(name))).unwrap()[1], name, "{}", quoted(name));
        }
        assert_eq!([beginning("ключ".as_bytes(), 3), beginning("ключ".as_bytes(), 99), beginning(b"ab\xff", 2)], ["к", "ключ", "ab"]);
        assert_eq!(beginning(b"\xffab", 2), r#""\xffa""#);
        assert_eq!(shown("ключ 1".as_bytes()), "ключ 1");
        assert_eq!(shown(b"\xac\xed:1"), r#""\xac\xed:1""#);
        assert_eq!((quoted(b"user:1"), quoted(b"a b")), ("user:1".into(), "\"a b\"".into()));
    }

    #[test]
    fn names_with_the_same_beginning_are_together_and_numbers_in_their_order() {
        let mut names = ["user:10", "user", "user:2:name", "user-x:1", "user:2", "a:b", "user:x", "10", "9", "user:2:age"];
        names.sort_by(|a, b| order(a, b));
        assert_eq!(names, ["9", "10", "a:b", "user", "user:2", "user:2:age", "user:2:name", "user:10", "user:x", "user-x:1"]);
        let key = |name: &str| Key { name: name.into(), kind: "string".into() };
        assert_eq!(merged(&[key("a"), key("c")], vec![key("b"), key("a")]), [key("a"), key("b"), key("c")]);
    }

    #[test]
    fn what_is_typed_is_a_pattern_or_part_of_a_name() {
        assert_eq!(pattern("user:*"), b"user:*");
        assert_eq!(pattern("Us:1"), b"*[uU][sS]:1*");
        assert_eq!(pattern("a\\"), b"*[aA]\\\\*");
        assert_eq!(pattern("имя"), "*имя*".as_bytes());
    }

    #[test]
    fn the_databases_with_keys_are_told_with_their_number() {
        let counts = counts_in("# Keyspace\r\ndb0:keys=12,expires=1,avg_ttl=0\r\ndb3:keys=1,expires=0,avg_ttl=0,subexpiry=0\r\n").unwrap();
        assert_eq!((counts.len(), counts["0"], counts["3"]), (2, 12, 1));
        assert_eq!(counts_in("# Keyspace\r\n"), Some(HashMap::new()), "all empty");
        assert_eq!(counts_in(""), None, "not told");
    }

    #[test]
    fn a_time_to_live_is_typed_and_told() {
        assert_eq!([seconds("90"), seconds("15m"), seconds(" 1d 12h "), seconds("1h30")], [Ok(Some(90)), Ok(Some(900)), Ok(Some(129_600)), Ok(Some(3630))]);
        assert_eq!(seconds("  "), Ok(None));
        for wrong in ["0", "x", "5 5x", "m", "99999999999999999999", "-1", "40000d"] {
            assert!(seconds(wrong).is_err(), "{wrong}");
        }
        assert_eq!([lasts(7_500_000), lasts(86_400_000), lasts(400), lasts(61_000)], ["2 h 5 min", "1 d", "1 s", "1 min 1 s"]);
    }

    #[test]
    fn a_change_is_told_as_it_is_sent() {
        let entry = |at: &str, value: &str| Entry { at: at.into(), value: value.into() };
        let told = |change: Change| change.statements(b"k");
        assert_eq!(told(Change::Text { was: vec![], now: b"a b".to_vec() }), ["SET k \"a b\" KEEPTTL"]);
        assert_eq!(told(Change::Put { kind: "hash".into(), was: Some(entry("f", "1")), now: entry("g", "2") }), ["HDEL k f", "HSET k g 2"]);
        assert_eq!(told(Change::Put { kind: "zset".into(), was: Some(entry("m", "1")), now: entry("m", "2.5") }), ["ZADD k 2.5 m"]);
        assert_eq!(told(Change::Put { kind: "list".into(), was: Some(entry("3", "x")), now: entry("3", "y") }), ["LSET k 3 y"]);
        assert_eq!(told(Change::Put { kind: "list".into(), was: None, now: entry("", "y") }), ["RPUSH k y"]);
        assert_eq!(told(Change::Remove { kind: "list".into(), was: entry("3", "x") }), ["LSET k 3 ideae:removed:3", "LREM k 1 ideae:removed:3"]);
        assert_eq!(told(Change::Expire(None)), ["PERSIST k"]);
        assert_eq!(told(Change::Delete), ["DEL k"]);
    }
}
