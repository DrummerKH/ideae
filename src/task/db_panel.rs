//! The Database panel: the connections, the databases of one opened and the
//! tables of a database opened, read on opening and kept for every task
//! until Refresh; a table's rows in a tab of their own, its DDL, a file
//! into it; a console on any of them is a scratch file on it.
//!
//! An arrow opens a line, a click selects it, a double click goes into it: a
//! table's rows, what a connection or a database holds. Its lines are made
//! when what it read or the connections change, not on every frame, a
//! search's off the UI thread, and only those in view are drawn.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;

use super::*;
use crate::db::{
    browse, config, guard,
    schema::{Schema, TableMeta},
    schema_cache, seen,
};

mod draw;
mod keys;
mod tree;

pub(super) use keys::{grouped, key_gone};
pub use keys::keys_read;
use keys::load_inside;
pub use tree::{forget_in_panel, schemas_read};
pub(super) use tree::schema_read;
use tree::{DbTree, Line, Looked, TableKey, edit, lines_here, load_databases, table_line};

/// What a task's panel shows of the tree: its lines, its search, the line selected.
#[derive(Default)]
pub(super) struct DbView {
    lines: Rc<Vec<Line>>,
    /// The changes of the tree and of the connections (and where they are listed), and the words, the lines were made for.
    made_for: Option<(u64, u64, String)>,
    /// The same of the lines being made.
    making: Option<(u64, u64, String)>,
    _making: Option<Task<()>>,
    search: Option<Entity<InputState>>,
    /// While a search is open: the schemas on disk, the keys the servers found.
    looked: Arc<Looked>,
    _kept: Option<Task<()>>,
    /// The words as Redis is asked for them, and the asking.
    pattern: Vec<u8>,
    _finding: Vec<Task<()>>,
    /// The servers that have not answered.
    finding: usize,
    selected: Option<String>,
    /// The connections of other projects are shown too.
    others: bool,
    /// A line to scroll to once it is there.
    reveal: Option<String>,
}

/// What is done with a table's tab once it is open.
type InTable = Rc<dyn Fn(&mut FileView, &mut Window, &mut Context<FileView>)>;

impl TaskView {
    #[cfg(all(test, unix))]
    pub(super) fn db_selected(&self) -> Option<&str> {
        self.db.selected.as_deref()
    }

    /// The line opened or closed, by its arrow. Closed, a connection or a database lets go of what
    /// it holds; what was open in it is read with it when it opens again, from the schema cache.
    fn db_toggle(&mut self, line: &Line, cx: &mut Context<Self>) {
        // Open for what the search found in it.
        if line.is_held() {
            return;
        }
        if let Line::Others { .. } = line {
            self.db.others = !self.db.others;
            self.db.made_for = None;
            return cx.notify();
        }
        let shape = &mut edit(cx).shape;
        match line {
            Line::Connection { id, .. } => {
                if shape.open.remove(id) {
                    shape.schemas.retain(|(of, _), _| of != id);
                    shape.keys.retain(|(of, _), _| of != id);
                } else {
                    shape.open.insert(id.clone());
                    let databases: Vec<String> = shape.open_databases.iter().filter(|(of, _)| of == id).map(|(_, d)| d.clone()).collect();
                    load_databases(id.clone(), false, cx);
                    for database in databases {
                        load_inside(id.clone(), database, false, cx);
                    }
                }
            }
            Line::System { id, .. } => {
                if !shape.open_system.remove(id) {
                    shape.open_system.insert(id.clone());
                }
            }
            Line::Database { id, name, .. } => {
                let key = (id.clone(), name.clone());
                if shape.open_databases.remove(&key) {
                    shape.schemas.remove(&key);
                    shape.keys.remove(&key);
                } else {
                    shape.open_databases.insert(key);
                    load_inside(id.clone(), name.clone(), false, cx);
                }
            }
            Line::Table { key, .. } | Line::Folder { key, .. } => {
                if !shape.open_tables.remove(key) {
                    shape.open_tables.insert(key.clone());
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Into the line: a table's rows, or what a connection or a database holds.
    fn db_enter(&mut self, line: &Line, window: &mut Window, cx: &mut Context<Self>) {
        match line {
            Line::Table { key, .. } | Line::Key { key, .. } => self.db_table(key.clone(), None, window, cx),
            Line::More { id, database, found, .. } => self.db_more(id, database, *found, cx),
            line => self.db_toggle(line, cx),
        }
    }

    fn db_select(&mut self, line: &Line, window: &mut Window, cx: &mut Context<Self>) {
        self.db.selected = line.id();
        self.db.reveal = None;
        self.keyed = RightPane::Database;
        if self.side_peek != Some(RightPane::Database) {
            self.side_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// The arrows, Enter and Escape in the panel; whether the key was its own.
    pub(super) fn db_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let lines = self.db.lines.clone();
        let at = self.db.selected.as_ref().and_then(|id| lines.iter().position(|l| l.id().as_ref() == Some(id)));
        let line = at.map(|at| &lines[at]);
        let to = match key {
            "down" => at.map_or(0, |at| at + 1)..lines.len(),
            "up" => 0..at.unwrap_or(0),
            // Closed already, or with nothing in it: to the line it is in.
            "left" if line.is_some_and(|l| l.is_open() != Some(true) || l.is_held()) => {
                let depth = line.map_or(0, Line::depth);
                return match lines[..at.unwrap_or(0)].iter().rfind(|l| l.id().is_some() && l.depth() < depth) {
                    Some(parent) => {
                        self.db_go_to(parent.id(), &lines);
                        cx.notify();
                        true
                    }
                    None => true,
                };
            }
            "left" | "right" => {
                if let Some(line) = line.filter(|l| l.is_open() == Some(key == "left")) {
                    self.db_toggle(line, cx);
                }
                return true;
            }
            "enter" => {
                if let Some(line) = line {
                    self.db_enter(line, window, cx);
                }
                return true;
            }
            _ => return false,
        };
        let there = if key == "up" { lines[to].iter().rev().find_map(Line::id) } else { lines[to].iter().find_map(Line::id) };
        if there.is_some() {
            self.db_go_to(there, &lines);
            cx.notify();
        }
        true
    }

    fn db_go_to(&mut self, id: Option<String>, lines: &[Line]) {
        if let Some(at) = lines.iter().position(|l| l.id() == id) {
            self.db_scroll.scroll_to_item(at, ScrollStrategy::Nearest);
            self.db.selected = id;
        }
    }

    /// The table in the panel, opened to its columns, keys and indexes.
    pub(super) fn db_reveal(&mut self, key: TableKey, window: &mut Window, cx: &mut Context<Self>) {
        let (id, database, _) = &key;
        let Some(connection) = config::find(id) else { return };
        // A key's tab says all there is of it.
        if connection.driver == config::Driver::Redis {
            return self.db_table(key, None, window, cx);
        }
        self.db_end_search();
        if !seen::fits(&connection, &self.root) {
            self.db.others = true;
            self.db.made_for = None;
        }
        let shape = &mut edit(cx).shape;
        shape.open.insert(id.clone());
        shape.open_databases.insert((id.clone(), database.clone()));
        if connection.driver.is_system(database) {
            shape.open_system.insert(id.clone());
        }
        shape.open_tables.insert(key.clone());
        load_databases(id.clone(), false, cx);
        load_inside(id.clone(), database.clone(), false, cx);
        self.db.selected = Some(table_line(&key));
        self.db.reveal = self.db.selected.clone();
        self.leave_focus_mode(window, cx);
        self.side_over = true;
        self.keyed = RightPane::Database;
        self.open_panel(RightPane::Database, cx);
        cx.notify();
    }

    /// The table's rows in the tab that is its own, read anew each time it is asked for.
    pub(crate) fn db_table(&mut self, key: TableKey, then: Option<InTable>, window: &mut Window, cx: &mut Context<Self>) {
        let (id, database, name) = key;
        let Some(connection) = config::find(&id) else { return };
        let redis = connection.driver == config::Driver::Redis;
        let path = crate::db::table_tab::path(&id, &database, &name, redis);
        let statement = if redis { crate::db::table_tab::of_key(&name) } else { super::sql_schema::whole_table(connection.driver, &name, "") };
        let writing = cx.background_spawn({
            let path = path.clone();
            async move { crate::db::table_tab::write(&path, &statement) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = writing.await;
            let _ = this.update_in(cx, |this, window, cx| match written {
                Ok(()) => {
                    config::remember(&path, &id, Some(&database));
                    let in_table = move |this: &mut TaskView, ix: usize, window: &mut Window, cx: &mut Context<TaskView>| {
                        if let Some(TabKind::File(file)) = this.tabs.get(ix).map(|t| &t.kind) {
                            file.update(cx, |f, cx| {
                                if !f.sql_holds(cx) {
                                    f.set_table_place(&id, &database, cx);
                                }
                                f.read_table(window, cx);
                                if let Some(then) = &then {
                                    then(f, window, cx);
                                }
                            });
                        }
                    };
                    this.open_file_then(path, 0, 0, OpenAs::Kept, in_table, window, cx);
                }
                Err(e) => window.push_notification(Notification::error(format!("Not opened: {e}")).title("Database"), cx),
            });
        })
        .detach();
    }

    /// A CSV file into the table, in its tab: its rows are read again after.
    pub(super) fn db_import(&mut self, key: TableKey, window: &mut Window, cx: &mut Context<Self>) {
        let name = key.2.clone();
        self.db_table(key, Some(Rc::new(move |f, window, cx| f.import_csv(name.clone(), window, cx))), window, cx);
    }

    /// What creates the table, in a dialog to read and copy.
    pub(super) fn db_definition(&mut self, key: TableKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = config::find(&key.0) else { return };
        if connection.driver == config::Driver::Redis {
            return self.db_table(key, None, window, cx);
        }
        let (_, database, name) = key;
        let password = crate::db::password::read_for(&connection, cx);
        let table = name.clone();
        cx.spawn_in(window, async move |_, cx| {
            let read = match password.await {
                Ok(password) => cx.background_spawn(crate::procs::on_thread(move || browse::definition(&connection, password, &database, &table))).await,
                Err(e) => Err(crate::db::password::told(&e)),
            };
            let _ = cx.update(|window, cx| match read {
                Ok(text) => {
                    window.open_dialog(cx, move |dialog, _, cx| {
                    let (mono, shown, copied) = (cx.theme().mono_font_family.clone(), text.clone(), text.clone());
                    dialog
                        .title(name.clone())
                        .w(px(760.))
                        .content(move |content, _, _| {
                            content.child(div().id("db-ddl").test_support().max_h(px(460.)).overflow_y_scroll().text_sm().font_family(mono.clone()).child(crate::copying::text("db-ddl-text", shown.clone())))
                        })
                        .footer(h_flex().justify_end().child(Button::new("db-ddl-copy").primary().label("Copy").on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                            window.close_dialog(cx);
                        })))
                    });
                }
                Err(e) => window.push_notification(Notification::error(e).title("Database"), cx),
            });
        })
        .detach();
    }

    /// Whether there was one.
    fn db_end_search(&mut self) -> bool {
        self.db.looked = Arc::default();
        (self.db._finding, self.db.finding) = (Vec::new(), 0);
        self.db.search.take().is_some()
    }

    /// The search over the panel's lines, opened or closed.
    fn db_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.db_end_search() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Tables, columns, connections; Redis keys as user:*"));
            cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.db_find_keys(cx);
                }
            })
            .detach();
            input.update(cx, |i, cx| i.focus(window, cx));
            self.db.search = Some(input);
            let ids: Vec<String> = config::list().into_iter().map(|c| c.id).collect();
            let reading = cx.background_spawn(async move { schema_cache::read_all(&ids) });
            self.db._kept = Some(cx.spawn(async move |this, cx| {
                let kept = reading.await.into_iter().map(|(id, schema)| (id, Arc::new(schema))).collect();
                let _ = this.update(cx, |this, cx| {
                    if this.db.search.is_some() {
                        this.db.looked = Arc::new(Looked { schemas: kept, keys: this.db.looked.keys.clone() });
                        this.db.made_for = None;
                        cx.notify();
                    }
                });
            }));
        }
        cx.notify();
    }

    /// Reads again what is open; what is closed is read when opened.
    fn db_refresh(&mut self, only: Option<String>, cx: &mut Context<Self>) {
        let shape = &mut edit(cx).shape;
        let other = |id: &String| only.as_ref().is_some_and(|only| only != id);
        shape.databases.retain(|id, _| other(id));
        shape.schemas.retain(|(id, _), _| other(id));
        shape.keys.retain(|(id, _), _| other(id));
        let open: Vec<String> = shape.open.iter().filter(|id| !other(id)).cloned().collect();
        let databases: Vec<(String, String)> = shape.open_databases.iter().filter(|(id, _)| open.contains(id)).cloned().collect();
        for id in open {
            load_databases(id, true, cx);
        }
        for (id, database) in databases {
            load_inside(id, database, true, cx);
        }
        // What the open files complete with, too.
        for tab in &self.tabs {
            if let TabKind::File(file) = &tab.kind {
                file.update(cx, |f, cx| f.load_schema(cx));
            }
        }
        cx.notify();
    }

    /// A scratch file on the connection and database, with `text` in it;
    /// on a connection, its own database.
    pub(super) fn db_console(&mut self, id: String, database: Option<String>, text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let database = database.or_else(|| config::find(&id).and_then(|c| c.database));
        let making = cx.background_spawn(async move {
            let path = crate::db::scratch::create()?;
            if let Some(text) = text {
                std::fs::write(&path, text)?;
            }
            Ok::<_, std::io::Error>(path)
        });
        cx.spawn_in(window, async move |this, cx| {
            let made = making.await;
            let _ = this.update_in(cx, |this, window, cx| match made {
                Ok(path) => {
                    config::remember(&path, &id, database.as_deref());
                    this.open_file(path, 0, window, cx);
                }
                Err(e) => window.push_notification(Notification::error(format!("No console: {e}")).title("Database"), cx),
            });
        })
        .detach();
    }

    fn db_edit(id: Option<String>, window: &mut Window, cx: &mut App) {
        super::sql_dialog::connection_dialog(id, None, window, cx);
    }

    pub(super) fn db_panel_tools(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let drawn = move |id: &'static str, drawing: &'static str, tip: &'static str| Button::new(id).xsmall().ghost().child(svg().path(drawing).size(px(14.)).text_color(muted)).tooltip(tip);
        vec![
            drawn("db-add", "side-icons/plus.svg", "New connection…").on_click(|_, window, cx| Self::db_edit(None, window, cx)).into_any_element(),
            drawn("db-search", "side-icons/search.svg", "Search the tables, of closed connections too").on_click(cx.listener(|this, _, window, cx| this.db_search(window, cx))).into_any_element(),
            drawn("db-refresh", "side-icons/rotate-cw.svg", "Read the open connections again")
                .on_click(cx.listener(|this, _, _, cx| this.db_refresh(None, cx)))
                .into_any_element(),
            drawn("db-settings", "side-icons/settings.svg", "Database settings: connections, bastions, import, production")
                .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::DatabaseSettings), cx))
                .into_any_element(),
        ]
    }

    /// The lines, made again if what they are of changed: a search's in the background, the ones
    /// before it shown meanwhile.
    pub(super) fn db_lines(&mut self, cx: &mut Context<Self>) {
        if !self.panel_shown(RightPane::Database) {
            return;
        }
        let filter = self.db.search.as_ref().map(|i| i.read(cx).value().trim().to_lowercase()).unwrap_or_default();
        let wanted = (cx.default_global::<DbTree>().changes, config::generation() + seen::generation(), filter);
        if self.db.made_for.as_ref() == Some(&wanted) || (self.db.making.as_ref() == Some(&wanted) && self.db.made_for.is_some()) {
            return;
        }
        let (connections, others) = (seen::parted(&self.root), self.db.others);
        if wanted.2.is_empty() {
            self.db.lines = Rc::new(lines_here(&cx.default_global::<DbTree>().shape, &Looked::default(), connections, others, ""));
            (self.db.made_for, self.db.making, self.db._making) = (Some(wanted), None, None);
            if let Some(at) = self.db.reveal.as_ref().and_then(|id| self.db.lines.iter().position(|l| l.id().as_ref() == Some(id))) {
                self.db_scroll.scroll_to_item(at, ScrollStrategy::Center);
                self.db.reveal = None;
            }
            return;
        }
        let (shape, kept, words) = (cx.default_global::<DbTree>().shape.clone(), self.db.looked.clone(), wanted.2.clone());
        let made = cx.background_spawn(async move { lines_here(&shape, &kept, connections, others, &words) });
        self.db.making = Some(wanted.clone());
        self.db.made_for.get_or_insert_default();
        self.db._making = Some(cx.spawn(async move |this, cx| {
            let lines = made.await;
            let _ = this.update(cx, |this, cx| {
                this.db.lines = Rc::new(lines);
                (this.db.made_for, this.db.making) = (Some(wanted), None);
                cx.notify();
            });
        }));
    }

    pub(super) fn render_db_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let lines = self.db.lines.clone();
        let muted = cx.theme().muted_foreground;
        if lines.is_empty() && self.db.search.is_none() {
            return v_flex()
                .gap_2()
                .px_3()
                .py_3()
                .text_sm()
                .child(div().font_semibold().child("Databases"))
                .child(div().text_xs().text_color(muted).child(
                    "MySQL, MariaDB, PostgreSQL and Redis: the connections, their databases and tables, and a console on any of them.",
                ))
                .child(Button::new("db-first").small().outline().label("New connection…").on_click(|_, window, cx| Self::db_edit(None, window, cx)))
                .child(Button::new("db-first-import").small().ghost().label("Import from DataGrip…").on_click(|_, window, cx| super::sql_dialog::import_dialog(window, cx)))
                .into_any_element();
        }
        let view = cx.weak_entity();
        let search = self.db.search.as_ref().map(|input| div().flex_none().px_2().py_1().child(gpui_kit::component::input::Input::new(input).xsmall().cleanable(true)));
        if lines.is_empty() {
            let said = if self.db.making.is_some() || self.db.finding > 0 { "Looking…" } else { "Nothing found. Tables are searched in the databases opened here at least once, keys in the open Redis connections." };
            return v_flex().children(search).child(div().px_3().py_1().text_xs().text_color(muted).child(said)).into_any_element();
        }
        let (selected, keyboard) = (self.db.selected.clone(), self.side_has_focus.get() && self.keyed == RightPane::Database);
        let list = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                uniform_list("db-panel", lines.len(), move |range, _, cx| {
                    range
                        .map(|ix| {
                            let id = lines[ix].id();
                            let mark = (id.is_some() && id == selected).then_some(keyboard);
                            draw::line(&lines[ix], ix, mark, &view, cx)
                        })
                        .collect()
                })
                .size_full()
                .py_1()
                .text_sm()
                .track_scroll(&self.db_scroll),
            )
            .child(gpui_kit::component::scroll::Scrollbar::vertical(&self.db_scroll));
        v_flex().flex_1().min_h_0().children(search).child(list.flex().flex_col()).into_any_element()
    }
}
