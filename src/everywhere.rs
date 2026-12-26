//! Search everywhere (Shift twice): the project's classes, files and other
//! declarations, the tables of your databases (of those opened once) and the
//! app's commands in one list as you type, each kind under its heading; Tab narrows it to one kind, and to the text of the
//! files, which is looked through only there.

use std::{path::PathBuf, rc::Rc, sync::Arc, time::Duration, time::Instant};

use gpui_kit::component::{
    ActiveTheme as _, IndexPath, WindowExt as _,
    command::{CommandGroup, CommandItem, CommandState},
    h_flex,
};
use gpui_kit::*;

use crate::finder::{self, DETAIL, FinderKind, Hit, SymbolSource};
use crate::palette::Entry;
use crate::task::{OpenAs, TaskView};

/// What the list looks through: all of it, or one kind alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    All,
    Classes,
    Files,
    Symbols,
    Tables,
    Actions,
    Text,
}

impl Tab {
    const ORDER: [Tab; 7] = [Tab::All, Tab::Classes, Tab::Files, Tab::Symbols, Tab::Tables, Tab::Actions, Tab::Text];

    fn label(self) -> &'static str {
        match self {
            Tab::All => "All",
            Tab::Classes => "Classes",
            Tab::Files => "Files",
            Tab::Symbols => "Symbols",
            Tab::Tables => "Tables",
            Tab::Actions => "Actions",
            Tab::Text => "Text",
        }
    }

    /// The next one, or the one before (Shift+Tab), round.
    pub fn next(self, back: bool) -> Tab {
        let at = Self::ORDER.iter().position(|t| *t == self).unwrap_or(0);
        let n = Self::ORDER.len();
        Self::ORDER[if back { (at + n - 1) % n } else { (at + 1) % n }]
    }
}

/// Of each kind, how many All shows; a kind alone shows more.
const IN_ALL: usize = 6;
const ALONE: usize = 100;

/// A declaration a class is: what All lists first (not a type parameter).
fn is_class(hit: &Hit) -> bool {
    let what = hit.text.split_once(DETAIL).map_or("", |(_, what)| what);
    let mut words = what.split_whitespace();
    let kind = words.next().unwrap_or("");
    matches!(kind, "class" | "interface" | "struct" | "enum" | "trait" | "type" | "object" | "record" | "protocol" | "union") && words.next() != Some("parameter")
}

/// The declarations found, classes apart from the rest, each best first by
/// how their name matches what was typed (a match at a word's start, a run
/// of it, a short name).
pub fn split_symbols(hits: Vec<Hit>, query: &str) -> (Vec<Hit>, Vec<Hit>) {
    let query: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let name = |hit: &Hit| hit.text.split(DETAIL).next().unwrap_or_default().trim().to_string();
    let mut scored: Vec<(i64, Hit)> = hits.into_iter().map(|hit| (finder::score(&name(&hit), &query).unwrap_or(i64::MIN / 2), hit)).collect();
    // Stable: what the language server put first stays first among equals.
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let (classes, rest): (Vec<_>, Vec<_>) = scored.into_iter().map(|(_, hit)| hit).partition(is_class);
    (classes, rest)
}

/// The commands that match, best first, as the palette ranks them.
fn match_actions(entries: &[Entry], query: &str) -> Vec<usize> {
    let query: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if query.is_empty() {
        return (0..entries.len()).collect();
    }
    let mut scored: Vec<(i64, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(ix, e)| {
            let by_label = finder::score(e.label(), &query);
            let by_detail = finder::score(&format!("{} {}", e.label(), e.about()), &query).map(|s| s - 1000);
            by_label.max(by_detail).map(|s| (s, ix))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, ix)| ix).collect()
}

/// A table of one of the databases, as the Database panel opens it.
struct DbTable {
    /// Connection, database, table.
    key: (String, String, String),
    /// Its connection's name and its database.
    place: String,
    production: bool,
    /// Its connection is listed in the task in view (`db::seen`).
    here: bool,
}

/// The tables known: of the schemas read in this run, and of those kept on disk; the Redis keys read in the panel.
fn tables_known(read: Vec<(String, Arc<crate::db::schema::Schema>)>, keys: Vec<(String, String, Arc<Vec<crate::db::redis_keys::Key>>)>, task: &std::path::Path) -> Vec<DbTable> {
    let connections = crate::db::config::list();
    let ids: Vec<String> = connections.iter().map(|c| c.id.clone()).collect();
    let mut all = Vec::new();
    for (id, database, keys) in keys {
        let Some(connection) = connections.iter().find(|c| c.id == id) else { continue };
        let here = crate::db::seen::fits(connection, task);
        let place = format!("{} · {database}", connection.name);
        all.extend(keys.iter().map(|k| DbTable { key: (id.clone(), database.clone(), k.name.clone()), place: place.clone(), production: connection.production, here }));
    }
    let mut seen: std::collections::HashSet<(String, String)> = Default::default();
    for (id, schema) in read.into_iter().chain(crate::db::schema_cache::read_all(&ids).into_iter().map(|(id, schema)| (id, Arc::new(schema)))) {
        let Some(connection) = connections.iter().find(|c| c.id == id) else { continue };
        if connection.driver.is_system(&schema.database) || !seen.insert((id.clone(), schema.database.clone())) {
            continue;
        }
        let here = crate::db::seen::fits(connection, task);
        all.extend(schema.tables.iter().map(|t| DbTable {
            key: (id.clone(), schema.database.clone(), t.name.clone()),
            place: format!("{} · {}", connection.name, schema.database),
            production: connection.production,
            here,
        }));
    }
    all
}

/// The tables that match, best first; the same name of two connections in their order. Those of other projects'
/// connections last, or only counted unless `all`.
fn match_tables(tables: &[DbTable], query: &str, all: bool) -> (Vec<usize>, usize) {
    let query: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let scored = tables.iter().enumerate().filter_map(|(ix, t)| {
        let by_place = finder::score(&format!("{} {}", t.place, t.key.2), &query).map(|s| s - 1000);
        finder::score(&t.key.2, &query).max(by_place).map(|s| (s, ix))
    });
    let mut scored: Vec<(i64, usize)> = scored.collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let (here, others): (Vec<usize>, Vec<usize>) = scored.into_iter().map(|(_, ix)| ix).partition(|ix| tables[*ix].here);
    let more = if all { 0 } else { others.len() };
    (here.into_iter().take(ALONE).chain(others.into_iter().take(if all { ALONE } else { 0 })).collect(), more)
}

fn table_item(table: &DbTable) -> CommandItem {
    let (name, place, production) = (table.key.2.clone(), table.place.clone(), table.production);
    CommandItem::new().label(format!("{name} {place}")).child(move |_, cx| {
        let color = if production { crate::theme::signals(cx).bad } else { cx.theme().muted_foreground };
        h_flex()
            .gap_2()
            .flex_1()
            .min_w_0()
            .items_center()
            .child(svg().path("side-icons/table.svg").size(px(14.)).flex_none().text_color(color))
            .child(div().flex_none().max_w_full().truncate().child(name.clone()))
            .child(div().min_w_0().truncate().text_xs().text_color(cx.theme().muted_foreground).child(place.clone()))
    })
}

/// A row of the list: a place in a file, a table, or a command.
#[derive(Clone)]
enum Row {
    Hit(Hit),
    Table(usize),
    /// So many tables more, of the connections listed in other projects: chosen, they are shown too.
    Elsewhere(usize),
    Action(usize),
}

/// What choosing a row does.
enum Chosen {
    /// The list stays, with the tables of other projects in it.
    ShowElsewhere,
    Run(Rc<dyn Fn(&mut Window, &mut App)>),
    Open(PathBuf, u32, u32, OpenAs),
}

pub struct Everywhere {
    tab: Tab,
    query: String,
    /// The task in view's worktree and its files; none without a task.
    root: Option<PathBuf>,
    files: Arc<Vec<String>>,
    symbols: Option<SymbolSource>,
    entries: Rc<Vec<Entry>>,
    task: WeakEntity<TaskView>,
    classes: Vec<Hit>,
    others: Vec<Hit>,
    found_files: Vec<Hit>,
    actions: Vec<usize>,
    /// The tables of the databases, and those found.
    tables: Arc<Vec<DbTable>>,
    found_tables: Vec<usize>,
    /// Those found of other projects' connections, not shown unless asked.
    elsewhere: usize,
    show_elsewhere: bool,
    _known: Task<()>,
    _tables: Task<()>,
    text: Vec<Hit>,
    /// The sections shown, each kind's rows; only those with rows, in the
    /// order the list has them (a confirmed index names one by position).
    shown: Rc<Vec<(Tab, Vec<Row>)>>,
    _files: Task<()>,
    _symbols: Task<()>,
    _text: Task<()>,
    /// The text is being looked through.
    searching: bool,
    /// The language servers are asked; what is typed, to be asked; what the
    /// declarations shown answer.
    asking: bool,
    want: Option<String>,
    answered: Option<String>,
}

impl Everywhere {
    pub fn query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query = query.to_string();
        let query = query.trim().to_string();
        self.actions = match_actions(&self.entries, &query);
        if self.root.is_some() {
            let (files, typed) = (self.files.clone(), query.clone());
            self._files = cx.spawn(async move |this, cx| {
                let hits = cx.background_spawn(async move { finder::match_files(&files, &typed) }).await;
                let _ = this.update(cx, |e, cx| {
                    e.found_files = hits;
                    e.arrange(cx);
                });
            });
        }
        if self.symbols.is_some() && !query.is_empty() {
            self.want = Some(query.clone());
            // Asked once the servers answer what is asked now; till a question goes, each key waits again.
            if !self.asking {
                self.ask_symbols(cx);
            }
        } else {
            self._symbols = Task::ready(());
            (self.asking, self.want, self.answered) = (false, None, None);
            (self.classes, self.others) = Default::default();
        }
        self.find_tables(cx);
        self.search_text(cx);
        self.arrange(cx);
    }

    pub(crate) fn show_elsewhere(&mut self, cx: &mut Context<Self>) {
        self.show_elsewhere = true;
        // All takes a few of each kind: alone there is room for them.
        self.set_tab(Tab::Tables, cx);
        self.find_tables(cx);
    }

    fn find_tables(&mut self, cx: &mut Context<Self>) {
        let (tables, typed, all) = (self.tables.clone(), self.query.trim().to_string(), self.show_elsewhere);
        if tables.is_empty() {
            return;
        }
        self._tables = cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move { match_tables(&tables, &typed, all) }).await;
            let _ = this.update(cx, |e, cx| {
                (e.found_tables, e.elsewhere) = found;
                e.arrange(cx);
            });
        });
    }

    /// The declarations named as typed, after a pause in typing: one question
    /// at a time (each holds a thread till the servers answer), what is typed
    /// then asked after it; an answer to what is no longer typed is dropped.
    fn ask_symbols(&mut self, cx: &mut Context<Self>) {
        self._symbols = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let Ok(Some((symbols, typed))) = this.update(cx, |e, _| {
                e.asking = true;
                e.symbols.clone().zip(e.want.clone())
            }) else {
                return;
            };
            let asked = typed.clone();
            let found = cx.background_spawn(async move { split_symbols(symbols(&asked), &asked) }).await;
            let _ = this.update(cx, |e, cx| {
                e.asking = false;
                match e.want.clone() {
                    Some(want) if want == typed => {
                        (e.classes, e.others) = found;
                        e.answered = Some(typed);
                        e.arrange(cx);
                    }
                    Some(_) => e.ask_symbols(cx),
                    None => {}
                }
            });
        });
    }

    /// Whether a kind can be looked for here: none of the project's without a
    /// task in view; on another machine, its files and the commands (its
    /// declarations and text are not read there).
    fn offers(&self, tab: Tab) -> bool {
        match tab {
            Tab::All | Tab::Actions => true,
            Tab::Files => self.root.is_some(),
            // Opened in a tab of the task in view.
            Tab::Tables => self.root.is_some() && !self.tables.is_empty(),
            Tab::Classes | Tab::Symbols | Tab::Text => self.root.as_ref().is_some_and(|root| !crate::hosts::is_remote(root)),
        }
    }

    /// The next kind offered, or the one before.
    fn next_tab(&self, back: bool) -> Tab {
        let mut tab = self.tab.next(back);
        while !self.offers(tab) {
            tab = tab.next(back);
        }
        tab
    }

    /// The files' text, looked through only when that kind alone is asked
    /// for: on every key over the whole project it would be slow.
    fn search_text(&mut self, cx: &mut Context<Self>) {
        let query = self.query.trim().to_string();
        let Some(root) = self.root.clone().filter(|_| self.tab == Tab::Text && query.chars().count() >= 2) else {
            self._text = Task::ready(());
            self.searching = false;
            self.text.clear();
            return;
        };
        self.searching = true;
        self._text = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            // Dropped with this task when a newer query comes: the walk ends.
            let stop = crate::search::StopOnDrop::default();
            let flag = stop.flag();
            let hits = cx.background_spawn(async move { finder::grep(&root, &query, false, "", &flag) }).await;
            let _ = this.update(cx, |e, cx| {
                e.searching = false;
                e.text = hits;
                e.arrange(cx);
            });
        });
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab != tab && self.offers(tab) {
            self.tab = tab;
            self.search_text(cx);
            self.arrange(cx);
        }
    }

    /// The sections for the tab: All takes a few of each kind, best first,
    /// classes before files, files before the other declarations, commands
    /// last; one kind alone takes many. Nothing typed, All lists nothing.
    /// Every section is there, an empty one too (the list draws no head for
    /// it): the row in hand stays on its item as slower kinds come in.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let limit = if self.tab == Tab::All { IN_ALL } else { ALONE };
        let typed = !self.query.trim().is_empty();
        let wanted = |kind: Tab| (self.tab == Tab::All && kind != Tab::Text && typed) || self.tab == kind;
        let hits = |hits: &[Hit]| hits.iter().take(limit).cloned().map(Row::Hit).collect::<Vec<_>>();
        let sections = [
            (Tab::Classes, hits(&self.classes)),
            (Tab::Files, hits(&self.found_files)),
            (Tab::Symbols, hits(&self.others)),
            (Tab::Tables, self.found_tables.iter().take(if self.tab == Tab::Tables { usize::MAX } else { limit }).map(|&ix| Row::Table(ix)).chain((self.elsewhere > 0).then_some(Row::Elsewhere(self.elsewhere))).collect()),
            (Tab::Actions, self.actions.iter().take(limit).map(|&ix| Row::Action(ix)).collect()),
            (Tab::Text, hits(&self.text)),
        ];
        self.shown = Rc::new(sections.into_iter().map(|(kind, rows)| (kind, if wanted(kind) { rows } else { Vec::new() })).collect());
        // Its window draws the dialog again (`open`).
        cx.notify();
    }

    fn chosen(&self, index: IndexPath) -> Option<Chosen> {
        let (kind, rows) = self.shown.get(index.section)?;
        Some(match rows.get(index.row)? {
            Row::Action(ix) => Chosen::Run(self.entries.get(*ix)?.run()),
            Row::Elsewhere(_) => Chosen::ShowElsewhere,
            Row::Table(ix) => {
                let table = self.tables.get(*ix)?;
                let (task, key) = (self.task.clone(), table.key.clone());
                Chosen::Run(Rc::new(move |window, cx| {
                    let _ = task.update(cx, |t, cx| t.db_table(key.clone(), None, window, cx));
                }))
            }
            Row::Hit(hit) => {
                // A file is opened to work in; a declaration or a line, to look at.
                let how = if *kind == Tab::Files { OpenAs::Kept } else { OpenAs::Preview };
                Chosen::Open(self.root.as_ref()?.join(&hit.path), hit.line.saturating_sub(1), hit.col, how)
            }
        })
    }

    #[cfg(all(test, unix))]
    pub fn sections(&self) -> Vec<(Tab, Vec<String>)> {
        let name = |row: &Row| match row {
            Row::Hit(hit) if hit.line == 0 => hit.path.clone(),
            Row::Hit(hit) => hit.text.split(DETAIL).next().unwrap_or_default().trim().to_string(),
            Row::Table(ix) => self.tables[*ix].key.2.clone(),
            Row::Elsewhere(more) => crate::db::seen::more(*more),
            Row::Action(ix) => self.entries[*ix].label().to_string(),
        };
        self.shown.iter().filter(|(_, rows)| !rows.is_empty()).map(|(kind, rows)| (*kind, rows.iter().map(name).collect())).collect()
    }
}

/// Opens the list over the window. `root`, `files` and `symbols` are the
/// task in view's; without one only commands are found.
pub fn open(
    root: Option<PathBuf>,
    files: Arc<Vec<String>>,
    symbols: Option<SymbolSource>,
    entries: Vec<Entry>,
    task: WeakEntity<TaskView>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Everywhere> {
    let command = cx.new(|cx| CommandState::new(window, cx));
    let everywhere = cx.new(|_| Everywhere {
        tab: Tab::All,
        query: String::new(),
        root,
        files,
        symbols,
        entries: Rc::new(entries),
        task,
        classes: Vec::new(),
        others: Vec::new(),
        found_files: Vec::new(),
        actions: Vec::new(),
        tables: Arc::default(),
        found_tables: Vec::new(),
        elsewhere: 0,
        show_elsewhere: false,
        _known: Task::ready(()),
        _tables: Task::ready(()),
        text: Vec::new(),
        shown: Rc::default(),
        _files: Task::ready(()),
        _symbols: Task::ready(()),
        _text: Task::ready(()),
        searching: false,
        asking: false,
        want: None,
        answered: None,
    });
    everywhere.update(cx, |e, cx| {
        e.query("", cx);
        if let Some(root) = e.root.clone() {
            let (read, keys) = (crate::task::schemas_read(cx), crate::task::keys_read(cx));
            let known = cx.background_spawn(async move { tables_known(read, keys, &root) });
            e._known = cx.spawn(async move |this, cx| {
                let known = known.await;
                let _ = this.update(cx, |e, cx| {
                    e.tables = Arc::new(known);
                    e.find_tables(cx);
                    cx.notify();
                });
            });
        }
    });
    // The dialog's content reads the sections as the window draws: drawn again as they change.
    window.observe(&everywhere, cx, |_, window, _| window.refresh()).detach();
    let opened = everywhere.clone();
    crate::command_dialog::open(command, 720., window, cx, move |content, command, _, cx| {
        let (tab, shown, entries, tables, searching, offered) = {
            let e = everywhere.read(cx);
            (e.tab, e.shown.clone(), e.entries.clone(), e.tables.clone(), e.searching, Tab::ORDER.map(|t| e.offers(t)))
        };
        let tabs = everywhere.clone();
        let mut list = crate::command_dialog::list(command, "Search everywhere: classes, files, symbols, tables, actions…", 460.)
            .empty({
                let e = everywhere.read(cx);
                // Asked, or to be asked once typing pauses: not "nothing" yet.
                let (typed, busy) = (!e.query.trim().is_empty(), e.searching || e.asking || (e.want.is_some() && e.want != e.answered));
                move |_, _, cx| {
                    let said = match (typed, busy) {
                        (true, true) => "Looking…",
                        (true, false) => "Nothing found",
                        (false, _) => "Type: classes, files, symbols, tables and commands; Tab for one kind",
                    };
                    div().p_3().text_sm().text_color(cx.theme().muted_foreground).child(said)
                }
            })
            .header(move |_, _, cx| {
                let muted = cx.theme().muted_foreground;
                crate::command_dialog::kinds(cx)
                    .children(Tab::ORDER.into_iter().zip(offered).filter(|(_, offered)| *offered).map(|(which, _)| {
                        let current = which == tab;
                        let owner = tabs.clone();
                        crate::command_dialog::kind(SharedString::from(format!("everywhere-{}", which.label())), which.label(), current, cx)
                            .on_click(move |_, _, cx| owner.update(cx, |e, cx| e.set_tab(which, cx)))
                    }))
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(muted).child(if searching { "Searching the text…" } else { "Tab: the next kind" }))
            });
        for (kind, rows) in shown.iter() {
            let items = rows.iter().map(|row| match row {
                Row::Hit(hit) => finder::item(
                    hit,
                    match kind {
                        Tab::Files => FinderKind::Files,
                        // Under one head, each says its file.
                        Tab::Text => FinderKind::Places,
                        _ => FinderKind::Symbols,
                    },
                ),
                Row::Table(ix) => table_item(&tables[*ix]),
                Row::Elsewhere(more) => {
                    let said = crate::db::seen::more(*more);
                    CommandItem::new().label(said.clone()).child(move |_, cx| div().text_color(cx.theme().muted_foreground).child(said.clone()))
                }
                Row::Action(ix) => crate::palette::entry_item(&entries[*ix]),
            });
            list = list.group(CommandGroup::new().label(kind.label()).items(items));
        }
        let (query_owner, confirm_owner, next_owner, back_owner) = (everywhere.clone(), everywhere.clone(), everywhere.clone(), everywhere.clone());
        content.child(
            div()
                // Tab goes to the next kind, Shift+Tab back: taken before the input
                // (which would indent) and the window (which would move focus).
                .capture_action(move |_: &gpui_kit::component::input::IndentInline, _, cx| {
                    next_owner.update(cx, |e, cx| e.set_tab(e.next_tab(false), cx));
                    cx.stop_propagation();
                })
                .capture_action(move |_: &gpui_kit::component::input::OutdentInline, _, cx| {
                    back_owner.update(cx, |e, cx| e.set_tab(e.next_tab(true), cx));
                    cx.stop_propagation();
                })
                .child(
                    list.on_query(move |query, _, cx| {
                        query_owner.update(cx, |e, cx| e.query(query, cx));
                    })
                    .on_confirm(move |index, window, cx| {
                        // Read, then done outside: a command may open this list's like again.
                        let chosen = confirm_owner.read(cx).chosen(index);
                        let task = confirm_owner.read(cx).task.clone();
                        if let Some(Chosen::ShowElsewhere) = chosen {
                            return confirm_owner.update(cx, |e, cx| e.show_elsewhere(cx));
                        }
                        window.close_dialog(cx);
                        match chosen {
                            Some(Chosen::Run(run)) => run(window, cx),
                            Some(Chosen::Open(path, line, col, how)) => {
                                let _ = task.update(cx, |t, cx| t.open_file_as(path, line, col, how, window, cx));
                            }
                            Some(Chosen::ShowElsewhere) | None => {}
                        }
                    }),
                ),
        )
    });
    opened
}

/// A modifier tapped twice, nothing between, the second tap soon after the first: Search everywhere's keys where
/// they are such taps ("shift shift"). gpui tells a clean tap as a keystroke of the modifier's name alone, and
/// every other key too; what else comes between is said by `forget`.
#[derive(Default)]
pub struct Taps {
    last: Option<Instant>,
}

/// The most between the two taps.
pub const TAPS_APART: Duration = Duration::from_millis(400);

impl Taps {
    /// Something else than a tap came: a press of the pointer (Shift+click
    /// twice), a turn of the wheel (Shift+wheel scrolls sideways), a key let
    /// go (one an input method took, which gpui is told only on its way up:
    /// a Korean ㅆ, a capital in a composition). The tap before it is none of
    /// a pair.
    pub fn forget(&mut self) {
        self.last = None;
    }

    /// A keystroke as gpui tells it, `modifier` the one whose taps are asked for (gpui's name: "shift",
    /// "control"…): true on the second tap.
    pub fn keystroke(&mut self, keystroke: &Keystroke, modifier: &str, at: Instant) -> bool {
        let tap = keystroke.key == modifier && keystroke.modifiers == Modifiers::default() && keystroke.key_char.is_none();
        if !tap {
            self.last = None;
            return false;
        }
        if self.last.is_some_and(|last| at.saturating_duration_since(last) <= TAPS_APART) {
            self.last = None;
            return true;
        }
        self.last = Some(at);
        false
    }
}

/// The modifier whose double tap `keys` are (Settings' "shift shift", "ctrl ctrl"…), as gpui names its tap.
pub fn tapped_modifier(keys: &str) -> Option<&'static str> {
    let mut words = keys.split_whitespace();
    let (Some(first), Some(second), None) = (words.next(), words.next(), words.next()) else { return None };
    if first != second {
        return None;
    }
    Some(match first {
        "shift" => "shift",
        "ctrl" | "control" => "control",
        "alt" => "alt",
        "cmd" | "platform" | "super" => "platform",
        "fn" | "function" => "function",
        _ => return None,
    })
}

#[cfg(test)]
#[path = "everywhere/tests/everywhere.rs"]
mod tests;

// It scripts a repository with bash, which Windows lacks or has as WSL's.
#[cfg(all(test, unix))]
#[path = "everywhere/tests/window.rs"]
mod window_tests;
