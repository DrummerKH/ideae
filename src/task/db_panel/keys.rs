//! Redis's keys in the panel: read a portion at a time, folded by the
//! colons of their names, and looked for on the server itself.

use super::tree::{DbTree, Line, Lines, Load, edit};
use super::*;
use crate::db::redis_keys::{self, Key};

/// The keys read of a database, in `redis_keys::order`.
#[derive(Clone, Default)]
pub(super) struct Keys {
    pub list: Arc<Vec<Key>>,
    /// Where the next portion begins; none once all are read.
    pub next: Option<u64>,
    /// The read under way.
    pub reading: Option<u64>,
    pub failed: Option<String>,
}

/// What the server found in a database for the words of a search.
#[derive(Clone)]
pub(super) struct Found {
    pub id: String,
    pub database: String,
    pub keys: Keys,
}

fn is_redis(id: &str) -> bool {
    config::find(id).is_some_and(|c| c.driver == config::Driver::Redis)
}

/// What a database holds, read for its line that opens: its keys, or its schema.
pub(super) fn load_inside(id: String, database: String, fresh: bool, cx: &mut App) {
    if !is_redis(&id) {
        return super::tree::load_schema(id, database, fresh, cx);
    }
    let there = cx.default_global::<DbTree>().shape.keys.get(&(id.clone(), database.clone()));
    if fresh || there.is_none_or(|keys| keys.failed.is_some()) {
        load_keys(id, database, 0, cx);
    }
}

/// The portion of the keys from `from` on, added to those read; from the start it takes their place.
pub(super) fn load_keys(id: String, database: String, from: u64, cx: &mut App) {
    let Some(connection) = config::find(&id) else { return };
    let key = (id, database);
    let tree = edit(cx);
    let turn = tree.next();
    let keys = tree.shape.keys.entry(key.clone()).or_default();
    (keys.reading, keys.failed) = (Some(turn), None);
    let password = crate::db::password::read_for(&connection, cx);
    cx.spawn(async move |cx| {
        let database = key.1.clone();
        let read = match password.await {
            Ok(password) => cx.background_spawn(crate::procs::on_thread(move || browse::keys(&connection, password, &database, None, from))).await,
            Err(e) => Err(crate::db::password::told(&e)),
        };
        let before = cx.update(|cx| cx.default_global::<DbTree>().shape.keys.get(&key).filter(|k| k.reading == Some(turn)).map(|k| k.list.clone()));
        let Some(before) = before else { return };
        let read = match read {
            Ok(portion) => {
                let before = if from == 0 { Arc::default() } else { before };
                Ok(cx.background_spawn(async move { (Arc::new(redis_keys::merged(&before, portion.keys)), portion.next) }).await)
            }
            Err(e) => Err(e),
        };
        cx.update(|cx| {
            let Some(keys) = edit(cx).shape.keys.get_mut(&key).filter(|k| k.reading == Some(turn)) else { return };
            keys.reading = None;
            match read {
                Ok((list, next)) => (keys.list, keys.next) = (list, next),
                Err(e) => keys.failed = Some(e),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// A key is gone from its database: so is its line.
pub(in crate::task) fn key_gone(id: &str, database: &str, name: &str, cx: &mut App) {
    let key = (id.to_string(), database.to_string());
    let shape = &mut edit(cx).shape;
    if let Some(keys) = shape.keys.get_mut(&key)
        && let Ok(at) = keys.list.binary_search_by(|k| redis_keys::order(&k.name, name))
    {
        Arc::make_mut(&mut keys.list).remove(at);
        if let Some(count) = shape.key_counts.get_mut(id).and_then(|counts| counts.get_mut(database)) {
            *count = count.saturating_sub(1);
        }
    }
    cx.refresh_windows();
}

/// The keys read, by their connection and database, for a search over all of them.
pub fn keys_read(cx: &App) -> Vec<(String, String, Arc<Vec<Key>>)> {
    let Some(tree) = cx.try_global::<DbTree>() else { return Vec::new() };
    tree.shape.keys.iter().map(|((id, database), keys)| (id.clone(), database.clone(), keys.list.clone())).collect()
}

/// A number with its thousands apart.
pub(in crate::task) fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (ix, digit) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push('\u{2009}');
        }
        out.push(digit);
    }
    out
}

impl Lines<'_> {
    /// The keys of a database under their folders, from `depth` in; what is left to read under them.
    pub(super) fn keys(&mut self, key: &(String, String), depth: usize) {
        let shape = self.shape;
        let Some(keys) = shape.keys.get(key) else { return self.note(depth, "Reading…") };
        self.folder(key, &keys.list, "", depth, keys.next.is_some());
        if let Some(why) = &keys.failed {
            self.failed(depth, why);
        } else if keys.list.is_empty() && keys.next.is_none() {
            self.note(depth, if keys.reading.is_some() { "Reading…" } else { "No keys" });
        }
        if keys.next.is_some() || (keys.failed.is_some() && !keys.list.is_empty()) {
            let total = shape.key_counts.get(&key.0).and_then(|counts| counts.get(&key.1)).copied();
            self.out.push(Line::More { id: key.0.clone(), database: key.1.clone(), depth, read: keys.list.len(), total, reading: keys.reading.is_some(), found: false });
        }
    }

    /// Those that begin with `prefix`: `list` holds them alone, next to each other by what they go on with.
    fn folder(&mut self, of: &(String, String), list: &[Key], prefix: &str, depth: usize, partly: bool) {
        let mut at = 0;
        while let Some(key) = list.get(at) {
            let rest = key.name.strip_prefix(prefix).unwrap_or(&key.name);
            let place = |name: String| (of.0.clone(), of.1.clone(), name);
            let Some((part, _)) = rest.split_once(':') else {
                let label = if rest.is_empty() { key.name.clone() } else { rest.to_string() };
                self.out.push(Line::Key { key: place(key.name.clone()), label, kind: key.kind.clone(), depth });
                at += 1;
                continue;
            };
            let folder = format!("{prefix}{part}:");
            let count = list[at..].partition_point(|k| k.name.starts_with(&folder));
            let inside = place(folder);
            let open = self.shape.open_tables.contains(&inside);
            self.out.push(Line::Folder { key: inside.clone(), label: format!("{part}:"), count, partly, depth, open });
            if open {
                self.folder(of, &list[at..at + count], &inside.2, depth + 1, partly);
            }
            at += count;
        }
    }

    /// What a search found in the databases of this connection, each key by its whole name.
    pub(super) fn found_keys(&mut self, connection: &config::Connection) {
        let looked = self.looked;
        let of = |f: &&Found| f.id == connection.id && (!f.keys.list.is_empty() || f.keys.next.is_some() || f.keys.failed.is_some());
        for found in looked.keys.iter().filter(of) {
            let (id, database) = (&found.id, &found.database);
            self.out.push(Line::Database { id: id.clone(), name: database.clone(), open: true, held: true, system: false, keys: self.shape.count(id, database) });
            let line = |k: &Key| Line::Key { key: (id.clone(), database.clone(), k.name.clone()), label: k.name.clone(), kind: k.kind.clone(), depth: 2 };
            self.out.extend(found.keys.list.iter().map(line));
            if let Some(why) = &found.keys.failed {
                self.failed(2, why);
            }
            if found.keys.next.is_some() {
                self.out.push(Line::More { id: id.clone(), database: database.clone(), depth: 2, read: found.keys.list.len(), total: None, reading: found.keys.reading.is_some(), found: true });
            }
        }
    }
}

/// After the last key typed, before the server is asked.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(300);

impl TaskView {
    /// Asks each open Redis connection for the keys like what is typed, once typing pauses.
    pub(super) fn db_find_keys(&mut self, cx: &mut Context<Self>) {
        let typed = self.db.search.as_ref().map(|i| i.read(cx).value().trim().to_string()).unwrap_or_default();
        self.db.pattern = redis_keys::pattern(&typed);
        (self.db._finding, self.db.finding) = (Vec::new(), 0);
        self.db_found(|_| Vec::new(), cx);
        if typed.is_empty() {
            return;
        }
        let shape = &cx.default_global::<DbTree>().shape;
        let holds = |id: &String, name: &String| shape.count(id, name).is_none_or(|n| n > 0);
        let asked: Vec<(config::Connection, Vec<String>)> = config::list()
            .into_iter()
            .filter(|c| c.driver == config::Driver::Redis && shape.open.contains(&c.id))
            .filter_map(|c| match shape.databases.get(&c.id) {
                Some(Load::Ready(names)) => Some((names.iter().filter(|name| holds(&c.id, name)).cloned().collect::<Vec<_>>(), c)),
                _ => None,
            })
            .filter(|(names, _)| !names.is_empty())
            .map(|(names, c)| (c, names))
            .collect();
        for (connection, databases) in asked {
            let pattern = self.db.pattern.clone();
            let looking = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let password = cx.update(|cx| crate::db::password::read_for(&connection, cx));
                let (id, first) = (connection.id.clone(), databases[0].clone());
                let read = match password.await {
                    Ok(password) => cx.background_spawn(crate::procs::on_thread(move || browse::find_keys(&connection, password, &databases, &pattern))).await,
                    Err(e) => Err(crate::db::password::told(&e)),
                };
                let one = |database: String, keys: Keys| Found { id: id.clone(), database, keys };
                let found: Vec<Found> = match read {
                    Ok(portions) => portions.into_iter().map(|(database, p)| one(database, Keys { list: Arc::new(redis_keys::merged(&[], p.keys)), next: p.next, ..Keys::default() })).collect(),
                    Err(e) => vec![one(first, Keys { failed: Some(e), ..Keys::default() })],
                };
                let _ = this.update(cx, |this, cx| {
                    this.db.finding = this.db.finding.saturating_sub(1);
                    this.db_found(|before| before.iter().cloned().chain(found).collect(), cx);
                });
            });
            self.db._finding.push(looking);
            self.db.finding += 1;
        }
    }

    fn db_found(&mut self, make: impl FnOnce(&[Found]) -> Vec<Found>, cx: &mut Context<Self>) {
        self.db.looked = Arc::new(Looked { schemas: self.db.looked.schemas.clone(), keys: make(&self.db.looked.keys) });
        self.db.made_for = None;
        cx.notify();
    }

    /// The next portion: of a database's keys, or of what a search found in it.
    pub(super) fn db_more(&mut self, id: &str, database: &str, found: bool, cx: &mut Context<Self>) {
        let place = (id.to_string(), database.to_string());
        if !found {
            let keys = cx.default_global::<DbTree>().shape.keys.get(&place).filter(|k| k.reading.is_none()).map(|k| k.next.unwrap_or(0));
            if let Some(from) = keys {
                load_keys(place.0, place.1, from, cx);
            }
            return;
        }
        let is_it = move |f: &Found| f.id == place.0 && f.database == place.1;
        let Some(from) = self.db.looked.keys.iter().find(|f| is_it(f) && f.keys.reading.is_none()).and_then(|f| f.keys.next) else { return };
        let Some(connection) = config::find(id) else { return };
        let (password, pattern, database) = (crate::db::password::read_for(&connection, cx), self.db.pattern.clone(), database.to_string());
        let set = move |found: &[Found], change: &dyn Fn(&mut Keys)| {
            let mut out = found.to_vec();
            out.iter_mut().filter(|f| is_it(f)).for_each(|f| change(&mut f.keys));
            out
        };
        self.db_found(|found| set(found, &|keys| keys.reading = Some(0)), cx);
        // Dropped with the search when other words are typed.
        self.db._finding.push(cx.spawn(async move |this, cx| {
            let read = match password.await {
                Ok(password) => cx.background_spawn(crate::procs::on_thread(move || browse::keys(&connection, password, &database, Some(&pattern), from))).await,
                Err(e) => Err(crate::db::password::told(&e)),
            };
            let _ = this.update(cx, |this, cx| {
                this.db_found(
                    |found| {
                        set(found, &|keys| {
                            keys.reading = None;
                            match &read {
                                Ok(portion) => {
                                    keys.list = Arc::new(redis_keys::merged(&keys.list, portion.keys.clone()));
                                    (keys.next, keys.failed) = (portion.next, None);
                                }
                                Err(e) => keys.failed = Some(e.clone()),
                            }
                        })
                    },
                    cx,
                );
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tree::{Shape, make_lines};
    use super::{Arc, Found, HashMap, Key, Keys, Line, Load, Looked, config, grouped};

    fn cache() -> config::Connection {
        serde_json::from_value(serde_json::json!({ "id": "r", "name": "cache", "driver": "redis", "host": "h", "port": 1, "user": "" })).unwrap()
    }

    fn list(names: &[&str]) -> Arc<Vec<Key>> {
        let keys = names.iter().map(|name| Key { name: (*name).into(), kind: "string".into() }).collect();
        Arc::new(crate::db::redis_keys::merged(&[], keys))
    }

    fn told(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| match l {
                Line::Connection { name, .. } => name.clone(),
                Line::Database { name, keys, .. } => format!("{name}: {}", keys.unwrap_or_default()),
                Line::System { count, empty: true, .. } => format!("empty: {count}"),
                Line::Folder { label, count, partly, depth, .. } => format!("{depth} {label} {count}{}", if *partly { "+" } else { "" }),
                Line::Key { label, depth, .. } => format!("{depth} {label}"),
                Line::More { read, total, .. } => format!("more: {read} of {total:?}"),
                Line::Note { text, .. } => text.clone(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    fn opened() -> Shape {
        let mut shape = Shape::default();
        shape.open.insert("r".into());
        shape.databases.insert("r".into(), Load::Ready(["0", "1", "2"].map(String::from).to_vec()));
        shape.key_counts.insert("r".into(), HashMap::from([("1".to_string(), 1300)]));
        shape.open_databases.insert(("r".into(), "1".into()));
        shape
    }

    #[test]
    fn only_databases_with_keys_are_listed_and_the_rest_are_under_one_line() {
        let mut shape = opened();
        shape.open_databases.clear();
        let nothing = Looked::default();
        assert_eq!(told(&make_lines(&shape, &nothing, vec![cache()], "")), ["cache", "1: 1300", "empty: 2"]);
        shape.open_system.insert("r".into());
        assert_eq!(told(&make_lines(&shape, &nothing, vec![cache()], "")), ["cache", "1: 1300", "empty: 2", "0: 0", "2: 0"]);
        shape.open_system.clear();
        let own = config::Connection { database: Some("2".into()), ..cache() };
        assert_eq!(told(&make_lines(&shape, &nothing, vec![own], "")), ["cache", "1: 1300", "2: 0", "empty: 1"], "its own is there, empty too");
        shape.key_counts.insert("r".into(), HashMap::new());
        assert_eq!(told(&make_lines(&shape, &nothing, vec![cache()], "")), ["cache", "0: 0", "empty: 2"], "one is there to open a console on");
        shape.key_counts.clear();
        assert_eq!(told(&make_lines(&shape, &nothing, vec![cache()], "")).len(), 4, "not told which are empty: all");
    }

    #[test]
    fn keys_are_folded_by_their_colons_and_read_on_by_a_line() {
        let mut shape = opened();
        let nothing = Looked::default();
        let place = ("r".to_string(), "1".to_string());
        shape.keys.insert(place.clone(), Keys { list: list(&["user:2", "user:10", "user", "user:2:name", "plain"]), next: Some(7), ..Default::default() });
        assert_eq!(told(&make_lines(&shape, &nothing, vec![cache()], ""))[2..], ["2 plain", "2 user", "2 user: 3+", "more: 5 of Some(1300)", "empty: 2"]);
        shape.open_tables.insert(("r".into(), "1".into(), "user:".into()));
        shape.open_tables.insert(("r".into(), "1".into(), "user:2:".into()));
        shape.keys.get_mut(&place).unwrap().next = None;
        assert_eq!(told(&make_lines(&shape, &nothing, vec![cache()], ""))[2..], ["2 plain", "2 user", "2 user: 3", "3 2", "3 2: 1", "4 name", "3 10", "empty: 2"]);
        shape.keys.insert(place, Keys { failed: Some("No way".into()), ..Default::default() });
        assert_eq!(told(&make_lines(&shape, &nothing, vec![cache()], ""))[2..], ["No way", "empty: 2"]);
    }

    #[test]
    fn a_search_shows_what_the_server_found_by_whole_names() {
        let mut shape = opened();
        shape.keys.insert(("r".into(), "1".into()), Keys { list: list(&["other"]), ..Default::default() });
        let found = |names: &[&str], next| Found { id: "r".into(), database: "1".into(), keys: Keys { list: list(names), next, ..Default::default() } };
        let looked = Looked { keys: vec![found(&["user:1", "user:2"], Some(3))], ..Default::default() };
        assert_eq!(told(&make_lines(&shape, &looked, vec![cache()], "user:*")), ["cache", "1: 1300", "2 user:1", "2 user:2", "more: 2 of None"]);
        let nothing = Looked { keys: vec![found(&[], None)], ..Default::default() };
        assert!(make_lines(&shape, &nothing, vec![cache()], "user:*").is_empty());
    }

    #[test]
    fn a_number_has_its_thousands_apart() {
        assert_eq!([grouped(7), grouped(1300), grouped(1234567)], ["7", "1\u{2009}300", "1\u{2009}234\u{2009}567"]);
    }
}
