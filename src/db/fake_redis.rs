//! A stand-in Redis for the tests: its keys in memory, the commands the
//! Database panel and a key's tab send, `WATCH` with `MULTI` as they are.

use std::{
    collections::{BTreeMap, HashMap},
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Held {
    Text(Vec<u8>),
    Hash(BTreeMap<Vec<u8>, Vec<u8>>),
    List(Vec<Vec<u8>>),
}

#[derive(Clone, Debug)]
pub struct Key {
    pub held: Held,
    /// Milliseconds it lives, never counted down.
    pub ttl: Option<i64>,
    changed: u64,
}

#[derive(Default)]
pub struct Data {
    /// By the database's number and the key's name.
    pub keys: BTreeMap<(usize, Vec<u8>), Key>,
    /// What was sent, a command a line.
    pub heard: Vec<String>,
    changes: u64,
}

impl Data {
    pub fn put(&mut self, database: usize, name: impl AsRef<[u8]>, held: Held, ttl: Option<i64>) {
        self.changes += 1;
        self.keys.insert((database, name.as_ref().to_vec()), Key { held, ttl, changed: self.changes });
    }

    pub fn text(&self, database: usize, name: &str) -> Option<String> {
        match &self.keys.get(&(database, name.as_bytes().to_vec()))?.held {
            Held::Text(text) => Some(String::from_utf8_lossy(text).into_owned()),
            _ => None,
        }
    }

    fn touched(&mut self, at: &(usize, Vec<u8>)) -> Option<&mut Key> {
        self.changes += 1;
        let changes = self.changes;
        let key = self.keys.get_mut(at)?;
        key.changed = changes;
        Some(key)
    }
}

pub type Shared = Arc<Mutex<Data>>;

pub fn text(value: &str) -> Held {
    Held::Text(value.into())
}

pub fn serve() -> (u16, Shared) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let data = Shared::default();
    let given = data.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let data = data.clone();
            std::thread::spawn(move || {
                let _ = client(stream, &data);
            });
        }
    });
    (port, given)
}

type Words = Vec<Vec<u8>>;

fn command(from: &mut BufReader<TcpStream>) -> std::io::Result<Option<Words>> {
    let number = |from: &mut BufReader<TcpStream>| -> std::io::Result<Option<usize>> {
        let mut line = String::new();
        from.read_line(&mut line)?;
        Ok(line.trim().get(1..).and_then(|n| n.parse().ok()))
    };
    let Some(count) = number(from)? else { return Ok(None) };
    let mut words = Vec::with_capacity(count);
    for _ in 0..count {
        let Some(len) = number(from)? else { return Ok(None) };
        let mut word = vec![0; len + 2];
        from.read_exact(&mut word)?;
        word.truncate(len);
        words.push(word);
    }
    Ok(Some(words))
}

enum Said {
    Ok,
    Nil,
    Int(i64),
    Bulk(Vec<u8>),
    List(Vec<Said>),
    Error(&'static str),
}

fn write(out: &mut Vec<u8>, said: &Said) {
    match said {
        Said::Ok => out.extend(b"+OK\r\n"),
        Said::Nil => out.extend(b"$-1\r\n"),
        Said::Int(n) => out.extend(format!(":{n}\r\n").bytes()),
        Said::Bulk(bytes) => {
            out.extend(format!("${}\r\n", bytes.len()).bytes());
            out.extend(bytes);
            out.extend(b"\r\n");
        }
        Said::List(items) => {
            out.extend(format!("*{}\r\n", items.len()).bytes());
            items.iter().for_each(|item| write(out, item));
        }
        Said::Error(why) => out.extend(format!("-ERR {why}\r\n").bytes()),
    }
}

/// Redis's patterns as the panel sends them: `*`, and one of a pair in brackets.
fn like(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.first() {
        None => name.is_empty(),
        Some(b'*') => (0..=name.len()).any(|at| like(&pattern[1..], &name[at..])),
        Some(b'[') => {
            let end = pattern.iter().position(|b| *b == b']').unwrap();
            name.first().is_some_and(|b| pattern[1..end].contains(b)) && like(&pattern[end + 1..], &name[1..])
        }
        Some(b) => name.first() == Some(b) && like(&pattern[1..], &name[1..]),
    }
}

fn client(stream: TcpStream, data: &Shared) -> std::io::Result<()> {
    let (mut out, mut from) = (stream.try_clone()?, BufReader::new(stream));
    let mut database = 0;
    let mut watched: HashMap<(usize, Vec<u8>), Option<u64>> = HashMap::new();
    let mut queued: Option<Vec<Words>> = None;
    while let Some(words) = command(&mut from)? {
        let name = String::from_utf8_lossy(&words[0]).to_ascii_uppercase();
        let mut data = data.lock().unwrap();
        let line: Vec<String> = words.iter().map(|w| String::from_utf8_lossy(w).into_owned()).collect();
        data.heard.push(line.join(" "));
        let version = |data: &Data, at: &(usize, Vec<u8>)| data.keys.get(at).map(|k| k.changed);
        let said = match name.as_str() {
            "SELECT" => {
                database = line[1].parse().unwrap();
                Said::Ok
            }
            "WATCH" => {
                let at = (database, words[1].clone());
                watched.insert(at.clone(), version(&data, &at));
                Said::Ok
            }
            "MULTI" => {
                queued = Some(Vec::new());
                Said::Ok
            }
            "EXEC" => {
                let commands = queued.take().unwrap_or_default();
                if std::mem::take(&mut watched).iter().any(|(at, was)| version(&data, at) != *was) {
                    Said::Nil
                } else {
                    Said::List(commands.iter().map(|words| run(&mut data, database, words)).collect())
                }
            }
            _ => match &mut queued {
                Some(queue) => {
                    queue.push(words);
                    Said::Ok
                }
                None => run(&mut data, database, &words),
            },
        };
        drop(data);
        let mut bytes = Vec::new();
        write(&mut bytes, &said);
        out.write_all(&bytes)?;
    }
    Ok(())
}

fn run(data: &mut Data, database: usize, words: &[Vec<u8>]) -> Said {
    let word = |ix: usize| words.get(ix).map(|w| String::from_utf8_lossy(w).into_owned()).unwrap_or_default();
    let number = |ix: usize| word(ix).parse::<i64>().unwrap_or(0);
    let at = (database, words.get(1).cloned().unwrap_or_default());
    let key = data.keys.get(&at).cloned();
    let held = key.as_ref().map(|k| k.held.clone());
    let bulk = |bytes: Option<Vec<u8>>| bytes.map_or(Said::Nil, Said::Bulk);
    match word(0).to_ascii_uppercase().as_str() {
        "PING" => Said::Bulk(b"PONG".to_vec()),
        "AUTH" | "CLIENT" => Said::Ok,
        "CONFIG" => Said::List(vec![Said::Bulk(b"databases".to_vec()), Said::Bulk(b"4".to_vec())]),
        "INFO" if word(1) == "keyspace" => {
            let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
            data.keys.keys().for_each(|(database, _)| *counts.entry(*database).or_default() += 1);
            let lines: String = counts.iter().map(|(n, keys)| format!("db{n}:keys={keys},expires=0,avg_ttl=0\r\n")).collect();
            Said::Bulk(format!("# Keyspace\r\n{lines}").into_bytes())
        }
        "INFO" => Said::Bulk(b"redis_version:7.0.0\r\n".to_vec()),
        "SCAN" => {
            let pattern = words.iter().position(|w| w == b"MATCH").map(|ix| words[ix + 1].clone());
            let all: Vec<&Vec<u8>> = data.keys.keys().filter(|(of, _)| *of == database).map(|(_, name)| name).collect();
            let (from, count) = (number(1) as usize, number(words.len() - 1) as usize);
            let next = if from + count >= all.len() { 0 } else { from + count };
            let some = all.into_iter().skip(from).take(count).filter(|name| pattern.as_ref().is_none_or(|p| like(p, name)));
            let names = some.map(|name| Said::Bulk(name.clone())).collect();
            Said::List(vec![Said::Bulk(next.to_string().into_bytes()), Said::List(names)])
        }
        "TYPE" => Said::Bulk(
            match held {
                None => "none",
                Some(Held::Text(_)) => "string",
                Some(Held::Hash(_)) => "hash",
                Some(Held::List(_)) => "list",
            }
            .into(),
        ),
        "PTTL" => Said::Int(key.map_or(-2, |k| k.ttl.unwrap_or(-1))),
        "MEMORY" => Said::Int(64),
        "EXISTS" => Said::Int(i64::from(key.is_some())),
        "DEL" => Said::Int(i64::from(data.keys.remove(&at).is_some())),
        "EXPIRE" => Said::Int(data.touched(&at).map_or(0, |k| {
            k.ttl = Some(number(2) * 1000);
            1
        })),
        "PERSIST" => Said::Int(data.touched(&at).map_or(0, |k| i64::from(k.ttl.take().is_some()))),
        "SET" => {
            let ttl = key.and_then(|k| k.ttl).filter(|_| word(3) == "KEEPTTL");
            data.put(database, &at.1, Held::Text(words[2].clone()), ttl);
            Said::Ok
        }
        "RPUSH" => match data.touched(&at).map(|k| &mut k.held) {
            Some(Held::List(items)) => {
                items.push(words[2].clone());
                Said::Int(items.len() as i64)
            }
            _ => Said::Error("no such list"),
        },
        "LSET" => match data.touched(&at).map(|k| &mut k.held) {
            Some(Held::List(items)) => {
                items[number(2) as usize] = words[3].clone();
                Said::Ok
            }
            _ => Said::Error("no such list"),
        },
        "LREM" => match data.touched(&at).map(|k| &mut k.held) {
            Some(Held::List(items)) => {
                let place = items.iter().position(|item| *item == words[3]);
                Said::Int(place.map_or(0, |place| {
                    items.remove(place);
                    1
                }))
            }
            _ => Said::Error("no such list"),
        },
        "HSET" => match data.touched(&at).map(|k| &mut k.held) {
            Some(Held::Hash(fields)) => Said::Int(i64::from(fields.insert(words[2].clone(), words[3].clone()).is_none())),
            _ => Said::Error("no such hash"),
        },
        "HDEL" => match data.touched(&at).map(|k| &mut k.held) {
            Some(Held::Hash(fields)) => Said::Int(i64::from(fields.remove(&words[2]).is_some())),
            _ => Said::Error("no such hash"),
        },
        command => match (command, held) {
            ("GET" | "GETRANGE", Some(Held::Text(text))) => Said::Bulk(text),
            ("GET", None) => Said::Nil,
            ("STRLEN", Some(Held::Text(text))) => Said::Int(text.len() as i64),
            ("HLEN", Some(Held::Hash(fields))) => Said::Int(fields.len() as i64),
            ("HGET", Some(Held::Hash(fields))) => bulk(fields.get(&words[2]).cloned()),
            ("HSCAN", Some(Held::Hash(fields))) => Said::List(vec![Said::Bulk(b"0".to_vec()), Said::List(fields.into_iter().flat_map(|(f, v)| [Said::Bulk(f), Said::Bulk(v)]).collect())]),
            ("LLEN", Some(Held::List(items))) => Said::Int(items.len() as i64),
            ("LINDEX", Some(Held::List(items))) => bulk(items.get(number(2) as usize).cloned()),
            ("LRANGE", Some(Held::List(items))) => Said::List(items.into_iter().skip(number(2) as usize).take((number(3) - number(2) + 1) as usize).map(Said::Bulk).collect()),
            _ => Said::Error("unknown command"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::{browse, config::Connection, redis_keys::{Change, Entry, Held as Kept, PAGE, Told, merged, pattern, raw}};
    use super::*;

    fn connection(port: u16) -> Connection {
        serde_json::from_value(serde_json::json!({ "id": "fake-redis", "name": "r", "driver": "redis", "host": "127.0.0.1", "port": port, "user": "", "tls": { "mode": "off" } })).unwrap()
    }

    #[test]
    fn all_keys_are_read_in_portions_and_looked_for_on_the_server() {
        let (port, data) = serve();
        (0..2500).for_each(|n| data.lock().unwrap().put(0, format!("item:{n}"), text("x"), None));
        data.lock().unwrap().put(3, b"\xac\xed\x00key", text("binary"), None);
        let c = connection(port);
        let (names, counts) = browse::databases(&c, None).unwrap();
        assert_eq!((names.len(), counts.unwrap()), (4, HashMap::from([("0".to_string(), 2500), ("3".to_string(), 1)])));
        let (mut keys, mut next, mut portions) = (Vec::new(), Some(0), 0);
        while let Some(from) = next {
            let portion = browse::keys(&c, None, "0", None, from).unwrap();
            (keys, next, portions) = (merged(&keys, portion.keys), portion.next, portions + 1);
        }
        assert_eq!((keys.len(), portions), (2500, 3));
        assert_eq!((keys[1].name.as_str(), keys[2499].name.as_str()), ("item:1", "item:2499"), "by their numbers");
        let found = browse::find_keys(&c, None, &["0".into(), "3".into()], &pattern("ITEM:249")).unwrap();
        assert_eq!(found[0].1.keys.len(), 11, "249, 2490 to 2499");
        assert!(found[1].1.keys.is_empty());
        let odd = &browse::keys(&c, None, "3", None, 0).unwrap().keys[0];
        assert_eq!(odd.name, r#""\xac\xed\x00key""#);
        assert_eq!(browse::key(&c, None, "3", &raw(&odd.name), PAGE).unwrap().unwrap().held, Kept::Text { bytes: b"binary".to_vec(), cut: false });
    }

    #[test]
    fn a_change_is_made_only_on_what_was_read() {
        let (port, data) = serve();
        let c = connection(port);
        data.lock().unwrap().put(0, "k", text("one"), Some(60_000));
        let change = |change: Change| browse::change_key(&c, None, "0", b"k", &change);
        let save = |was: &str, now: &str| change(Change::Text { was: was.into(), now: now.into() });
        assert_eq!(save("one", "two"), Ok(()));
        assert_eq!(data.lock().unwrap().text(0, "k").as_deref(), Some("two"));
        assert_eq!(data.lock().unwrap().keys.values().next().unwrap().ttl, Some(60_000), "it lives as long as it did");
        assert!(save("one", "three").unwrap_err().contains("changed on the server"));
        assert_eq!(data.lock().unwrap().text(0, "k").as_deref(), Some("two"));
        assert_eq!(change(Change::Expire(None)), Ok(()));
        assert_eq!(browse::key(&c, None, "0", b"k", PAGE).unwrap().unwrap().ttl, None);
        assert_eq!(change(Change::Delete), Ok(()));
        assert_eq!(browse::key(&c, None, "0", b"k", PAGE), Ok(None));
        assert!(change(Change::Expire(Some(5))).is_err(), "nothing there to expire");

        data.lock().unwrap().put(0, "k", Held::List(["a", "b", "a"].map(|i| i.as_bytes().to_vec()).to_vec()), None);
        let item = |at: &str, value: &str| Entry { at: at.into(), value: value.into() };
        assert_eq!(change(Change::Remove { kind: "list".into(), was: item("2", "a") }), Ok(()));
        assert!(change(Change::Remove { kind: "list".into(), was: item("0", "b") }).is_err(), "moved since");
        assert_eq!(change(Change::Put { kind: "list".into(), was: Some(item("1", "b")), now: item("1", "c") }), Ok(()));
        let Some(Told { held: Kept::Entries { entries, next }, .. }) = browse::key(&c, None, "0", b"k", PAGE).unwrap() else { panic!() };
        assert_eq!((entries, next), (vec![item("0", "a"), item("1", "c")], None));

        data.lock().unwrap().put(0, "k", Held::Hash(BTreeMap::from([(b"f".to_vec(), b"1".to_vec()), (b"g".to_vec(), b"2".to_vec())])), None);
        let put = |was: Option<Entry>, now: Entry| change(Change::Put { kind: "hash".into(), was, now });
        assert_eq!(put(None, item("f", "9")), Err("There is one of that name already".into()));
        assert_eq!(put(Some(item("f", "1")), item("g", "1")), Err("There is one of that name already".into()), "a rename onto another");
        assert_eq!(put(Some(item("f", "1")), item("h", "3")), Ok(()));
        let Held::Hash(fields) = data.lock().unwrap().keys.values().next().unwrap().held.clone() else { panic!() };
        assert_eq!(fields, BTreeMap::from([(b"g".to_vec(), b"2".to_vec()), (b"h".to_vec(), b"3".to_vec())]));
    }

    #[test]
    fn locked_production_is_not_changed() {
        let _one = super::super::guard::TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let (port, data) = serve();
        data.lock().unwrap().put(0, "k", text("one"), None);
        let c = Connection { production: true, ..connection(port) };
        super::super::guard::lock_all();
        assert_eq!(browse::change_key(&c, None, "0", b"k", &Change::Delete), Err(super::super::guard::LOCKED.into()));
        assert!(data.lock().unwrap().heard.is_empty(), "not even connected to");
        assert!(browse::key(&c, None, "0", b"k", PAGE).unwrap().is_some(), "read all the same");
    }
}
