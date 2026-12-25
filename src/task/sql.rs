//! A `.sql` file that runs: a line over its text with the connection and the
//! database, and the results under it, as wide as the file. Only what is
//! asked for runs: the selection, else the statement at the cursor.

use std::{cell::RefCell, collections::VecDeque, ops::Range};

use gpui_kit::component::input::{RangeDecoration, RangeDecorationCollection, RangeDecorationStyle};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::table::{ColumnSort, DataTable, TableEvent, TableState};

use super::sql_grid::{SqlRows, StagedEdit, search_hits};
use super::sql_schema::SharedSchema;
use super::*;
use crate::db::{
    config::{self, Driver},
    export::{self, Format},
    session::{ColumnInfo, ColumnSource, Event, MOST_ROWS, Session},
    statement,
};

mod bar;
mod cells;
mod names;
mod results;
mod run;
mod scratches;

pub(super) use bar::sql_handle;
use cells::cell_menu;
use results::new_table;

actions!(ideae_sql, [RunStatement, RunFile, StopStatement, ExplainStatement, SqlDefinition, ShowTableData, ShowTableDefinition]);

/// The key context of a `.sql` file's editor.
pub const SQL_CONTEXT: &str = "SqlFile";
/// Where its keys work: Ctrl+Enter is a new line in any other input.
pub const SQL_INPUT_CONTEXT: &str = "SqlFile > Input";

/// The text's share of the height over the results, unless dragged.
const TEXT_SHARE: f32 = 0.45;
const LEAST_SHARE: f32 = 0.12;
/// Characters of a value its dialog holds.
const VALUE_SHOWN: usize = 200_000;
/// Lines the Output tab keeps.
const LOG_KEPT: usize = 400;
/// Connections a menu lists without a search over them.
const LISTED_AT_ONCE: usize = 10;
/// Scratch files its menu lists.
const SCRATCH_LISTED: usize = 12;

/// How a file's last run went: statements of a `.sql`, requests of a `.http`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Outcome {
    None,
    Running,
    Failed,
    Done,
}

pub(super) fn is_sql(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "sql" | "ddl" | "redis"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Off,
    Connecting,
    Ready,
    Running,
}

struct SqlResult {
    title: SharedString,
    statement: Range<usize>,
    /// As it ran: the file may have changed since, and an export runs it again.
    sql: String,
    table: Entity<TableState<SqlRows>>,
    /// Rows still coming.
    open: bool,
    /// Cut at the table's limit: a file of it needs the statement run again.
    cut: bool,
    said: Option<SharedString>,
    /// Kept when the next statement runs.
    pinned: bool,
    /// How to read it again with a filter or from another row.
    origin: Option<Origin>,
    /// Each row's fields, one under another, in place of the table.
    row_view: bool,
    /// The connection and database it was read from. A pinned result stays
    /// when the file moves to another: nothing of it may then go to that one.
    from: (Option<String>, Option<String>),
}

impl SqlResult {
    /// There is more of it on the server than here: past its end, or before a page that is not the first.
    fn partial(&self) -> bool {
        self.cut || self.origin.as_ref().is_some_and(|o| o.offset > 0)
    }
}

/// A statement that only reads, and the window onto it the table shows.
#[derive(Clone, Default)]
struct Origin {
    base: String,
    filter: String,
    offset: usize,
    /// A column's place and whether it goes down: the order asked of the server.
    sort: Option<(usize, bool)>,
    /// The primary key's places: rows of equal values stay put from page to page.
    tie_break: Vec<usize>,
    /// Rows of a page, where the server is to send no more: a table's own tab.
    page: Option<usize>,
}

impl Origin {
    /// The statement for this window. Added to where that can be, as a subquery
    /// would lose its order and fails on a join's two columns of one name.
    fn statement(&self) -> String {
        let base = self.base.trim().trim_end_matches(';').trim_end();
        let filter = self.filter.trim();
        if filter.is_empty() && self.sort.is_none() && self.offset == 0 && self.page.is_none() {
            return base.to_string();
        }
        let words = statement::top_words(base);
        let own_order = words.iter().any(|w| w == "order");
        let own_limit = words.iter().any(|w| w == "limit" || w == "fetch");
        let mut order: Vec<String> = self.sort.iter().map(|(column, down)| format!("{}{}", column + 1, if *down { " DESC" } else { "" })).collect();
        order.extend(self.tie_break.iter().filter(|c| self.sort.is_none_or(|(sorted, _)| sorted != **c)).map(|c| (c + 1).to_string()));
        let window = if self.offset > 0 || self.page.is_some() { format!(" LIMIT {} OFFSET {}", self.rows(), self.offset) } else { String::new() };
        if filter.is_empty() && !own_limit && (self.sort.is_none() || !own_order) {
            let by = if own_order || order.is_empty() { String::new() } else { format!(" ORDER BY {}", order.join(", ")) };
            return format!("{base}{by}{window}");
        }
        let condition = if filter.is_empty() { String::new() } else { format!(" WHERE {filter}") };
        let by = if order.is_empty() { String::new() } else { format!(" ORDER BY {}", order.join(", ")) };
        // A table's own tab reads all of one table: nothing to wrap.
        if self.page.is_some() && base.starts_with("SELECT * FROM ") && !own_limit {
            return format!("{base}{condition}{by}{window}");
        }
        format!("SELECT * FROM ({base}) AS ideae_q{condition}{by}{window}")
    }

    fn rows(&self) -> usize {
        self.page.unwrap_or(MOST_ROWS)
    }

    /// Counts all its rows, through its filter.
    fn count(&self) -> String {
        let base = self.base.trim().trim_end_matches(';').trim_end();
        let condition = if self.filter.trim().is_empty() { String::new() } else { format!(" WHERE {}", self.filter.trim()) };
        // A table's own tab reads all of one table: no subquery between its rows and its indexes.
        match base.strip_prefix("SELECT * FROM ").filter(|_| self.page.is_some()) {
            Some(table) => format!("SELECT COUNT(*) FROM {table}{condition}"),
            None => format!("SELECT COUNT(*) FROM ({base}) AS ideae_q{condition}"),
        }
    }

    /// All its rows, through its filter and in its order.
    fn whole(&self) -> String {
        Origin { offset: 0, page: None, ..self.clone() }.statement()
    }

    /// Whether rows can move between pages: nothing orders them.
    fn pages_may_shift(&self) -> bool {
        self.offset > 0 && self.sort.is_none() && self.tie_break.is_empty() && !statement::top_words(&self.base).iter().any(|w| w == "order")
    }
}

/// What a change of a cell needs: where it really is, and how to tell its row.
#[derive(Clone, Debug, PartialEq, Eq)]
struct EditTarget {
    table: String,
    column: String,
    /// The primary key's columns, by name and by their place in the result.
    key: Vec<(String, usize)>,
}

/// The table, column and key of a result's cell, from what the server says
/// they read. None when it is an expression, of a view, of another database,
/// or its table's whole primary key is not in the result.
fn edit_target(schema: &crate::db::schema::Schema, columns: &[ColumnInfo], column: usize) -> Option<EditTarget> {
    let source: &ColumnSource = columns.get(column)?.source.as_ref()?;
    if source.database.as_ref().is_some_and(|d| !d.eq_ignore_ascii_case(&schema.database)) {
        return None;
    }
    let table = schema.table(&source.table).filter(|t| !t.view)?;
    let names: Vec<&str> = table.columns.iter().filter(|c| c.key == "PRI").map(|c| c.name.as_str()).collect();
    if names.is_empty() {
        return None;
    }
    let key: Option<Vec<(String, usize)>> = names
        .iter()
        .map(|name| columns.iter().position(|c| c.source.as_ref().is_some_and(|s| s.table == source.table && s.database == source.database && s.column == *name)).map(|at| ((*name).to_string(), at)))
        .collect();
    Some(EditTarget { table: source.table.clone(), column: source.column.clone(), key: key? })
}

/// The places in a result of its one table's primary key, if it has one to go by.
fn key_places(schema: Option<&crate::db::schema::Schema>, columns: &[ColumnInfo]) -> Vec<usize> {
    let target = schema.and_then(|schema| (0..columns.len()).find_map(|c| edit_target(schema, columns, c)));
    target.map(|target| target.key.into_iter().map(|(_, at)| at).collect()).unwrap_or_default()
}

/// The cells a summary is of.
type SelectionKey = (usize, Range<usize>, Range<usize>, usize);

/// How a selection is copied.
#[derive(Clone, Copy)]
enum CopyAs {
    Format(Format),
    InList,
}

/// Which row and column a change of a cell goes to.
#[derive(Clone)]
struct CellTarget {
    table: String,
    column: String,
    key: Vec<(String, String)>,
}

/// What the panel under the text shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Output,
    History,
    Result(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LogKind {
    Statement,
    Info,
    Failed,
}

/// A line of the Output tab.
struct LogLine {
    at: SharedString,
    text: SharedString,
    kind: LogKind,
    /// Where in the file a failed statement is.
    place: Option<Range<usize>>,
}

pub(super) struct SqlFile {
    /// The tab of a table (`db::table_tab`): its rows alone, the statement not shown.
    pub(super) table: bool,
    /// A Redis key's tab shows this in place of rows.
    pub(super) key: Option<Entity<super::key_tab::KeyView>>,
    /// The results there now go when the next one comes: it is the same read through another window.
    replace_results: bool,
    connection: Option<String>,
    pub(super) database: Option<String>,
    databases: Vec<String>,
    version: Option<SharedString>,
    /// Whether the connection as made is encrypted.
    encrypted: bool,
    status: Status,
    /// How what was last run went, for its row in the sidebar.
    pub(super) outcome: Outcome,
    session: Option<Session>,
    /// What waits for the connection to be made.
    pending: Option<Vec<(Range<usize>, String)>>,
    /// The window onto a statement that the next result is.
    next_origin: Option<Origin>,
    /// The condition over a result, as typed; the result shown keeps the one it was read with.
    filter_input: Option<Entity<gpui_kit::component::input::InputState>>,
    filter_open: bool,
    /// Why the server refused the page, the order or the filter last asked for.
    filter_error: Option<SharedString>,
    /// How many rows there are, and the statement that counted them.
    counted: Option<(String, u64)>,
    /// The values parameters had last.
    parameters: std::collections::HashMap<String, String>,
    history: Rc<Vec<crate::db::history::Entry>>,
    /// The result whose cell changes are on their way to the server.
    applying: Option<usize>,
    applying_added: bool,
    /// To read again when the run ends: rows were added, and the server gave them their keys.
    reread: Option<usize>,
    /// The next run adds its result to those there.
    keep_results: bool,
    /// What the selection in the table adds up to.
    summary: Option<(SelectionKey, crate::db::value::Summary)>,
    _summary: Task<()>,
    /// The statement the cursor is in, framed; where the last error is, filled.
    cursor_mark: Option<RangeDecorationCollection>,
    error_mark: Option<RangeDecorationCollection>,
    cursor_seen: (usize, u64),
    _cursor: Task<()>,
    /// The search over the result shown, when it is open.
    search: Option<Entity<gpui_kit::component::input::InputState>>,
    _search: Task<()>,
    /// What the run under way is made of, for its results to say what they came from.
    running: Vec<(Range<usize>, String)>,
    results: Vec<SqlResult>,
    shown: Tab,
    pub(super) schema: SharedSchema,
    log: VecDeque<LogLine>,
    log_scroll: ScrollHandle,
    panel: bool,
    /// Statements wait for Commit.
    manual: bool,
    /// In manual mode, something ran that Commit or Rollback has not ended.
    uncommitted: bool,
    /// The session's open transaction may hold changes no statement's words told of.
    may_hold: bool,
    mark: Option<RangeDecorationCollection>,
    _pick: Task<()>,
    /// A CSV file chosen and looked at, beside the table being read.
    _import: Task<()>,
    _events: Task<()>,
    _export: Task<()>,
    /// The schema asked for before the file connected, once for a database.
    /// With whether it could not be read then without asking (a password
    /// that asks first): asked again once it can.
    schema_asked: Option<(String, String, bool)>,
    _schema: Task<()>,
}

impl SqlFile {
    pub(super) fn new(path: &std::path::Path) -> Self {
        let choice = config::recall(path);
        if crate::db::scratch::is_scratch(path) {
            crate::db::scratch::opened(path.to_path_buf());
        }
        let mut file = Self::with_choice(path, choice);
        let swept = crate::db::scratch::take_swept();
        if !swept.is_empty() {
            file.say(LogKind::Info, format!("Moved to the trash, not opened for {} days: {}", crate::db::scratch::KEPT_DAYS, swept.join(", ")), None);
        }
        file
    }

    fn with_choice(path: &std::path::Path, choice: Option<config::FileChoice>) -> Self {
        SqlFile {
            table: crate::db::table_tab::is_table(path),
            key: None,
            replace_results: false,
            connection: choice.as_ref().map(|c| c.connection.clone()),
            database: choice.and_then(|c| c.database),
            databases: Vec::new(),
            version: None,
            encrypted: false,
            status: Status::Off,
            outcome: Outcome::None,
            session: None,
            pending: None,
            next_origin: None,
            applying: None,
            applying_added: false,
            reread: None,
            keep_results: false,
            summary: None,
            _summary: Task::ready(()),
            cursor_mark: None,
            error_mark: None,
            cursor_seen: (usize::MAX, 0),
            _cursor: Task::ready(()),
            search: None,
            _search: Task::ready(()),
            filter_input: None,
            filter_open: false,
            filter_error: None,
            counted: None,
            parameters: Default::default(),
            history: Rc::default(),
            running: Vec::new(),
            results: Vec::new(),
            shown: Tab::Output,
            schema: super::sql_schema::shared_schema(path),
            log: VecDeque::new(),
            log_scroll: ScrollHandle::new(),
            panel: false,
            manual: false,
            uncommitted: false,
            may_hold: false,
            mark: None,
            _pick: Task::ready(()),
            _import: Task::ready(()),
            _events: Task::ready(()),
            _export: Task::ready(()),
            schema_asked: None,
            _schema: Task::ready(()),
        }
    }

    pub(super) fn connection_id(&self) -> Option<&str> {
        self.connection.as_deref()
    }

    /// Whether what the file is connected to now is what this result came from.
    fn is_from_here(&self, result: &SqlResult) -> bool {
        result.from.0 == self.connection && result.from.1 == self.database
    }

    /// What a result came from, in words, when that is not where the file is now.
    fn elsewhere(&self, result: &SqlResult) -> Option<String> {
        if self.is_from_here(result) {
            return None;
        }
        let name = result.from.0.as_deref().and_then(config::find).map_or_else(|| "a removed connection".to_string(), |c| c.name);
        Some(match &result.from.1 {
            Some(database) => format!("{name} / {database}"),
            None => name,
        })
    }

    /// What closing the file would lose.
    fn holds(&self, cx: &App) -> bool {
        self.uncommitted || self.key.as_ref().is_some_and(|key| key.read(cx).holds()) || self.results.iter().any(|r| r.table.read(cx).delegate().has_changes())
    }

    pub(super) fn busy(&self) -> bool {
        matches!(self.status, Status::Connecting | Status::Running)
    }

    /// With the task: what runs stops, and the connection closes.
    pub(super) fn end(&mut self) {
        self.session = None;
        self.pending = None;
        self.running.clear();
        (self.uncommitted, self.may_hold) = (false, false);
        self.replace_results = false;
        self._events = Task::ready(());
        self.status = Status::Off;
        if self.outcome == Outcome::Running {
            self.outcome = Outcome::None;
        }
    }

    fn say(&mut self, kind: LogKind, text: impl Into<SharedString>, place: Option<Range<usize>>) {
        let now = crate::state::now();
        self.log.push_back(LogLine { at: crate::local_time::clock(now).into(), text: text.into(), kind, place });
        while self.log.len() > LOG_KEPT {
            self.log.pop_front();
        }
        self.log_scroll.scroll_to_bottom();
    }
}

/// "1 row", "3 rows".
fn rows_said(count: u64) -> String {
    if count == 1 { "1 row".into() } else { format!("{count} rows") }
}

/// Whether a statement changes what the database holds, so the tree and the completions are old.
fn changes_schema(sql: &str) -> bool {
    let first = sql.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    matches!(first.as_str(), "create" | "alter" | "drop" | "rename" | "truncate")
}

/// The database of a `USE name`.
fn used_database(sql: &str) -> Option<String> {
    let mut words = sql.split_whitespace();
    words.next().filter(|w| w.eq_ignore_ascii_case("use"))?;
    let name = words.next()?.trim_matches(|c| matches!(c, '`' | '"' | ';'));
    (words.next().is_none() && !name.is_empty()).then(|| name.to_string())
}

/// Whether the server turned the login down, as against being out of reach.
fn login_refused(message: &str) -> bool {
    ["Access denied", "password authentication failed", "WRONGPASS", "NOAUTH", "no password supplied"].iter().any(|m| message.contains(m))
}

/// Whether running it again only reads: what an export of a cut result does.
fn only_reads(sql: &str) -> bool {
    let lower = sql.to_ascii_lowercase();
    let first = lower.split_whitespace().next().unwrap_or("");
    matches!(first, "select" | "show" | "desc" | "describe" | "explain" | "table" | "values")
        && !lower.split_whitespace().any(|w| w == "into")
        && !lower.contains("for update")
        && !lower.contains("for share")
}

/// What a run takes from the text.
fn pick(driver: Driver, text: &str, selection: Range<usize>, cursor: usize) -> Vec<(Range<usize>, String)> {
    if !selection.is_empty()
        && let Some(selected) = text.get(selection.clone())
    {
        return statement::split_for(driver, selected)
            .into_iter()
            .map(|r| (r.start + selection.start..r.end + selection.start, selected[r].to_string()))
            .collect();
    }
    statement::at(text, &statement::split_for(driver, text), cursor).map(|r| (r.clone(), text[r].to_string())).into_iter().collect()
}

/// A result's name on its tab: the table it reads, else its first word.
fn title_of(sql: &str) -> String {
    let words: Vec<&str> = sql.split_whitespace().collect();
    let from = words.iter().position(|w| w.eq_ignore_ascii_case("from")).and_then(|i| words.get(i + 1));
    let name = from.or(words.first()).copied().unwrap_or("result");
    name.chars().filter(|c| !matches!(c, '`' | '"' | ';' | '(' | ')' | ',')).take(24).collect()
}

fn took(duration: Duration) -> String {
    if duration.as_secs() >= 1 { format!("{:.2} s", duration.as_secs_f32()) } else { format!("{} ms", duration.as_millis()) }
}

/// The handle between the text and the results, dragged.
#[derive(Clone)]
pub(super) struct SqlSplitDrag;

impl Render for SqlSplitDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub(super) fn text_share() -> f32 {
    crate::state::with_settings(|s| s.split_shares.get("sql").copied()).unwrap_or(TEXT_SHARE).clamp(LEAST_SHARE, 1. - LEAST_SHARE)
}

fn set_text_share(share: f32) {
    let mut settings = crate::state::settings();
    settings.split_shares.insert("sql".to_string(), share.clamp(LEAST_SHARE, 1. - LEAST_SHARE));
    crate::state::set_settings(settings);
}

impl FileView {
    pub(super) fn is_table_tab(&self) -> bool {
        self.sql.as_ref().is_some_and(|s| s.table)
    }

    /// The Redis key this tab is of.
    pub(super) fn key(&self) -> Option<&Entity<super::key_tab::KeyView>> {
        self.sql.as_ref()?.key.as_ref()
    }

    /// What a table's or a key's tab is called; none for any other file.
    pub(super) fn table_name(&self, cx: &App) -> Option<String> {
        if crate::db::table_tab::is_key(&self.path) {
            return Some(crate::db::table_tab::key_in(&self.editor.read(cx).text().to_string()));
        }
        self.is_table_tab().then(|| self.path.file_stem().unwrap_or_default().to_string_lossy().into_owned())
    }

    /// The view of the Redis key this file is the tab of.
    pub(super) fn show_key(&mut self, cx: &mut Context<Self>) {
        if !crate::db::table_tab::is_key(&self.path) {
            return;
        }
        let (name, task) = (self.table_name(cx).unwrap_or_default(), self.task.clone());
        if let Some(sql) = &mut self.sql {
            sql.key = Some(cx.new(|_| super::key_tab::KeyView::new(task, sql.connection.clone(), sql.database.clone(), name)));
        }
    }

    /// The first row in view of the table's result and how many are read, once it is whole.
    #[cfg(all(test, unix))]
    pub(super) fn test_result(&self, cx: &App) -> Option<(usize, usize)> {
        let result = self.sql.as_ref()?.results.first().filter(|r| !r.open)?;
        Some((result.origin.as_ref().map_or(0, |o| o.offset), result.table.read(cx).delegate().len()))
    }

    #[cfg(all(test, unix))]
    pub(super) fn test_partial(&self) -> bool {
        self.sql.as_ref().and_then(|s| s.results.first()).is_some_and(SqlResult::partial)
    }

    #[cfg(all(test, unix))]
    pub(super) fn test_edit(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.sql.as_ref().unwrap().results[0].table.clone();
        self.edit_cell(table, row, col, window, cx);
    }

    #[cfg(all(test, unix))]
    pub(super) fn test_condition(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.sql.as_ref().unwrap().filter_input.clone().unwrap();
        input.update(cx, |i, cx| {
            i.set_value(text.to_string(), window, cx);
            i.focus(window, cx);
        });
    }

    /// Its results by name with their rows, and whether one of them is what is shown.
    #[cfg(all(test, unix))]
    pub(super) fn test_results(&self, cx: &App) -> (Vec<(String, usize)>, bool) {
        let sql = self.sql.as_ref().unwrap();
        (sql.results.iter().map(|r| (r.title.to_string(), r.table.read(cx).delegate().len())).collect(), matches!(sql.shown, Tab::Result(_)))
    }

    /// The Output tab's lines, and whether the file waits for nothing.
    #[cfg(all(test, unix))]
    pub(super) fn test_output(&self) -> (Vec<String>, bool) {
        let sql = self.sql.as_ref().unwrap();
        (sql.log.iter().map(|l| l.text.to_string()).collect(), sql.status == Status::Ready)
    }

    /// Whether statements wait for Commit, and whether any does.
    #[cfg(all(test, unix))]
    pub(super) fn test_transaction(&self) -> (bool, bool) {
        self.sql.as_ref().map(|s| (s.manual, s.uncommitted)).unwrap()
    }

    #[cfg(all(test, unix))]
    pub(super) fn test_pin(&mut self, ix: usize) {
        self.sql.as_mut().unwrap().results[ix].pinned = true;
    }

    /// The text of a file as typed over, the cursor at its start.
    #[cfg(all(test, unix))]
    pub(super) fn test_type(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            e.set_value(text.to_string(), window, cx);
            e.set_selected_range(0..0, cx);
        });
    }

    #[cfg(all(test, unix))]
    pub(super) fn test_delete_row(&mut self, at: u32, cx: &mut Context<Self>) {
        let table = self.sql.as_ref().unwrap().results[0].table.clone();
        self.toggle_delete_row(&table, at, cx);
    }

    #[cfg(all(test, unix))]
    pub(super) fn test_import(&mut self, table: &str, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let looked = crate::db::csv::look_at(&path);
        self.confirm_import(table.to_string(), path, looked, window, cx);
    }

    #[cfg(all(test, unix))]
    pub(super) fn test_copy(&mut self, format: Format, cx: &mut Context<Self>) {
        self.copy_as(0, format, cx);
    }

    #[cfg(all(test, unix))]
    pub(super) fn test_save(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_save(0, format, window, cx);
    }

    pub(super) fn sql_panel_open(&self) -> bool {
        self.sql.as_ref().is_some_and(|s| s.panel)
    }

    pub(super) fn sql_busy(&self) -> bool {
        self.sql.as_ref().is_some_and(SqlFile::busy)
    }

    pub(super) fn sql_holds(&self, cx: &App) -> bool {
        self.sql.as_ref().is_some_and(|s| s.holds(cx))
    }

    pub(super) fn end_sql(&mut self, cx: &mut Context<Self>) {
        if let Some(sql) = &mut self.sql {
            sql.end();
            cx.notify();
        }
    }

    pub(super) fn drag_sql_split(&mut self, event: &DragMoveEvent<SqlSplitDrag>, cx: &mut Context<Self>) {
        let bounds = event.bounds;
        if bounds.size.height <= px(0.) {
            return;
        }
        set_text_share((event.event.position.y - bounds.top()) / bounds.size.height);
        cx.notify();
    }

}

/// A statement on one line of the Output tab.
fn one_line(sql: &str) -> String {
    let joined = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    ideae_core::text::ellipsized(&joined, 400).into_owned()
}

#[cfg(test)]
mod tests {
    use super::{ColumnInfo, ColumnSource, Driver, Origin, changes_schema, edit_target, is_sql, login_refused, only_reads, pick, rows_said, title_of, used_database};

    #[test]
    fn what_a_statement_means_for_the_panel() {
        assert!(changes_schema("ALTER TABLE t ADD c INT"));
        assert!(!changes_schema("update t set a = 1"));
        assert_eq!(used_database("USE `shop`").as_deref(), Some("shop"));
        assert_eq!(used_database("use a b"), None);
        assert!(login_refused("MySQL: ERROR 1045 (28000): Access denied for user"));
        assert!(!login_refused("connection refused"));
        assert_eq!((rows_said(1), rows_said(2)), ("1 row".to_string(), "2 rows".to_string()));
    }

    use crate::db::{schema::Schema, value::Kind};

    #[test]
    fn pages_keep_their_order_and_a_sort_goes_to_the_server() {
        let origin = |base: &str, sort, tie_break: Vec<usize>, offset| Origin { base: base.into(), sort, tie_break, offset, ..Default::default() };
        assert_eq!(origin("select * from a join b", None, vec![0], 10000).statement(), "select * from a join b ORDER BY 1 LIMIT 10000 OFFSET 10000", "no subquery: a join can have two columns of a name");
        assert_eq!(origin("select * from t order by x", None, vec![0], 10000).statement(), "select * from t order by x LIMIT 10000 OFFSET 10000", "its own order stays");
        assert_eq!(origin("select * from t", Some((2, true)), vec![0], 0).statement(), "select * from t ORDER BY 3 DESC, 1");
        assert_eq!(origin("select * from t order by x", Some((1, false)), vec![], 0).statement(), "SELECT * FROM (select * from t order by x) AS ideae_q ORDER BY 2");
        assert!(origin("select * from t", None, vec![], 10000).pages_may_shift());
        assert!(!origin("select * from t order by x", None, vec![], 10000).pages_may_shift());
    }

    fn column(name: &str, table: Option<(&str, &str)>) -> ColumnInfo {
        ColumnInfo { name: name.into(), kind: Kind::Text, source: table.map(|(table, column)| ColumnSource { database: Some("shop".into()), table: table.into(), column: column.into() }) }
    }

    #[test]
    fn a_cell_is_changed_only_by_what_the_server_says_it_reads() {
        let row = |t: &str, c: &str, key: &str| (t.to_string(), "BASE TABLE".to_string(), c.to_string(), "int".to_string(), "NO".to_string(), key.to_string());
        let schema = Schema::from_rows("shop".into(), [row("orders", "id", "PRI"), row("orders", "user_id", ""), row("orders", "status", "")]);
        // `SELECT user_id AS id, status`: the alias is not the key.
        assert_eq!(edit_target(&schema, &[column("id", Some(("orders", "user_id"))), column("status", Some(("orders", "status")))], 1), None);
        // `SELECT id, status AS note`: it is `status` that changes.
        let target = edit_target(&schema, &[column("id", Some(("orders", "id"))), column("note", Some(("orders", "status")))], 1).unwrap();
        assert_eq!((target.column.as_str(), target.key), ("status", vec![("id".to_string(), 0)]));
        // An expression, and a table of another database.
        assert_eq!(edit_target(&schema, &[column("id", Some(("orders", "id"))), column("x", None)], 1), None);
        let other = ColumnInfo { name: "status".into(), kind: Kind::Text, source: Some(ColumnSource { database: Some("other".into()), table: "orders".into(), column: "status".into() }) };
        assert_eq!(edit_target(&schema, &[column("id", Some(("orders", "id"))), other], 1), None);
    }

    #[test]
    fn a_count_is_of_all_the_rows_through_the_filter() {
        let table = Origin { base: "SELECT * FROM `t`".into(), page: Some(500), offset: 500, sort: Some((0, true)), ..Default::default() };
        assert_eq!(table.count(), "SELECT COUNT(*) FROM `t`");
        let filtered = Origin { filter: "a = 1".into(), tie_break: vec![1], ..table.clone() };
        assert_eq!(filtered.statement(), "SELECT * FROM `t` WHERE a = 1 ORDER BY 1 DESC, 2 LIMIT 500 OFFSET 500");
        assert_eq!(Origin { filter: "a = 1".into(), ..table }.count(), "SELECT COUNT(*) FROM `t` WHERE a = 1");
        let own = Origin { base: "SELECT a FROM t GROUP BY a;".into(), ..Default::default() };
        assert_eq!(own.count(), "SELECT COUNT(*) FROM (SELECT a FROM t GROUP BY a) AS ideae_q");
    }

    #[test]
    fn a_filter_or_a_page_wraps_the_statement_whole() {
        let origin = |filter: &str, offset| Origin { base: "select * from t limit 5;".into(), filter: filter.into(), offset, ..Default::default() };
        assert_eq!(origin("", 0).statement(), "select * from t limit 5");
        assert_eq!(origin("a = 1", 0).statement(), "SELECT * FROM (select * from t limit 5) AS ideae_q WHERE a = 1");
        assert!(origin("", 10000).statement().ends_with("LIMIT 10000 OFFSET 10000"));
    }

    #[test]
    fn only_what_only_reads_is_run_again_for_an_export() {
        assert!(only_reads("SELECT * FROM t"));
        assert!(only_reads("show tables"));
        assert!(!only_reads("UPDATE t SET a = 1"));
        assert!(!only_reads("select * from t for update"));
        assert!(!only_reads("select * into outfile '/tmp/x' from t"));
        assert!(!only_reads("with x as (select 1) delete from t"));
    }

    #[test]
    fn a_run_takes_the_selection_else_the_statement_at_the_cursor() {
        let text = "select 1;\nselect 2;\nselect 3;";
        let at_cursor = pick(Driver::MySql, text, 12..12, 12);
        assert_eq!(at_cursor.len(), 1);
        assert_eq!(at_cursor[0].1, "select 2");
        assert_eq!(&text[at_cursor[0].0.clone()], "select 2");
        let selected = pick(Driver::MySql, text, 10..text.len(), 0);
        assert_eq!(selected.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), ["select 2", "select 3"]);
        assert_eq!(&text[selected[1].0.clone()], "select 3");
    }

    #[test]
    fn a_result_is_named_after_what_it_reads() {
        assert_eq!(title_of("select *\nfrom `orders` where 1"), "orders");
        assert_eq!(title_of("update users set a = 1"), "update");
        assert_eq!(title_of(r#"SELECT * FROM "public"."orders""#), "public.orders");
    }

    #[test]
    fn only_sql_files_run() {
        assert!(is_sql(std::path::Path::new("a/b.SQL")));
        assert!(!is_sql(std::path::Path::new("a/b.rs")));
    }
}
