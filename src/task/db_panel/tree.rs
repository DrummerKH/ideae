//! What the panel has read of the connections, the same in every task, and
//! the lines it makes: of what is open, or of what a search finds, in the
//! databases read before too.

use super::keys::{Found, Keys};
use super::*;

#[derive(Clone)]
pub(super) enum Load<T> {
    /// The read under way: what comes from another is of no use.
    Loading(u64),
    Ready(T),
    Failed(String),
}

impl<T> From<Result<T, String>> for Load<T> {
    fn from(result: Result<T, String>) -> Self {
        result.map_or_else(Load::Failed, Load::Ready)
    }
}

/// One line of the panel. `held`: open for what a search found in it, whatever its arrow says.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Line {
    Group { production: bool },
    /// The connections listed in other projects alone, folded; in a search, those of them it finds something in.
    Others { count: usize, open: bool },
    Connection { id: String, name: String, detail: String, color: Option<u8>, production: bool, open: bool, held: bool },
    /// The server's own databases, folded.
    /// Of Redis the databases with no key (`empty`).
    System { id: String, count: usize, open: bool, held: bool, empty: bool },
    Database { id: String, name: String, open: bool, held: bool, system: bool, keys: Option<u64> },
    /// Redis keys that begin the same, up to a colon: `key`'s last is that beginning. `partly`: more may be unread.
    Folder { key: TableKey, label: String, count: usize, partly: bool, depth: usize, open: bool },
    /// `label`: what its folders do not say of its name.
    Key { key: TableKey, label: String, kind: String, depth: usize },
    /// The next portion of the keys: of all, or of those a search `found`.
    More { id: String, database: String, depth: usize, read: usize, total: Option<u64>, reading: bool, found: bool },
    Table { key: TableKey, view: bool, columns: usize, driver: config::Driver, open: bool, held: bool },
    Column { name: String, kind: String, key: String, nullable: bool },
    /// An index or a foreign key under its table, or a routine after the tables.
    Detail { depth: usize, label: String, about: String },
    /// Being read, or why it was not.
    Note { depth: usize, text: String, failed: bool },
}

impl Line {
    /// Its name in the panel, for one that can be selected.
    pub fn id(&self) -> Option<String> {
        Some(match self {
            Line::Others { .. } => "db-others".into(),
            Line::Connection { id, .. } => format!("db-c-{id}"),
            Line::System { id, .. } => format!("db-s-{id}"),
            Line::Database { id, name, .. } => format!("db-d-{id}-{name}"),
            Line::Table { key, .. } | Line::Key { key, .. } => table_line(key),
            Line::Folder { key: (id, database, prefix), .. } => format!("db-f-{id}-{database}-{prefix}"),
            Line::More { id, database, .. } => format!("db-m-{id}-{database}"),
            _ => return None,
        })
    }

    pub fn is_open(&self) -> Option<bool> {
        match self {
            Line::Others { open, .. } | Line::Connection { open, .. } | Line::System { open, .. } | Line::Database { open, .. } => Some(*open),
            Line::Table { open, .. } | Line::Folder { open, .. } => Some(*open),
            _ => None,
        }
    }

    pub fn is_held(&self) -> bool {
        matches!(self, Line::Connection { held: true, .. } | Line::System { held: true, .. } | Line::Database { held: true, .. } | Line::Table { held: true, .. })
    }

    pub fn depth(&self) -> usize {
        match self {
            Line::Group { .. } | Line::Others { .. } | Line::Connection { .. } => 0,
            Line::System { .. } => 1,
            Line::Database { system, .. } => 1 + usize::from(*system),
            Line::Table { .. } => 3,
            Line::Column { .. } => 4,
            Line::Folder { depth, .. } | Line::Key { depth, .. } | Line::More { depth, .. } | Line::Detail { depth, .. } | Line::Note { depth, .. } => *depth,
        }
    }
}

pub(super) fn table_line((id, database, table): &TableKey) -> String {
    format!("db-t-{id}-{database}-{table}")
}

/// Connection, database, table.
pub(super) type TableKey = (String, String, String);

/// What a search looks in besides what is open.
#[derive(Default)]
pub(super) struct Looked {
    /// The schemas kept on disk, by their connection.
    pub schemas: Vec<(String, Arc<Schema>)>,
    /// The keys Redis servers found.
    pub keys: Vec<Found>,
}

/// What is read and what is open: cheap to copy, for a search made off the UI thread.
#[derive(Default, Clone)]
pub(super) struct Shape {
    pub open: HashSet<String>,
    /// The connections whose own databases of the server are shown.
    pub open_system: HashSet<String>,
    pub open_databases: HashSet<(String, String)>,
    pub open_tables: HashSet<TableKey>,
    pub databases: HashMap<String, Load<Vec<String>>>,
    pub schemas: HashMap<(String, String), Load<Arc<Schema>>>,
    /// Redis's: what is read of a database's keys, and how many each has, where its server tells.
    pub keys: HashMap<(String, String), Keys>,
    pub key_counts: HashMap<String, HashMap<String, u64>>,
}

impl Shape {
    /// The keys of a Redis database; none when its server did not tell.
    pub fn count(&self, id: &str, database: &str) -> Option<u64> {
        self.key_counts.get(id).map(|counts| counts.get(database).copied().unwrap_or(0))
    }
}

#[derive(Default)]
pub(super) struct DbTree {
    pub shape: Shape,
    turn: u64,
    /// Counts every change, so the lines are made again only after one.
    pub changes: u64,
}

impl Global for DbTree {}

impl DbTree {
    pub(super) fn next(&mut self) -> u64 {
        self.turn += 1;
        self.turn
    }
}

/// The tree, to change: its lines are made again.
pub(super) fn edit(cx: &mut App) -> &mut DbTree {
    let tree = cx.default_global::<DbTree>();
    tree.changes += 1;
    tree
}

pub(super) fn load_databases(id: String, fresh: bool, cx: &mut App) {
    let Some(connection) = config::find(&id) else { return };
    let tree = edit(cx);
    if !fresh && tree.shape.databases.get(&id).is_some_and(|l| !matches!(l, Load::Failed(_))) {
        return;
    }
    let turn = tree.next();
    tree.shape.databases.insert(id.clone(), Load::Loading(turn));
    let password = crate::db::password::read_for(&connection, cx);
    cx.spawn(async move |cx| {
        let read = match password.await {
            Ok(password) => cx.background_spawn(crate::procs::on_thread(move || browse::databases(&connection, password))).await,
            Err(e) => Err(crate::db::password::told(&e)),
        };
        cx.update(|cx| {
            let tree = edit(cx);
            if matches!(tree.shape.databases.get(&id), Some(Load::Loading(t)) if *t == turn) {
                let read = read.map(|(names, counts)| {
                    match counts {
                        Some(counts) => tree.shape.key_counts.insert(id.clone(), counts),
                        None => tree.shape.key_counts.remove(&id),
                    };
                    names
                });
                tree.shape.databases.insert(id, read.into());
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// What a database holds: as kept, else from the server; `fresh` is always from the server.
pub(super) fn load_schema(id: String, database: String, fresh: bool, cx: &mut App) {
    let Some(connection) = config::find(&id) else { return };
    let key = (id, database);
    let tree = edit(cx);
    if !fresh && tree.shape.schemas.get(&key).is_some_and(|l| !matches!(l, Load::Failed(_))) {
        return;
    }
    let turn = tree.next();
    tree.shape.schemas.insert(key.clone(), Load::Loading(turn));
    cx.spawn(async move |cx| {
        // What was kept first: the keyring is asked only when there is nothing, or for Refresh.
        let (of, database) = (connection.id.clone(), key.1.clone());
        let kept = if fresh { None } else { cx.background_spawn(async move { schema_cache::read(&of, &database) }).await };
        let read = match kept {
            Some((_, schema)) => Ok(schema),
            None => {
                let password = cx.update(|cx| crate::db::password::read_for(&connection, cx));
                let database = key.1.clone();
                match password.await {
                    Ok(password) => cx.background_spawn(crate::procs::on_thread(move || browse::fresh_schema(&connection, password, &database))).await,
                    Err(e) => Err(crate::db::password::told(&e)),
                }
            }
        };
        cx.update(|cx| {
            let tree = edit(cx);
            if matches!(tree.shape.schemas.get(&key), Some(Load::Loading(t)) if *t == turn) {
                tree.shape.schemas.insert(key, read.map(Arc::new).into());
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// A file read what a database holds, after a change of it too: the panel shows the same, where it is open.
pub(in crate::task) fn schema_read(id: &str, schema: &Arc<Schema>, cx: &mut App) {
    let key = (id.to_string(), schema.database.clone());
    let known = cx.try_global::<DbTree>().and_then(|tree| tree.shape.schemas.get(&key));
    if known.is_none_or(|known| matches!(known, Load::Ready(there) if Arc::ptr_eq(there, schema))) {
        return;
    }
    edit(cx).shape.schemas.insert(key, Load::Ready(schema.clone()));
    cx.refresh_windows();
}

/// The schemas read here that a search over all of them is to have too.
pub fn schemas_read(cx: &App) -> Vec<(String, Arc<Schema>)> {
    let Some(tree) = cx.try_global::<DbTree>() else { return Vec::new() };
    let ready = |((id, _), schema): (&(String, String), &Load<Arc<Schema>>)| if let Load::Ready(schema) = schema { Some((id.clone(), schema.clone())) } else { None };
    tree.shape.schemas.iter().filter_map(ready).collect()
}

/// What the panel read of a connection that changed or is gone: read
/// again when next opened.
pub fn forget_in_panel(id: &str, cx: &mut App) {
    if cx.try_global::<DbTree>().is_none_or(|tree| !tree.shape.databases.contains_key(id) && !tree.shape.schemas.keys().chain(tree.shape.keys.keys()).any(|(of, _)| of == id)) {
        return;
    }
    let shape = &mut edit(cx).shape;
    shape.databases.remove(id);
    shape.schemas.retain(|(of, _), _| of != id);
    shape.keys.retain(|(of, _), _| of != id);
    shape.key_counts.remove(id);
    shape.open.remove(id);
    shape.open_system.remove(id);
    shape.open_databases.retain(|(of, _)| of != id);
    shape.open_tables.retain(|(of, ..)| of != id);
    cx.refresh_windows();
}

/// The most lines a search lists: past them, more has to be typed.
const MOST_FOUND: usize = 2000;
/// The least typed for columns to be looked through: fewer are in most tables.
const COLUMNS_FROM: usize = 3;

/// The panel's lines: development connections, then production ones under
/// a heading, each with what was read of it when opened. A search shows
/// what it finds where it is, its parents opened over it.
pub(super) fn make_lines(shape: &Shape, looked: &Looked, connections: Vec<config::Connection>, filter: &str) -> Vec<Line> {
    let mut lines = Lines { shape, looked, filter, by_column: filter.chars().count() >= COLUMNS_FROM, out: Vec::new() };
    let grouped = connections.iter().any(|c| c.production);
    let mut group = None;
    for connection in &connections {
        let at = lines.out.len();
        lines.connection(connection);
        if grouped && lines.out.len() > at && group != Some(connection.production) {
            group = Some(connection.production);
            lines.out.insert(at, Line::Group { production: connection.production });
        }
        if !filter.is_empty() && lines.out.len() > MOST_FOUND {
            lines.out.truncate(MOST_FOUND);
            lines.out.push(Line::Note { depth: 0, text: "More was found: type more of the name".into(), failed: false });
            break;
        }
    }
    lines.out
}

/// The lines of a task: of the connections listed in it, and, under a line of their own, of the `others`.
pub(super) fn lines_here(shape: &Shape, looked: &Looked, (here, others): (Vec<config::Connection>, Vec<config::Connection>), open: bool, filter: &str) -> Vec<Line> {
    let mut lines = make_lines(shape, looked, here, filter);
    let rest = make_lines(shape, looked, others, filter);
    let count = rest.iter().filter(|l| matches!(l, Line::Connection { .. })).count();
    if count > 0 {
        lines.push(Line::Others { count, open });
        lines.extend(rest.into_iter().filter(|_| open));
    }
    lines
}

pub(super) struct Lines<'a> {
    pub shape: &'a Shape,
    pub looked: &'a Looked,
    filter: &'a str,
    by_column: bool,
    pub out: Vec<Line>,
}

impl<'a> Lines<'a> {
    fn hit(&self, text: &str) -> bool {
        self.filter.is_empty() || text.to_lowercase().contains(self.filter)
    }

    pub(super) fn note(&mut self, depth: usize, text: &str) {
        self.out.push(Line::Note { depth, text: text.into(), failed: false });
    }

    pub(super) fn failed(&mut self, depth: usize, why: &str) {
        self.out.push(Line::Note { depth, text: why.into(), failed: true });
    }

    /// The schema to search: as read here, else as kept on disk.
    fn schema(&self, id: &str, database: &str) -> Option<&'a Arc<Schema>> {
        match self.shape.schemas.get(&(id.to_string(), database.to_string())) {
            Some(Load::Ready(schema)) => Some(schema),
            _ if self.filter.is_empty() => None,
            _ => self.looked.schemas.iter().find(|(of, schema)| of == id && schema.database == database).map(|(_, schema)| schema),
        }
    }

    fn holds(&self, table: &TableMeta) -> bool {
        self.hit(&table.name) || self.hits_column(table)
    }

    fn hits_column(&self, table: &TableMeta) -> bool {
        self.by_column && table.columns.iter().any(|c| self.hit(&c.name))
    }

    fn connection_line(&self, connection: &config::Connection, open: bool, held: bool) -> Line {
        Line::Connection {
            id: connection.id.clone(),
            name: connection.name.clone(),
            detail: format!("{} · {}", connection.driver.name(), connection.host),
            color: connection.color,
            production: connection.production,
            open,
            held,
        }
    }

    fn connection(&mut self, connection: &config::Connection) {
        let id = &connection.id;
        let found = self.hit(&connection.name) || self.hit(&connection.host);
        let redis = connection.driver == config::Driver::Redis;
        if redis && !found {
            let at = self.out.len();
            self.out.push(self.connection_line(connection, true, true));
            self.found_keys(connection);
            if self.out.len() == at + 1 {
                self.out.pop();
            }
            return;
        }
        let read: Vec<String> = match self.shape.databases.get(id) {
            Some(Load::Ready(databases)) => databases.clone(),
            _ if found => Vec::new(),
            _ => self.looked.schemas.iter().filter(|(of, _)| of == id).map(|(_, schema)| schema.database.clone()).collect(),
        };
        // A connection found by its own name shows as it is; else only what in it is found.
        let shown: Vec<String> = if found { read } else { read.into_iter().filter(|d| self.hit(d) || self.schema(id, d).is_some_and(|s| s.tables.iter().any(|t| self.holds(t)))).collect() };
        if !found && shown.is_empty() {
            return;
        }
        let open = self.shape.open.contains(id) || !found;
        self.out.push(self.connection_line(connection, open, !found));
        if !open {
            return;
        }
        if found {
            match self.shape.databases.get(id) {
                Some(Load::Ready(_)) => {}
                Some(Load::Failed(e)) => return self.failed(1, e),
                _ => return self.note(1, "Connecting…"),
            }
        }
        // The server's own, or Redis's with no key.
        let aside = |name: &String| connection.driver.is_system(name) || self.shape.count(id, name) == Some(0);
        let own = |name: &String| connection.database.as_ref() == Some(name) || !aside(name);
        let (mut databases, mut system): (Vec<String>, Vec<String>) = shown.into_iter().partition(own);
        if databases.is_empty() && found {
            // One of Redis's empty ones is enough to open a console on.
            databases = if redis { system.drain(..1.min(system.len())).collect() } else { std::mem::take(&mut system) };
        }
        for database in databases {
            self.database(connection, database, found, false);
        }
        if !system.is_empty() {
            let open = !found || self.shape.open_system.contains(id);
            self.out.push(Line::System { id: id.clone(), count: system.len(), open, held: !found, empty: redis });
            if open {
                for database in system {
                    self.database(connection, database, found, true);
                }
            }
        }
    }

    fn database(&mut self, connection: &config::Connection, name: String, whole: bool, system: bool) {
        let key = (connection.id.clone(), name.clone());
        let whole = whole || self.hit(&name);
        let open = !whole || self.shape.open_databases.contains(&key);
        self.out.push(Line::Database { id: key.0.clone(), name: name.clone(), open, held: !whole, system, keys: self.shape.count(&key.0, &name) });
        if !open {
            return;
        }
        let depth = 2 + usize::from(system);
        if connection.driver == config::Driver::Redis {
            return self.keys(&key, depth);
        }
        let schema = match self.shape.schemas.get(&key) {
            Some(Load::Failed(e)) if whole => return self.failed(depth, e),
            Some(Load::Ready(schema)) => schema.clone(),
            _ if whole => return self.note(depth, "Reading…"),
            _ => match self.schema(&key.0, &name) {
                Some(schema) => schema.clone(),
                None => return,
            },
        };
        let mut tables: Vec<&TableMeta> = schema.tables.iter().filter(|t| whole || self.holds(t)).collect();
        if tables.is_empty() && schema.routines.is_empty() {
            return self.note(depth, "No tables");
        }
        tables.sort_by_cached_key(|t| (t.view, t.name.to_lowercase()));
        for table in tables {
            self.table(connection, &key, &schema, table, whole);
            if !self.filter.is_empty() && self.out.len() > MOST_FOUND {
                return;
            }
        }
        if whole {
            self.out.extend(schema.routines.iter().map(|r| Line::Detail { depth: 3, label: r.name.clone(), about: r.kind.clone() }));
        }
    }

    fn table(&mut self, connection: &config::Connection, (id, database): &(String, String), schema: &Schema, table: &TableMeta, whole: bool) {
        let key: TableKey = (id.clone(), database.clone(), table.name.clone());
        // Found by a column: shown with it, or the search would seem to have found nothing.
        let by_column = !whole && !self.hit(&table.name);
        let open = by_column || self.shape.open_tables.contains(&key);
        self.out.push(Line::Table {
            key,
            view: table.view,
            columns: table.columns.len(),
            driver: connection.driver,
            open,
            held: by_column,
        });
        if !open {
            return;
        }
        let columns: Vec<Line> = table
            .columns
            .iter()
            .filter(|c| !by_column || self.hit(&c.name))
            .map(|c| Line::Column { name: c.name.clone(), kind: c.kind.clone(), key: c.key.clone(), nullable: c.nullable })
            .collect();
        self.out.extend(columns);
        if by_column {
            return;
        }
        let detail = |label: &str, about: String| Line::Detail { depth: 4, label: label.to_string(), about };
        self.out.extend(schema.indexes.iter().filter(|i| i.table == table.name).map(|i| detail(&i.name, format!("{}({})", if i.unique { "unique index " } else { "index " }, i.columns.join(", ")))));
        self.out.extend(schema.foreign_keys.iter().filter(|k| k.table == table.name).map(|k| detail(&k.column, format!("→ {}.{}", k.to_table, k.to_column))));
        self.out.extend(schema.foreign_keys.iter().filter(|k| k.to_table == table.name).map(|k| detail(&k.to_column, format!("← {}.{}", k.table, k.column))));
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, HashSet, Line, Load, Looked, Schema, Shape, config, lines_here, make_lines};

    fn schema(database: &str, tables: &[(&str, &[&str])]) -> Arc<Schema> {
        let rows = tables.iter().flat_map(|(t, columns)| columns.iter().map(|c| (t.to_string(), "BASE TABLE".to_string(), c.to_string(), "int".to_string(), "NO".to_string(), String::new())));
        Arc::new(Schema::from_rows(database.into(), rows.collect::<Vec<_>>()))
    }

    fn connection(id: &str) -> config::Connection {
        serde_json::from_value(serde_json::json!({ "id": id, "name": id, "host": "h", "port": 1, "user": "u" })).unwrap()
    }

    fn told(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| match l {
                Line::Column { name, .. } => name.clone(),
                Line::Detail { label, about, .. } => format!("{label} {about}"),
                Line::Note { text, .. } => text.clone(),
                Line::Group { production } => format!("production: {production}"),
                line => line.id().unwrap(),
            })
            .collect()
    }

    fn shop() -> Shape {
        let mut shape = Shape::default();
        shape.open.insert("a".into());
        shape.databases.insert("a".into(), Load::Ready(["information_schema", "shop"].map(String::from).to_vec()));
        shape.open_databases.insert(("a".into(), "shop".into()));
        shape.schemas.insert(("a".into(), "shop".into()), Load::Ready(schema("shop", &[("orders", &["id", "total"]), ("users", &["id", "email"])])));
        shape
    }

    #[test]
    fn the_server_s_own_databases_are_folded_and_a_table_opens_to_its_columns() {
        let mut shape = shop();
        assert_eq!(told(&make_lines(&shape, &Looked::default(), vec![connection("a")], "")), ["db-c-a", "db-d-a-shop", "db-t-a-shop-orders", "db-t-a-shop-users", "db-s-a"]);
        shape.open_tables.insert(("a".into(), "shop".into(), "users".into()));
        shape.open_system.insert("a".into());
        assert_eq!(told(&make_lines(&shape, &Looked::default(), vec![connection("a")], ""))[3..], ["db-t-a-shop-users", "id", "email", "db-s-a", "db-d-a-information_schema"]);
    }

    #[test]
    fn a_connection_s_own_database_is_not_the_server_s() {
        let mut shape = shop();
        shape.databases.insert("a".into(), Load::Ready(vec!["mysql".into()]));
        assert_eq!(told(&make_lines(&shape, &Looked::default(), vec![connection("a")], "")), ["db-c-a", "db-d-a-mysql"], "all there is");
        shape.databases.insert("a".into(), Load::Ready(vec!["mysql".into(), "sys".into(), "shop".into()]));
        let own = config::Connection { database: Some("sys".into()), ..connection("a") };
        assert_eq!(told(&make_lines(&Shape { open_databases: HashSet::new(), ..shape }, &Looked::default(), vec![own], "")), ["db-c-a", "db-d-a-sys", "db-d-a-shop", "db-s-a"]);
    }

    #[test]
    fn the_connections_of_other_projects_are_under_a_line_of_their_own() {
        let shape = shop();
        let both = || (vec![connection("b")], vec![connection("a")]);
        assert_eq!(told(&lines_here(&shape, &Looked::default(), both(), false, "")), ["db-c-b", "db-others"]);
        assert_eq!(told(&lines_here(&shape, &Looked::default(), both(), true, ""))[..4], ["db-c-b", "db-others", "db-c-a", "db-d-a-shop"]);
        assert_eq!(lines_here(&shape, &Looked::default(), both(), false, "users"), [Line::Others { count: 1, open: false }], "found, though not listed here");
        assert!(lines_here(&shape, &Looked::default(), both(), false, "nowhere").is_empty());
        assert_eq!(told(&lines_here(&shape, &Looked::default(), (vec![connection("a")], Vec::new()), false, "")).last().unwrap(), "db-s-a", "no line with none");
    }

    #[test]
    fn a_search_finds_what_is_closed_and_what_was_read_before() {
        let kept = Looked { schemas: vec![("b".to_string(), schema("old", &[("orders_archive", &["id"]), ("notes", &["email"])]))], ..Default::default() };
        let both = || vec![connection("a"), connection("b")];
        let mut shape = shop();
        shape.open.clear();
        let lines = make_lines(&shape, &kept, both(), "orders");
        assert_eq!(told(&lines), ["db-c-a", "db-d-a-shop", "db-t-a-shop-orders", "db-c-b", "db-d-b-old", "db-t-b-old-orders_archive"]);
        assert!(lines.iter().filter(|l| !matches!(l, Line::Table { .. })).all(Line::is_held), "open for the search alone");
        assert_eq!(told(&make_lines(&shape, &kept, both(), "mail")), ["db-c-a", "db-d-a-shop", "db-t-a-shop-users", "email", "db-c-b", "db-d-b-old", "db-t-b-old-notes", "email"], "by a column too");
        assert_eq!(told(&make_lines(&shape, &kept, both(), "il")), Vec::<String>::new(), "not from two letters");
        assert!(told(&make_lines(&shape, &kept, both(), "nowhere")).is_empty());
    }
}
