use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_cn::terminal::{
    EngineOptions, LocalTerminalOptions, Terminal, TerminalConfig, TerminalEvent, TerminalState, WorkingDirectory,
};
use gpui_kit::base::input::{GutterDecoration, GutterDecorationCollection, OverviewRulerDecoration, OverviewRulerDecorationCollection, OverviewRulerLane};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _, h_flex,
    button::{Button, ButtonVariants as _},
    diff::{Diff, DiffAnnotation, DiffEvent, DiffFile, DiffFileStatus, DiffLinePosition, DiffLineRange, DiffMode, DiffSide, DiffState},
    input::{CodeActionProvider, CompletionProvider, DefinitionProvider, DocumentRangeSemanticTokensProvider, Editor, EditorState, HoverProvider, Inlay, InlayHintProvider, InlayStyle, InputEvent, Position, Rope, RopeExt as _},
    resizable::{h_resizable, resizable_panel},
    tab::{Tab, TabBar},
    list::ListItem,
    tree::{TreeEvent, TreeItem, TreeState, tree},
    Disableable as _, IconName, Selectable as _, WindowExt as _,
    menu::{ContextMenuExt as _, DropdownMenu as _},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};


use crate::{git, history::HistoryView, lsp};
use gpui_kit::component::notification::Notification;

mod activity;
mod agent_tab;
mod lookups;
mod branches;
mod refresh;
mod nav;
mod branch_bar;
mod open;
mod panels;
mod panes;
use panes::Pane;
mod git_ui;
mod helpers;
mod diff_list;
mod editing;
mod places;
mod tabs;
mod structure;
use structure::*;
use tabs::*;
pub(crate) use tabs::{FrontTab, TabsState};
mod hierarchy;
/// What a test outside the task looks at and does.
#[cfg(all(test, unix))]
impl TaskView {
    /// A remote project's main thread has seen its team's file there.
    pub(crate) fn team_file_seen(&self) -> bool {
        self.team_stamp.is_some()
    }

    /// The titles of its tabs.
    pub(crate) fn tab_titles(&self) -> Vec<String> {
        self.tabs.iter().map(|t| t.title.to_string()).collect()
    }

    /// The changed files shown, by name.
    pub(crate) fn changed_names(&self) -> Vec<String> {
        self.diffs.files.iter().map(|f| f.path.to_string()).collect()
    }

    /// A refresh has read its files: what it watches is known.
    pub(crate) fn refreshed_once(&self) -> bool {
        !self.files_tree.tree_files.is_empty()
    }

    /// The text of the open file at `path`.
    pub(crate) fn open_text(&self, path: &std::path::Path, cx: &App) -> Option<String> {
        self.file_view(path, cx).map(|f| f.read(cx).editor.read(cx).value().to_string())
    }

    /// Commits what changed with `message`, as the commit box does.
    pub(crate) fn commit_for_test(&mut self, message: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_input.update(cx, |input, cx| input.set_value(message.to_string(), window, cx));
        self.commit(window, cx);
    }

    /// Types `text` at the cursor of the open file at `path`, and saves it.
    pub(crate) fn type_and_save(&self, path: &std::path::Path, text: &str, window: &mut Window, cx: &mut App) {
        let Some(file) = self.file_view(path, cx) else { return };
        file.update(cx, |f, cx| {
            f.editor.update(cx, |e, cx| e.insert(text, window, cx));
            f.save(cx);
        });
    }
}

#[cfg(test)]
mod unicode_tests;
mod outline;
mod term;
mod chat;
pub mod child;
mod file;
mod minimap;
mod preview;
mod http;
mod sql;
mod key_tab;
mod sql_dialog;
mod sql_guard;
mod sql_grid;
mod sql_schema;
pub(crate) use preview::{ink, rasterize as rasterize_svg};
mod changes;
mod by_commit;
mod versions;
mod session;
mod change_tree;
mod services;
mod db_panel;
mod db_ask;
mod over_tab;
mod auto;
mod pr;
mod replace;
mod annotate;
mod bookmarks;
mod kept;
mod link_menu;
mod repeats;
mod insights;
pub use insights::InsightsView;
pub mod steps;
pub mod reviewer;
mod chat_bar;
pub use repeats::{MINE_SAID, Offer, RuleOf, RuleTarget, SKILL_BYTES, SKILLS_READ, read_skills, reads_claude_files, rule_dialog, rule_file, write_rule_file};
pub use kept::{FrontRow, KeptState, child_key};
mod change_popup;
mod file_tree;
pub(crate) use file_tree::system_items;
mod strip;
mod side_tabs;
mod tell;
mod server_log;
mod resources;
use file_tree::*;
use git_ui::*;
pub use helpers::*;
pub use diff_list::*;
use editing::*;
pub use places::*;
// Named, to come before the one of the same name in gpui's own glob.
use outline::outline;
pub use term::*;
pub use chat::{ChatEvent, ChatView, allow::ChatRules};
pub use file::*;
pub use nav::back_is_done_when_pressed;
pub use changes::*;
pub use session::*;
pub use annotate::ToggleBlame;
pub use preview::{CycleLook, PREVIEW_CONTEXT};
pub use http::{HTTP_INPUT_CONTEXT, RunAllRequests, RunRequest};
pub use sql::{RunFile, RunStatement, SQL_INPUT_CONTEXT, SqlDefinition, StopStatement};
pub use sql_dialog::{ask_master_password, bastion_dialog, connection_dialog, duplicate_dialog, import_dialog, remove_connection};
pub use sql_guard::{lock_now, unlocked_button};
pub use db_panel::{forget_in_panel, keys_read, schemas_read};
pub use db_ask::DbAsk;
pub use over_tab::TabAsk;
pub use git_ui::GitCommand;
pub use bookmarks::{NextBookmark, PrevBookmark, ShowBookmarks, ToggleBookmark};
use change_tree::*;
use pr::*;
pub use auto::AutoAsk;
pub use agent_tab::{AgentState, Asked, Question, UsualAgents, Who};

// ---------------------------------------------------------------- task

/// The window's engine of every terminal of a task, the agents' first of
/// all. Ghostty's 10 MB of scrollback and 10 MB of pictures are kept for
/// each, and an agent at work never parks its terminal to let go of them:
/// a few dozen of them held hundreds of MB. 4 MB is still thousands of
/// lines of a wide terminal; a program that wants more has a pager.
pub(crate) fn terminal_engine() -> EngineOptions {
    EngineOptions::default().with_scrollback_bytes(4 << 20).with_image_storage_bytes(2 << 20)
}

pub struct BinaryView {
    path: PathBuf,
    reason: String,
    /// An image: shown as a picture, with what it is below.
    picture: Option<Entity<crate::picture::PictureView>>,
}

impl BinaryView {
    /// An image file, shown when its size is read off this thread.
    fn image(path: PathBuf, kind: &'static str, cx: &mut Context<Self>) -> Self {
        let picture = cx.new(crate::picture::PictureView::new);
        let read = path.clone();
        let image = ImageSource::from(path.clone());
        let caption = move |dims: Option<(u32, u32)>, bytes: Option<u64>| {
            let dims = dims.map(|(w, h)| format!(" · {w} × {h}")).unwrap_or_default();
            SharedString::from(format!("{kind}{dims}{}", bytes.map(|b| format!(" · {}", helpers::human_size(b))).unwrap_or_default()))
        };
        picture.update(cx, |v, cx| v.show(0, image.clone(), None, None, caption(None, None), cx));
        let shown = picture.downgrade();
        cx.spawn(async move |_, cx| {
            let (dims, bytes) = cx
                .background_spawn(async move {
                    let dims = image::ImageReader::open(&read).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_dimensions().ok());
                    (dims, std::fs::metadata(&read).ok().map(|m| m.len()))
                })
                .await;
            let own = dims.map(|(w, h)| size(px(w as f32), px(h as f32)));
            // Fit, a picture grows no larger than its own size.
            let _ = shown.update(cx, |v, cx| v.show(0, image, own, own, caption(dims, bytes), cx));
        })
        .detach();
        BinaryView { path, reason: String::new(), picture: Some(picture) }
    }
}

impl Render for BinaryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (path, reveal) = (self.path.clone(), self.path.clone());
        if let Some(picture) = &self.picture {
            // Its buttons are in its tab's head (`TaskView::head_of`).
            return v_flex().size_full().child(div().flex_1().min_h_0().child(picture.clone()));
        }
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .child(div().text_lg().child(
                self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            ))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(self.reason.clone()))
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("open-system").small().outline().label("Open in the system app").on_click(move |_, _, cx| cx.open_with_system(&path)))
                    .child(Button::new("reveal").small().outline().label("Reveal in file manager").on_click(move |_, _, cx| file_tree::reveal(reveal.clone(), false, cx))),
            )
    }
}

/// `path[:line]` as printed: the path, and its line, 1 where none is told.
fn split_line(target: &str) -> (&str, u32) {
    match target.rsplit_once(':') {
        Some((path, line)) if line.parse::<u32>().is_ok() => (path, line.parse::<u32>().unwrap_or(1)),
        _ => (target, 1),
    }
}

fn needle_of(path: &str) -> String {
    path.trim_start_matches("./").trim_end_matches('/').to_string()
}

/// A path in the task as git and the saved state key it: relative to the
/// worktree, parted by `/` (Windows' `\` too; elsewhere `\` is part of a name).
pub(crate) fn slashed(rel: &std::path::Path) -> String {
    let text = rel.to_string_lossy();
    if cfg!(windows) { text.replace('\\', "/") } else { text.into_owned() }
}

/// Keys saved by a build that kept Windows' `\` in them, as they are now.
pub(crate) fn slashed_keys<V>(map: BTreeMap<String, V>) -> BTreeMap<String, V> {
    if !cfg!(windows) {
        return map;
    }
    map.into_iter().map(|(k, v)| (k.replace('\\', "/"), v)).collect()
}

impl TaskView {
    /// `path` in the worktree, as git and the saved state key it; none
    /// outside it.
    pub(super) fn rel(&self, path: &std::path::Path) -> Option<String> {
        path.strip_prefix(&self.root).ok().map(slashed)
    }

    /// The same, or `path` whole when it is outside the worktree.
    pub(super) fn rel_path(&self, path: &std::path::Path) -> String {
        slashed(path.strip_prefix(&self.root).unwrap_or(path))
    }
}

/// Files dragged from the Files or the Changes panel: to a terminal, which
/// types their paths, or to a pane, which opens them.
#[derive(Clone)]
pub(crate) struct DraggedFiles {
    /// Absolute.
    pub paths: Vec<PathBuf>,
    /// Files on the disk; not a folder, nor a deletion in Changes, which
    /// have a path to type and nothing to open.
    pub opens: bool,
    /// The task's worktree: in its terminals the paths are typed from there.
    pub root: PathBuf,
}

impl DraggedFiles {
    fn new(paths: Vec<PathBuf>, opens: bool, root: PathBuf) -> Self {
        Self { paths, opens, root }
    }

    /// As typed in a shell or to an agent: relative to the worktree when in it.
    pub fn text(&self) -> String {
        self.paths
            .iter()
            .map(|p| term::shell_quote(&p.strip_prefix(&self.root).unwrap_or(p).display().to_string()))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl Render for DraggedFiles {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = |p: &PathBuf| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
        let title = match self.paths.as_slice() {
            [one] => name(one),
            many => format!("{} files", many.len()),
        };
        drag_preview(title.into(), cx)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum RightPane {
    Changes,
    Files,
    /// The declarations of the file last in view.
    Structure,
    /// The task's services (`.ideae.toml`): start, stop, open.
    Run,
    /// The connections, their databases and tables.
    Database,
    /// The project's `.http` files and the requests this task sent.
    Http,
    /// The task's tabs, one under another (Settings: Tabs in the side).
    Tabs,
    /// Its agent's plan, its steps done and what its reviewer said.
    Plan,
}

const NAV_LIMIT: usize = 100;
const EDITS_KEPT: usize = 50;
/// How far down the viewport a jump puts its line, unless already in view.
const JUMP_AT: f32 = 1. / 3.;

/// A place in the navigation history. Files go by path, so a closed one
/// opens again; other tabs by id, and are skipped once closed.
#[derive(Clone, Debug)]
enum NavPoint {
    File { path: PathBuf, line: u32, col: u32 },
    Tab(usize),
}

impl NavPoint {
    /// The same line counts as the same place: a step back should go somewhere.
    fn same_place(&self, other: &NavPoint) -> bool {
        match (self, other) {
            (NavPoint::File { path: a, line: la, .. }, NavPoint::File { path: b, line: lb, .. }) => a == b && la == lb,
            (NavPoint::Tab(a), NavPoint::Tab(b)) => a == b,
            _ => false,
        }
    }
}

/// What a terminal is there for: its role, its session in the daemon, its title.
pub(super) enum Term {
    Agent(Who),
    Shell { title: String, seq: usize },
    Service { title: String, seq: usize, name: String, cwd: PathBuf },
}

/// A window narrower than this has the side panel over the task, on asking.
const NARROW_WINDOW: Pixels = px(1100.);

/// How a file is opened: to look at (a jump, a search result, a click in
/// the tree), to keep, or back from the last run, when its tabs are not to
/// be closed for the limit while they are coming back.
#[derive(Clone, Copy, PartialEq)]
pub enum OpenAs {
    Preview,
    Kept,
    Restored,
}

struct ChangedFile {
    path: SharedString,
    /// Of its part of the diff, to tell whether it changed since viewed.
    hash: u64,
    first_line: u32,
    status: DiffFileStatus,
    additions: usize,
    deletions: usize,
    /// A test's or a translation's, by the project's rules: marked in the list, apart when that kind is put apart.
    kind: crate::file_kinds::Kind,
}

pub enum TaskEvent {
    Changed,
    /// The task's agent's tab came to the front while what it did was not looked at.
    AgentInSight,
    /// Something only the workspace does: the project's settings, or a
    /// setup or a check, which run as the project's trust allows.
    Auto(AutoAsk),
    /// What the agent does, as guessed from its terminal (activity.rs).
    Heard(crate::agent::HookEvent),
    /// The main thread stays on this branch: not to be told again.
    KeepBranch(String),
    /// A task's worktree is on another branch, which becomes the task's.
    OwnBranch(String),
    /// A worktree was added, or this one put on another branch.
    Worktrees,
    /// A remote project's `.ideae.toml` changed there (its main thread saw
    /// it): its team's layer is read again now, not at the next round.
    TeamFile,
    /// Of a question asked aside (agent_tab.rs).
    Asked(Asked),
    /// Rename task…, from its agent's tab.
    Rename,
    /// A language server the user restarts: every task it serves starts it again.
    RestartServer(Arc<crate::lsp::LspClient>),
    /// A tab was shown in the sidebar, or no longer: the state is saved.
    Kept,
    /// You sent an agent's chat this prompt (a terminal agent's come by
    /// its hooks).
    Typed(Who, String),
    /// What you are writing in an agent's chat, as typing paused: offered
    /// before it is sent if you wrote it in other tasks.
    Drafted(Who, String),
    /// A prompt said again, kept as a snippet in Settings, a space's or
    /// the project's own (a team's is written in the worktree here).
    KeepSnippet { layer: crate::layers::Layer, snippet: crate::layers::Snippet },
    /// A chat taken into a project (workspace/chats.rs).
    ToProject,
    /// One its agent started (workspace/crew.rs), by its id: to be shown.
    ShowStarted(u32),
    /// Push asked for a review of the branch first (reviewer.rs).
    ReviewBeforePush,
    /// A review of a step or a turn: its reviewer asked aside, `prompt` told.
    Review { prompt: String, title: String },
    /// The project's check ran after the agent's turn: for Insights.
    Checked { failed: bool, command: String, line: String },
}

impl EventEmitter<TaskEvent> for TaskView {}

/// A port of here reached from a remote task's host; let go of with the task.
#[cfg(unix)]
struct ReachedHere {
    daemon: std::sync::Arc<crate::daemon::client::Daemon>,
    port: u16,
}

#[cfg(unix)]
impl Drop for ReachedHere {
    fn drop(&mut self) {
        let (daemon, port) = (self.daemon.clone(), self.port);
        // It runs ssh: not on the thread that drops the task.
        std::thread::spawn(move || {
            daemon.release_here(port);
        });
    }
}

/// What is done with a task once something it waited for is there.
pub type Then = Box<dyn FnOnce(&mut TaskView, &mut Window, &mut Context<TaskView>)>;

pub struct TaskView {
    _whitespace: gpui_kit::Subscription,
    link_menu: Option<link_menu::LinkMenu>,
    /// What had the keyboard before a link's menu took it.
    link_menu_before: Option<FocusHandle>,
    /// The project's own checkout, not a worktree of a task.
    pub main_thread: bool,
    /// A chat, of no project (workspace/chats.rs): no git of its own to
    /// show, a way into a project instead.
    pub chat: bool,
    /// A remote task's Chrome, reached from its host while the task is open.
    #[cfg(unix)]
    _reached: Option<ReachedHere>,
    /// A remote task's Chrome was reached from its host: its terminals are told of it.
    cdp_reached: bool,
    /// When a remote project's team file there was last changed, as its main thread last saw.
    /// None: not seen yet; Some(None): there is no such file there.
    team_stamp: Option<Option<u128>>,
    /// Its agent waits for that, to be told of it: its tab says so.
    agent_waits_for_chrome: bool,
    /// The last file asked to open, while it is read: the next opens after it.
    opening: Option<async_channel::Receiver<()>>,
    /// A session to restore while its files are read: what a save keeps.
    restoring: Option<crate::state::TaskSession>,
    /// The branches the main thread was asked to stay on, not the default.
    pub kept_branches: Vec<String>,
    pub root: PathBuf,
    pub branch: SharedString,
    /// The branch the task owns, and where its worktree is when not on it, in words.
    own_branch: String,
    off_own: Option<String>,
    /// The task's own agent.
    pub agent: AgentState,
    /// Agents asked a question aside, in the order they were.
    pub questions: Vec<Question>,
    /// It was ever asked one: its folder holds sessions other than its agent's.
    pub asked: bool,
    /// The file the agent is writing to now, and those it wrote to since
    /// the last prompt: marked in the Changes and Files panels.
    agent_editing: Option<SharedString>,
    agent_touched: Rc<HashSet<SharedString>>,
    /// What questions' agents wrote, by the question.
    question_touched: Rc<HashMap<SharedString, u32>>,
    /// The paths of `files`, for the tree's marks.
    changed_paths: Rc<HashSet<SharedString>>,
    seen: changes::Viewed,
    /// The bookmarks of files not open, by their path in the worktree.
    bookmarks: BTreeMap<String, Vec<u32>>,
    /// Tabs shown in the sidebar under the task (kept.rs), which of their files are gone, and one to show once the tabs of before are open.
    kept: Vec<crate::state::Kept>,
    /// Texts ideae put in the agent's input itself, the last few
    /// (repeats.rs): what of a prompt sent is not yours.
    put: std::collections::VecDeque<String>,
    /// A prompt you wrote in other tasks before, offered to keep as a rule.
    repeat: Option<repeats::Offer>,
    /// Its agent's plan and the worktree at each step done (steps.rs).
    pub steps: crate::state::Steps,
    /// When its reviewer reads its work, and what goes on of it (reviewer.rs).
    pub reviewer: reviewer::Reviewer,
    /// What its reviews said and cost, kept with its session.
    pub reviews: crate::state::Reviews,
    pub(crate) steps_view: steps::StepsView,
    /// Since when `.ideae/out/` was last looked at for what the agent made
    /// (seconds since the epoch): files newer than this are its results.
    results_since: u64,
    kept_gone: HashSet<String>,
    kept_wanted: Option<crate::state::Kept>,
    _kept_check: Task<()>,
    /// Files you were in, the latest first, with where the cursor was.
    recent: Vec<(PathBuf, u32, u32)>,
    /// Ctrl+Tab while Ctrl is held: the tabs as they were last in front, and how far back it has gone.
    switch: Option<nav::Switch>,
    /// Its pull request, as last seen on GitHub.
    pub pr: Option<crate::pr::Pr>,
    /// The request's open review threads, on their lines.
    pr_threads: pr::PrThreads,
    /// Counts the uncommitted patches read: what the threads were placed by.
    patch_gen: u64,
    /// Its tickets, request and addresses: told to what runs in it.
    pub links: Vec<crate::state::TaskLink>,
    /// A review of a colleague's request or branch: Push asks first, and
    /// what origin brings is offered as a review again.
    pub review: bool,
    /// The key its commit box starts with: its ticket's, where the
    /// project's commits carry keys.
    pub commit_key: Option<String>,
    /// Its share of the ports of `.ideae.toml`'s services, and those services.
    pub port_slot: u32,
    run_panel: services::RunPanel,
    /// The project's setup and check, as they went in this task.
    auto: auto::Auto,
    hook_socket: Option<String>,
    /// Numbers terminals so each has a unique element id and default title.
    terminal_seq: usize,
    /// Status changed to one that wants attention while the task was not in view.
    pub unseen: bool,
    tabs: Vec<TabItem>,
    /// The tab shown in each pane, by id, by [`Pane::ix`].
    active: [Option<usize>; 4],
    /// The pane you work in: new tabs open there.
    current: Pane,
    /// Focus mode: this pane fills the window alone.
    zoomed: Option<Pane>,
    last_tab_click: Option<(usize, std::time::Instant)>,
    /// The tab a right click opened the menu of; none for the bar around them.
    menu_tab: Rc<std::cell::Cell<Option<usize>>>,
    /// Files whose tabs were closed, latest last, for Reopen closed tab.
    closed: Vec<ClosedTab>,
    /// Held when the tab in view takes no focus of its own (Changes, History,
    /// a placeholder), so keys such as Shift+Esc still reach the task.
    focus: FocusHandle,
    changes: Entity<ChangesView>,
    history: Entity<HistoryView>,
    diffs: refresh::Diffs,
    job: git_ui::Job,
    /// Out of view, changed since its patches were made: the changes counted,
    /// in place of the patches, until it is in view again.
    light: Option<git::Light>,
    /// What its worktree was when last read: another value, another worktree.
    worktree_mark: u64,
    branch_info: git::BranchInfo,
    /// The side: a panel in its upper half and one in its lower, either or
    /// neither; the one the arrows go to; and one come over the task from
    /// its mark in the strip, with what waits to bring or take it.
    side: [Option<RightPane>; 2],
    keyed: RightPane,
    side_peek: Option<RightPane>,
    side_peek_wait: Task<()>,
    peek_focus: FocusHandle,
    structure_panel: structure::Panel,
    /// Keyboard focus of the side panel (Alt+1/3), and the row the arrows are on.
    side_focus: FocusHandle,
    side_selected: usize,
    /// Where the Changes and Structure panels are scrolled to.
    changes_scroll: UniformListScrollHandle,
    run_scroll: ScrollHandle,
    tabs_scroll: ScrollHandle,
    plan_scroll: ScrollHandle,
    http_scroll: ScrollHandle,
    db_scroll: UniformListScrollHandle,
    db: db_panel::DbView,
    /// Whether the side panel holds the keyboard, set each render.
    side_has_focus: std::cell::Cell<bool>,
    files_tree: file_tree::Tree,
    tree: Entity<TreeState>,
    /// The project's `.http` files, for the HTTP panel.
    http_files: Rc<Vec<SharedString>>,
    /// The requests this task sent, the last first.
    http_sent: Rc<Vec<http::SentLine>>,
    /// Out of view long enough (or never shown): no language servers run;
    /// they start when the task comes into view.
    pub lsp_asleep: bool,
    /// Its agent in a terminal was stopped for having nothing to do: it
    /// resumes when the task comes into view.
    agent_slept: bool,
    /// When its agent's processes were last looked at, before it is
    /// stopped: once a minute at most, for one that keeps a command running.
    agent_sleep_probe: Option<std::time::Instant>,
    /// Its project said no language servers.
    pub lsp_off: bool,
    /// When its agent last asked a language server through ideae's MCP
    /// server: that is use, as a file open is.
    lsp_asked: Option<std::time::Instant>,
    /// Its servers were asked to start before a file is opened while git had not been read in full: they start
    /// once it has.
    lsp_warm_pending: bool,
    file_states: HashMap<String, git::FileState>,
    commit_input: Entity<gpui_kit::component::input::TextareaState>,
    /// In a narrow window the side panel is over the task, shown on asking.
    narrow: bool,
    side_over: bool,
    /// The Tabs panel was put in its half once, at the first frame.
    tabs_placed: bool,
    /// How full the agent's context is, from 0 to 1, as the workspace last read it.
    pub context_fill: f32,
    /// What the task is called in the list, told by the workspace as it draws the task: the agent's head says
    /// that, not what the agent's terminal calls itself.
    pub list_title: std::cell::RefCell<SharedString>,
    /// The profiles its agents' heads are told against, told with `list_title`: the project's usual one and the
    /// task's own (which may not run while a question does). Another one is named in the head.
    pub usual_agents: std::cell::RefCell<UsualAgents>,
    /// A query its agent asks to have run, waiting for the user (`db_ask.rs`).
    db_ask: Option<DbAsk>,
    /// The queries it runs for its agents, each stopped where it is by its flag (the task ends), and whether it is
    /// on production (stopped too when production is locked for it again) (`db_ask.rs`).
    db_stops: Vec<(std::sync::Arc<std::sync::atomic::AtomicBool>, bool)>,
    /// Production unlocked for its agent queries alone, when the user said Run on it (`db_ask.rs`).
    db_unlock: Option<crate::db::guard::Unlock>,
    /// Questions over its agents' tabs, each holding its tab alone (`over_tab.rs`).
    tab_asks: Vec<TabAsk>,
    /// Each tab's bars by kind, and when each came (`over_tab.rs`).
    bars: std::cell::RefCell<HashMap<usize, HashMap<&'static str, u64>>>,
    /// By pane: its content, the keys in it found; the question over it, the keys given.
    cover_focus: [FocusHandle; 4],
    ask_focus: [FocusHandle; 4],
    /// Wakes the refresh loop: file events, actions, the fallback tick.
    refresh_tx: async_channel::Sender<()>,
    /// The branch "Branch vs …" compares with, when picked by hand; shared
    /// with the refresh loop.
    base_override: Arc<std::sync::Mutex<Option<String>>>,
    /// The branch its request goes into, or its project's new tasks start from: its base, shared with the refresh
    /// loop (`git::Known::base_hint`).
    base_hint: Arc<std::sync::Mutex<Option<String>>>,
    /// Kept for as long as the task: the refresh, off the UI thread, tells
    /// it what to watch.
    _watching: Arc<std::sync::Mutex<Watching>>,
    /// One server per (program, project root): its own, or its folder in
    /// the one the project's tasks share.
    lsp: Arc<crate::lsp_share::TaskServers>,
    /// Since when no open file uses a server.
    lsp_unused: HashMap<(&'static str, PathBuf), std::time::Instant>,
    nav: nav::Nav,
    visible: bool,
    /// Pages of the task's Chrome no tab opened, to show as tabs.
    _new_pages: Option<Task<()>>,
    /// The same of each user's browser it has tabs of.
    _user_pages: HashMap<crate::browser::UserBrowser, Task<()>>,
    _poll: Task<()>,
}

impl TaskView {
    pub fn new(
        root: PathBuf,
        branch: String,
        launch: Option<crate::agents::Launch>,
        start_agent: bool,
        hook_socket: Option<String>,
        port_slot: u32,
        links: Vec<crate::state::TaskLink>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // On another machine: its agent and terminals run there; what reads
        // its files here (the watcher, the refresh, .ideae.toml) is off.
        let remote = crate::hosts::is_remote(&root);
        let services = if remote { Default::default() } else { crate::services::load(&root).unwrap_or_default() };
        let mut task_env = crate::services::task_env(&services, port_slot);
        // A remote task's agent reaches its Chrome here at the same port there, when you
        // allow it, and is told of it only once it is reached: that port there may be
        // another's. Its agent waits for that (its tab holds its place); on its own it starts.
        #[cfg(unix)]
        let reached = crate::daemon::client::for_path(&root).filter(|_| remote && crate::layers::of_root(&root).values.remote_browser).map(|daemon| {
            let port = crate::browser::cdp_port(&root);
            let asked = daemon.clone();
            cx.spawn_in(window, async move |this, cx| {
                let ok = cx
                    .background_spawn(async move {
                        let reached = asked.reach_here(port);
                        if let Err(e) = &reached {
                            eprintln!("the task's Chrome not reached from its host: {e}");
                        }
                        reached.is_ok()
                    })
                    .await;
                let _ = this.update_in(cx, |t, window, cx| {
                    t.cdp_reached = ok;
                    if t.agent_waits_for_chrome {
                        t.agent_waits_for_chrome = false;
                        t.start_main_agent(window, cx);
                        // A prompt given while it waited (a new task's): its delivery found no agent then.
                        if let Some((text, send)) = t.agent.pending_prompt.take() {
                            t.queue_prompt_to(Who::Main, text, send, window, cx);
                        }
                    }
                });
            })
            .detach();
            ReachedHere { daemon, port }
        });
        #[cfg(unix)]
        let deferred = reached.is_some() && start_agent && launch.is_some();
        #[cfg(not(unix))]
        let deferred = false;
        if !remote {
            task_env.extend(crate::browser::task_env(&root));
            crate::browser::answer_calls(&root);
        }
        // Its tickets, for the first agent and shell as for those started later (terminal_env).
        task_env.extend(ticket_env(&links));
        task_env.extend(crate::workspace::chats::ceiling_env(&root));
        let weak = cx.weak_entity();
        let changes = cx.new(|cx| ChangesView::new(root.clone(), weak.clone(), window, cx));
        let history = cx.new(|cx| HistoryView::new(root.clone(), weak, cx));
        let tree = cx.new(|cx| TreeState::new(cx));
        cx.subscribe(&tree, |this: &mut Self, _, event: &TreeEvent, cx| match event {
            TreeEvent::Expanded(id) => this.tree_expanded(id, cx),
            TreeEvent::Collapsed(id) => this.tree_collapsed(id),
        })
        .detach();

        let mut tabs = Vec::new();
        // The agent's terminal, or a shell when there is no agent; more shells
        // are a "+" away.
        // Not started (a question opened in a task not running): its tab
        // holds its place, first, until it is (`start_main_agent`).
        match &launch {
            Some(launch) if start_agent && !deferred => tabs.push(Self::make_agent_tab(&root, hook_socket.as_ref(), Who::Main, launch, task_env.clone(), window, cx)),
            Some(launch) => tabs.push(TabItem { agent: Some(Who::Main), ..TabItem::new(launch.profile.name.clone(), TabKind::Asleep) }),
            // One a window of before left running is attached to now: that costs no new shell.
            _ if !Self::shell_runs(&root) => tabs.push(TabItem::new("shell", TabKind::ShellLater)),
            _ => tabs.push(Self::make_terminal(&root, hook_socket.as_ref(), Term::Shell { title: "shell".into(), seq: 1 }, None, task_env.clone(), None, window, cx)),
        }
        // Changes and History open on demand: the Log button, a changed file,
        // Ctrl+2/3.

        let (refresh_tx, refresh_rx) = async_channel::unbounded::<()>();
        let (watching, watched_here) = Self::watch(&root, remote, refresh_tx.clone());
        let ws_tx = refresh_tx.clone();
        // Held: detached, it would keep the refresh's channel open, and the
        // loop waiting on it, after the task closed, until the setting changed.
        let whitespace = cx.observe_global::<DiffWhitespace>(move |_, _| {
            let _ = ws_tx.try_send(());
        });
        Self::refresh_now_and_then(root.clone(), watched_here, refresh_tx.clone(), cx);

        let base_override: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
        let base_hint: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
        let poll = Self::refresh_loop(root.clone(), watching.clone(), base_override.clone(), base_hint.clone(), refresh_rx, window, cx);

        // Grows with the message, up to eight lines.
        let commit_input = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx).auto_grow(1, 8).placeholder("Commit message")
        });

        let mut this = Self {
            _whitespace: whitespace,
            link_menu: None,
            link_menu_before: None,
            #[cfg(unix)]
            _reached: reached,
            cdp_reached: false,
            team_stamp: None,
            agent_waits_for_chrome: deferred,
            opening: None,
            restoring: None,
            main_thread: false,
            chat: false,
            kept_branches: Vec::new(),
            root,
            own_branch: branch.clone(),
            off_own: None,
            branch: branch.into(),
            agent: AgentState::new(launch),
            questions: Vec::new(),
            asked: false,
            agent_editing: None,
            agent_touched: Rc::default(),
            question_touched: Rc::default(),
            changed_paths: Rc::default(),
            recent: Vec::new(),
            switch: None,
            pr: None,
            pr_threads: Default::default(),
            patch_gen: 0,
            links,
            review: false,
            commit_key: None,
            seen: Default::default(),
            bookmarks: BTreeMap::new(),
            kept: Vec::new(),
            results_since: ideae_core::cut::now(),
            put: Default::default(),
            repeat: None,
            steps: Default::default(),
            reviewer: Default::default(),
            reviews: Default::default(),
            steps_view: Default::default(),
            kept_gone: HashSet::new(),
            kept_wanted: None,
            _kept_check: Task::ready(()),
            port_slot,
            run_panel: services::RunPanel {
                services,
                ..Default::default()
            },
            auto: Default::default(),
            hook_socket,
            terminal_seq: 1,
            unseen: false,
            tabs,
            active: [None; 4],
            current: Pane::MAIN,
            zoomed: None,
            last_tab_click: None,
            menu_tab: Rc::default(),
            closed: Vec::new(),
            focus: cx.focus_handle(),
            changes,
            history,
            diffs: refresh::Diffs {
                since_asked: true,
                ..Default::default()
            },
            job: Default::default(),
            light: None,
            worktree_mark: 0,
            branch_info: git::BranchInfo::default(),
            side: [Some(RightPane::Changes), None],
            keyed: RightPane::Changes,
            side_peek: None,
            side_peek_wait: Task::ready(()),
            peek_focus: cx.focus_handle(),
            structure_panel: Default::default(),
            side_focus: cx.focus_handle(),
            side_selected: 0,
            changes_scroll: UniformListScrollHandle::new(),
            run_scroll: ScrollHandle::new(),
            tabs_scroll: ScrollHandle::new(),
            plan_scroll: ScrollHandle::new(),
            http_scroll: ScrollHandle::new(),
            db_scroll: UniformListScrollHandle::new(),
            db: Default::default(),
            side_has_focus: Default::default(),
            files_tree: Default::default(),
            tree,
            http_files: Rc::default(),
            http_sent: Rc::default(),
            lsp_asleep: false,
            agent_slept: false,
            agent_sleep_probe: None,
            lsp_off: false,
            file_states: HashMap::new(),
            commit_input,
            context_fill: 0.,
            list_title: Default::default(),
            usual_agents: Default::default(),
            db_ask: None,
            db_stops: Vec::new(),
            db_unlock: None,
            tab_asks: Vec::new(),
            bars: Default::default(),
            cover_focus: std::array::from_fn(|_| cx.focus_handle()),
            ask_focus: std::array::from_fn(|_| cx.focus_handle()),
            narrow: false,
            side_over: false,
            tabs_placed: false,
            refresh_tx,
            base_override,
            base_hint,
            _watching: watching,
            lsp: Arc::default(),
            lsp_unused: HashMap::new(),
            lsp_asked: None,
            lsp_warm_pending: false,
            nav: Default::default(),
            visible: false,
            _new_pages: None,
            _user_pages: HashMap::new(),
            _poll: poll,
        };
        // Debug aid for headless screenshots: start on a given tab.
        let first = std::env::var("IDEAE_TAB").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        this.active[0] = this.tabs.get(first).or(this.tabs.first()).map(|t| t.id);
        this.sync_visibility(cx);
        if start_agent && !deferred {
            this.watch_activity(Who::Main, cx);
        }
        if remote {
            this.load_services_there(cx);
        }
        this
    }

    /// What Restart Agent asks: its program is not running in its tab.
    pub fn agent_restartable(&self, cx: &App) -> bool {
        self.has_agent() && (self.agent_ix(Who::Main).is_none() || self.agent_stopped(Who::Main, cx))
    }

    /// The agent's program is not running in its tab.
    pub fn agent_stopped(&self, who: Who, cx: &App) -> bool {
        self.agent_ix(who).is_some_and(|ix| match &self.tabs[ix].kind {
            TabKind::Terminal(v) => v.read(cx).agent_at_prompt(cx),
            TabKind::Chat(chat) => !chat.read(cx).thread.status.live(),
            _ => false,
        })
    }

    pub fn focus_mode(&self) -> bool {
        self.zoomed.is_some()
    }

    /// Out of focus mode, for what comes up in the task's own layout.
    pub fn leave_focus_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.zoomed.is_some() {
            self.toggle_zoom_focused(window, cx);
        }
    }

    pub fn show_commit(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tab(|k| matches!(k, TabKind::History), window, cx);
        self.history.update(cx, |h, cx| h.select_hash(hash, cx));
    }

    /// Files dropped on the window from a file manager open as tabs.
    pub fn open_dropped(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let paths = paths.to_vec();
        let files = cx.background_spawn(async move { paths.into_iter().filter(|p| p.is_file()).collect::<Vec<_>>() });
        cx.spawn_in(window, async move |this, cx| {
            let files = files.await;
            let _ = this.update_in(cx, |this, window, cx| {
                for path in files {
                    this.open_file_as(path, 0, 0, OpenAs::Kept, window, cx);
                }
            });
        })
        .detach();
    }

    /// What Search everywhere looks through: the worktree, its files, what
    /// its language servers (or, where they find none, its files) declare;
    /// none of that for a task on another machine, where they are not read.
    pub(crate) fn search_sources(&self) -> (PathBuf, Arc<Vec<String>>, Option<crate::finder::SymbolSource>) {
        let files = self.files_tree.tree_files.clone();
        let symbols = (!crate::hosts::is_remote(&self.root)).then(|| symbol_source(self.root.clone(), self.lsp.clients(), files.clone()));
        (self.root.clone(), files, symbols)
    }

    pub fn open_finder(&mut self, kind: crate::finder::FinderKind, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.files_tree.tree_files.clone();
        if kind == crate::finder::FinderKind::Symbols {
            let symbols = symbol_source(self.root.clone(), self.lsp.clients(), files);
            return crate::finder::Finder::open_symbols(self.root.clone(), symbols, cx.weak_entity(), window, cx);
        }
        if kind == crate::finder::FinderKind::Grep {
            let query = self.selected_words(cx);
            return crate::finder::Finder::open_grep(self.root.clone(), files, query, cx.weak_entity(), window, cx);
        }
        crate::finder::Finder::open(kind, self.root.clone(), files, cx.weak_entity(), window, cx);
    }

    /// A browser tab in the pane you are in. Playwright MCP can drive the
    /// same page through the endpoint shown in its toolbar.
    pub fn new_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_browser("about:blank", window, cx);
    }

    pub fn open_browser(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        // A remote task's own address: once its port is forwarded here.
        if let Some(url) = self.reached(url, window, cx, |t, url, window, cx| t.add_browser(crate::browser::Source::Url(url), true, window, cx)) {
            self.add_browser(crate::browser::Source::Url(url), true, window, cx);
        }
    }

    /// The pages of a task long out of view close, their addresses kept:
    /// its Chrome ends a minute after, and a tab opens its page again when shown.
    pub fn put_pages_to_sleep(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let TabKind::Browser(view) = &tab.kind {
                view.update(cx, |v, cx| v.sleep(cx));
            }
        }
    }

    /// A tab of the user's own browser, its project's space's: for the
    /// sites they sign in to, which no agent reaches.
    pub fn new_user_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_user_browser("about:blank", window, cx);
    }

    pub fn open_user_browser(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mark = crate::browser::user_mark(&self.root);
        self.add_page(crate::browser::Source::Url(url.to_string()), true, Some(mark), window, cx);
    }

    /// Asks, then forgets the logins of the user's browser of this task's
    /// project: its tabs here close, its Chrome ends, its profile goes.
    pub fn forget_user_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mark = crate::browser::user_mark(&self.root);
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (this, mark) = (this.clone(), mark.clone());
            dialog
                .title(format!("Forget the logins of {}'s browser?", mark.name))
                .w(px(440.))
                .child(div().text_sm().child("Every site signed in to in it signs you out; its tabs close, in every task of its projects. Other spaces' browsers and the tasks' own keep theirs."))
                .footer(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(div().flex_1())
                        .child(Button::new("forget-keep").ghost().label("Keep them").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("forget-logins").primary().label("Forget them").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let browser = mark.browser.clone();
                            let _ = this.update(cx, |t, cx| {
                                let mine: Vec<usize> = t.tabs.iter().enumerate().filter(|(_, tab)| matches!(&tab.kind, TabKind::Browser(v) if v.read(cx).is_user())).map(|(i, _)| i).collect();
                                for ix in mine.into_iter().rev() {
                                    t.remove_tab(ix, window, cx);
                                }
                                t._user_pages.remove(&browser);
                                cx.background_spawn(async move { crate::browser::forget_user(&browser) }).detach();
                                cx.notify();
                            });
                        })),
                )
        });
    }

    /// A `file://` link of a terminal: a file of this machine opens in the
    /// editor, at its line if the link has one; a folder, a file not there,
    /// another machine's or a remote task's goes to the system, as before.
    pub(crate) fn open_file_url(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = crate::deep_link::file_url_target(url).filter(|_| !crate::hosts::is_remote(&self.root));
        let Some((path, line)) = target else {
            return self.open_link(url, window, cx);
        };
        let url = url.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let probe = path.clone();
            let is_file = cx.background_spawn(async move { probe.is_file() }).await;
            let _ = this.update_in(cx, |t, window, cx| match is_file {
                true => t.open_file(path, line.unwrap_or(1).saturating_sub(1), window, cx),
                false => t.open_link(&url, window, cx),
            });
        })
        .detach();
    }

    /// `url` in the tab of the user's browser (`user`) or the task's that
    /// has it already, one gone further in too (a request's Files); else a new tab.
    pub fn show_page(&mut self, url: &str, user: bool, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.tabs.iter().position(|tab| matches!(&tab.kind, TabKind::Browser(v) if v.read(cx).is_user() == user && crate::browser::same_page(&v.read(cx).url(), url)));
        match open {
            Some(ix) => {
                // A file shown as saved now; a place in the page (a comment's anchor) gone to.
                if let (TabKind::Browser(view), true) = (&self.tabs[ix].kind, !user || url.contains('#')) {
                    view.update(cx, |v, _| v.go(url));
                }
                self.activate(ix, window, cx)
            }
            None if user => self.open_user_browser(url, window, cx),
            None => self.open_browser(url, window, cx),
        }
    }

    /// A link of the task's: in a tab of the user's own browser where its
    /// settings say so, else the system's browser.
    pub fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if crate::browser::opens_in_tab(&self.root, url) {
            self.show_page(url, true, window, cx);
        } else {
            cx.open_url(url);
        }
    }

    /// What a page tells its task beside its tab: a page it opened, a download.
    fn take_page_event(&mut self, event: crate::browser::PageEvent, user: Option<&crate::browser::UserMark>, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            crate::browser::PageEvent::Opened { target, by_page } => self.add_page(crate::browser::Source::Target(target), by_page, user.cloned(), window, cx),
            crate::browser::PageEvent::Downloaded(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let told = format!("{name} is in {}", path.parent().map(|p| p.display().to_string()).unwrap_or_default());
                window.push_notification(gpui_kit::component::notification::Notification::success(told).title("Downloaded"), cx);
            }
            crate::browser::PageEvent::DownloadFailed(name) => {
                let told = format!("{name} did not download");
                window.push_notification(gpui_kit::component::notification::Notification::warning(told).title("Download"), cx);
            }
        }
    }

    /// A tab for a page of the task's Chrome, opened in it or not: one a
    /// page opened comes up as a tab in front, one an agent's Playwright
    /// opened as a tab behind, not to take the user's eyes from their work.
    fn add_browser(&mut self, source: crate::browser::Source, activate: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.add_page(source, activate, None, window, cx);
    }

    /// A page's tab: of the task's Chrome, or of the user's (`user`).
    fn add_page(&mut self, source: crate::browser::Source, activate: bool, user: Option<crate::browser::UserMark>, window: &mut Window, cx: &mut Context<Self>) {
        match &user {
            None if self._new_pages.is_none() => {
                let events = crate::browser::page_events(&self.root);
                self._new_pages = Some(cx.spawn_in(window, async move |this, cx| {
                    while let Ok(event) = events.recv().await {
                        if this.update_in(cx, |t, window, cx| t.take_page_event(event, None, window, cx)).is_err() {
                            break;
                        }
                    }
                }));
            }
            Some(mark) if !self._user_pages.contains_key(&mark.browser) => {
                let events = crate::browser::user_page_events(&mark.browser, &self.root);
                let mark = mark.clone();
                let listening = cx.spawn_in(window, {
                    let mark = mark.clone();
                    async move |this, cx| {
                        while let Ok(event) = events.recv().await {
                            if this.update_in(cx, |t, window, cx| t.take_page_event(event, Some(&mark), window, cx)).is_err() {
                                break;
                            }
                        }
                    }
                });
                self._user_pages.insert(mark.browser, listening);
            }
            _ => {}
        }
        let owner = match &user {
            Some(mark) => crate::browser::Owner::User(mark.browser.clone()),
            None => crate::browser::Owner::Task(self.root.clone()),
        };
        let root = self.root.clone();
        let view = cx.new(|cx| {
            let mut page = crate::browser::BrowserView::new(source, owner, window, cx);
            if let Some(mark) = user {
                page.for_user(mark, &root);
            }
            page
        });
        // The task's own addresses are offered in its own Chrome's address bar.
        if !view.read(cx).is_user() {
            view.update(cx, |page, _| page.set_places(self.own_places()));
        }
        cx.subscribe_in(&view, window, |this, view, event: &crate::browser::BrowserEvent, window, cx| match event {
            crate::browser::BrowserEvent::Navigated => {
                let title = view.read(cx).title();
                if let Some(tab) = this.tabs.iter_mut().find(|t| matches!(&t.kind, TabKind::Browser(v) if v == view)) {
                    tab.shown = title;
                }
                cx.notify()
            }
            crate::browser::BrowserEvent::ToAgent(message) => {
                if this.hand_to_agent(message.clone(), window, cx) == Told::Not {
                    window.push_notification(Notification::warning("Start the task's agent first.").title("Not sent to the agent"), cx);
                }
            }
            crate::browser::BrowserEvent::Closed => {
                if let Some(ix) = this.tabs.iter().position(|t| matches!(&t.kind, TabKind::Browser(v) if v == view)) {
                    this.remove_tab(ix, window, cx);
                    cx.emit(TaskEvent::Changed);
                }
            }
        })
        .detach();
        let shown = view.read(cx).title();
        let mut tab = TabItem { shown, ..TabItem::new("web", TabKind::Browser(view)) };
        tab.pane = self.current;
        self.tabs.push(tab);
        if activate {
            self.activate(self.tabs.len() - 1, window, cx);
        } else {
            self.sync_visibility(cx);
            cx.notify();
        }
    }

    /// A Ctrl+clicked `path[:line]` from terminal output: relative to the
    /// terminal's directory, else the worktree.
    fn open_terminal_path(&mut self, target: &str, cwd: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_path(target, cwd, false, window, cx);
    }

    /// A file an agent named, `path[:line]` as on the task's machine; said
    /// when there is none.
    pub(crate) fn open_named(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.named_target(target);
        self.open_path(&target, None, true, window, cx);
    }

    /// `target` with a whole path of the task's machine keyed as one of it.
    fn named_target(&self, target: &str) -> String {
        match target.starts_with('/') {
            true => crate::hostfs::rekey(&self.root, PathBuf::from(target)).to_string_lossy().into_owned(),
            false => target.to_string(),
        }
    }

    fn open_path(&mut self, target: &str, cwd: Option<PathBuf>, tell: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(symbol) = target.strip_prefix("symbol:") {
            return self.open_symbol(symbol, window, cx);
        }
        let (path, line) = split_line(target);
        let needle = needle_of(path);
        let found = self.find_path(target, cwd, cx);
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| match found {
                Some((folder, true)) => file_tree::reveal(folder, true, cx),
                Some((file, false)) => this.open_file(file, line.saturating_sub(1), window, cx),
                None if tell => window.push_notification(Notification::info(needle).title("No such file in this task"), cx),
                None => {}
            });
        })
        .detach();
    }

    /// Where `path[:line]`, as printed, is, and whether it is a folder: looked for off the UI thread.
    fn find_path(&self, target: &str, cwd: Option<PathBuf>, cx: &mut Context<Self>) -> Task<Option<(PathBuf, bool)>> {
        let (path, _) = split_line(target);
        let path = path.strip_prefix("~/").map_or_else(
            || PathBuf::from(path),
            |rest| std::env::home_dir().unwrap_or_default().join(rest),
        );
        let candidates = if path.is_absolute() {
            vec![path.clone()]
        } else {
            cwd.into_iter().map(|d| d.join(&path)).chain([self.root.join(&path)]).collect()
        };
        // Agents and compilers often print a bare name ("Providers.kt:554")
        // or a partial path: the end of a project file's path, if none is there.
        let needle = needle_of(&path.to_string_lossy());
        let suffix = format!("/{needle}");
        let in_tree = self.files_tree.tree_files.iter().filter(|f| **f == needle || f.ends_with(&suffix)).min_by_key(|f| f.len()).map(|f| self.root.join(f));
        // A folder opens in the system's file manager, a remote task's is not here to show.
        let local = !crate::hosts::is_remote(&self.root);
        cx.background_spawn(async move {
            let found = candidates.into_iter().find_map(|p| {
                let folder = if local {
                    let meta = std::fs::metadata(&p).ok()?;
                    (meta.is_dir() || meta.is_file()).then_some(meta.is_dir())?
                } else {
                    // A path of here in a remote task's output is not one of its files.
                    let stat = crate::hosts::is_remote(&p).then(|| crate::hostfs::stat(&p).ok()).flatten()?;
                    // A link may be to a folder: not opened as a file.
                    stat.file.then_some(false)?
                };
                Some((p, folder))
            });
            found.or(in_tree.map(|p| (p, false)))
        })
    }

    /// `Class.member` or `Class` from terminal output: a file of that name, or
    /// one named after the class (then the member by its outline), or the
    /// class's declaration found by ripgrep.
    fn open_symbol(&mut self, symbol: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (root, files, symbol) = (self.root.clone(), self.files_tree.shared_files.clone(), symbol.to_string());
        cx.spawn_in(window, async move |this, cx| {
            // It searches the project: not on the UI thread.
            let places = cx
                .background_spawn(async move {
                    let files = files.read().unwrap().clone();
                    find_symbol(&root, &files, &symbol)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match places.len() {
                0 => {}
                1 => {
                    let (path, line, _) = places.into_iter().next().unwrap();
                    this.open_file(path, line, window, cx);
                }
                _ => {
                    let hits = places
                        .into_iter()
                        .map(|(path, line, code)| {
                            let shown = path.strip_prefix(&this.root).unwrap_or(&path).display().to_string();
                            crate::finder::Hit { text: format!("{}   {shown}", code.trim()), path: shown, line: line + 1, col: 0, ranges: Vec::new() }
                        })
                        .collect();
                    crate::finder::Finder::open_hits(this.root.clone(), hits, cx.weak_entity(), window, cx)
                }
            });
        })
        .detach();
    }

    pub fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.new_terminal_tab(window, cx);
        self.tabs[at].pane = self.current;
        self.activate(at, window, cx);
    }

    /// A shell in `dir`, in a new tab shown in the pane worked in.
    pub(super) fn new_terminal_in(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_seq += 1;
        let at = self.terminal_tab_in(self.terminal_seq, Some(dir), window, cx);
        self.tabs[at].pane = self.current;
        self.activate(at, window, cx);
    }

    /// Adds a shell tab after the last terminal and returns its index.
    fn new_terminal_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        self.terminal_seq += 1;
        self.terminal_tab(self.terminal_seq, window, cx)
    }

    /// A shell tab numbered `seq`: a restored one gets its old session back.
    fn terminal_tab(&mut self, seq: usize, window: &mut Window, cx: &mut Context<Self>) -> usize {
        self.terminal_tab_in(seq, None, window, cx)
    }

    fn terminal_tab_in(&mut self, seq: usize, cwd: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> usize {
        self.terminal_seq = self.terminal_seq.max(seq);
        let env = self.terminal_env();
        let tab = Self::make_terminal(&self.root, self.hook_socket.as_ref(), Term::Shell { title: format!("shell {seq}"), seq }, None, env, cwd, window, cx);
        // After the last terminal, so terminals stay together left of the views.
        let at = self.tabs.iter().rposition(|t| matches!(t.kind, TabKind::Terminal(_))).map_or(0, |ix| ix + 1);
        self.tabs.insert(at, tab);
        at
    }

    /// The agent terminal's title, which Claude Code uses as a status line.
    pub fn agent_title(&self, _: &App) -> Option<SharedString> {
        self.tabs.iter().find_map(|tab| match &tab.kind {
            TabKind::Terminal(_) if tab.agent == Some(Who::Main) => Some(tab.shown.clone()),
            _ => None,
        })
    }

    /// You left a file (another tab, the other pane): save it, JetBrains-style.
    /// The editor sends no blur events here, so the task tracks it instead.
    fn autosave_unfocused(&mut self, cx: &mut Context<Self>) {
        let focused = self.focused_ix().map(|ix| self.tabs[ix].id);
        for tab in &self.tabs {
            if let TabKind::File(file) = &tab.kind {
                if Some(tab.id) != focused {
                    file.update(cx, |f, cx| f.autosave(cx));
                }
            }
        }
    }

    /// Files with an open transaction or cell changes not saved: what ending this task would lose.
    pub fn sql_at_risk(&self, cx: &App) -> Vec<String> {
        self.all_tabs()
            .filter_map(|tab| match &tab.kind {
                TabKind::File(file) if file.read(cx).sql_holds(cx) => Some(tab.title.to_string()),
                _ => None,
            })
            .collect()
    }

    /// The open files with edits not on disk, but for the one that asks
    /// (which is being updated, and cannot be read).
    fn unsaved_files(&self, but: EntityId, cx: &App) -> Vec<PathBuf> {
        self.tabs
            .iter()
            .filter_map(|tab| match &tab.kind {
                TabKind::File(file) if file.entity_id() != but => Some(file.read(cx)).filter(|file| file.dirty).map(|file| file.path.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn autosave_all(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let TabKind::File(file) = &tab.kind {
                file.update(cx, |f, cx| f.autosave(cx));
            }
        }
    }

    /// As `autosave_all`, and on disk when it returns: the task or the app
    /// goes next.
    pub fn save_all_now(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let TabKind::File(file) = &tab.kind {
                file.update(cx, |f, cx| f.save_now(cx));
            }
        }
    }

    /// Every terminal of the task, those of questions put away too.
    pub fn set_terminal_colors(&mut self, colors: &gpui_cn::terminal::TerminalColors, cx: &mut Context<Self>) {
        for tab in self.all_tabs() {
            if let TabKind::Terminal(view) = &tab.kind {
                let state = view.read(cx).state.clone();
                state.update(cx, |s, cx| s.set_colors(colors.clone(), cx));
            }
        }
    }

    /// The window's style changed (`Settings::style`): Changes, History and the diffs in tabs frame their files or
    /// not, as it draws them.
    pub fn style_changed(&mut self, cx: &mut Context<Self>) {
        let plates = crate::style::look().plates;
        let mut diffs = vec![self.changes.read(cx).diff.clone(), self.history.read(cx).diff.clone()];
        diffs.extend(self.tabs.iter().filter_map(|tab| match &tab.kind {
            TabKind::Diff(view) => Some(view.read(cx).diff.clone()),
            TabKind::Versions(view) => Some(view.read(cx).diff.clone()),
            _ => None,
        }));
        for diff in diffs {
            diff.update(cx, |d, cx| d.set_file_frames(plates, cx));
        }
        cx.notify();
    }

    pub fn set_terminal_appearance(&mut self, appearance: &gpui_cn::terminal::TerminalAppearance, cx: &mut Context<Self>) {
        for tab in self.all_tabs() {
            if let TabKind::Terminal(view) = &tab.kind {
                let state = view.read(cx).state.clone();
                state.update(cx, |s, cx| s.set_appearance(appearance.clone(), cx));
            }
        }
    }

    /// What of the agent's work the task and its row show, to tell a report
    /// that changes it from one that does not.
    pub fn agent_shown(&self) -> (Option<SharedString>, Option<SharedString>, usize) {
        (self.agent.doing.clone().map(SharedString::from), self.agent_editing.clone(), self.agent_touched.len())
    }

    pub fn set_agent_status(&mut self, who: Who, status: crate::agent::AgentStatus, seen: bool, cx: &mut Context<Self>) {
        let Some(agent) = self.agent_of(who) else { return };
        // An agent at work reports every tool it uses: drawn again only for
        // what shows another way than before.
        let was = agent.status.clone();
        let before = (self.unseen, agent.doing.is_some(), self.agent_editing.is_some());
        if who == Who::Main {
            // The same again (a recap, the reminder a minute later) tells nothing new:
            // a task already looked at stays out of Needs you.
            let again = status == was && !self.unseen;
            self.unseen = status.is_attention() && !seen && !again;
        }
        if status != crate::agent::AgentStatus::Working {
            self.agent_editing = None;
        }
        if let Who::Question(n) = who
            && let Some(q) = self.questions.iter_mut().find(|q| q.id == n)
        {
            let busy = matches!(status, crate::agent::AgentStatus::Working | crate::agent::AgentStatus::NeedsInput(_));
            q.quiet_since = if busy { None } else { q.quiet_since.or(Some(std::time::Instant::now())) };
            if status == crate::agent::AgentStatus::Done {
                self.question_talked(n);
            }
        }
        let Some(agent) = self.agent_of_mut(who) else { return };
        if status != crate::agent::AgentStatus::Working {
            agent.doing = None;
        }
        let doing = agent.doing.is_some();
        agent.status = status.clone();
        let changed = status != was || before != (self.unseen, doing, self.agent_editing.is_some());
        if changed {
            cx.emit(TaskEvent::Changed);
            cx.notify();
        }
    }

    /// Keeps up with what the agent writes: `file` is what a tool call is
    /// about to change. A new prompt starts the turn's list over.
    pub fn follow_agent(&mut self, event: &str, file: Option<&str>) {
        match event {
            "UserPromptSubmit" => {
                self.agent_touched = Rc::default();
                self.agent_editing = None;
            }
            "PreToolUse" => {
                self.agent_editing = file.and_then(|file| path_in(&self.root, std::path::Path::new(file))).map(SharedString::from);
                Rc::make_mut(&mut self.agent_touched).extend(self.agent_editing.clone());
            }
            _ => {}
        }
    }

    /// A file a question's agent is about to write: marked as the task's
    /// agent's are, without starting their list over.
    pub fn mark_written(&mut self, n: u32, file: &str) -> Option<String> {
        let rel = path_in(&self.root, std::path::Path::new(file))?;
        Rc::make_mut(&mut self.question_touched).insert(SharedString::from(rel.clone()), n);
        Some(rel)
    }

    /// A new prompt starts a question's list over, as the task's agent's; so does its end.
    pub fn forget_written(&mut self, n: u32) {
        if self.question_touched.values().any(|of| *of == n) {
            Rc::make_mut(&mut self.question_touched).retain(|_, of| *of != n);
        }
    }

    /// "editing" by the file the agent writes to now, a dot by those it
    /// wrote to since the last prompt.
    fn agent_mark(&self, path: &str, cx: &App) -> Option<Div> {
        let editing = self.agent_editing.as_deref() == Some(path);
        // What a question's agent wrote, told from what the task's did.
        let asked = self.question_touched.get(path).is_some_and(|n| self.questions.iter().any(|q| q.id == *n));
        (editing || self.agent_touched.contains(path) || asked)
            .then(|| div().text_xs().text_color(crate::theme::signals(cx).working).child(if editing { "editing" } else if asked { "?" } else { "●" }))
    }

    /// The open files look again at what they differ from: after the
    /// setting of what the gutter compares with changed.
    /// Hints shown or not, blame moved: each open file shows what it should.
    pub fn code_settings_changed(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let TabKind::File(file) = &tab.kind {
                file.update(cx, |f, cx| {
                    f.show_line_blame(cx);
                    f.editor.update(cx, |state, cx| state.refresh_inlay_hints(cx));
                });
            }
        }
    }

    pub fn reload_gutters(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let TabKind::File(file) = &tab.kind {
                file.update(cx, |f, cx| f.load_blame(cx));
            }
        }
    }

    /// The files this task changed since it left its base, as its refresh
    /// read them; None on the base branch itself.
    pub fn touched(&self, cx: &App) -> Option<BTreeSet<String>> {
        if let Some(touched) = self.light.as_ref().and_then(|light| light.touched.as_ref()) {
            return Some((**touched).clone());
        }
        self.changes.read(cx).base.as_ref().map(|_| (*self.diffs.branch_paths).clone())
    }

    pub fn change_count(&self) -> usize {
        self.light.as_ref().map_or(self.diffs.files.len(), |light| light.count)
    }

    /// Another value when its worktree changed since: what is read of it
    /// elsewhere is read again then.
    pub fn worktree_mark(&self) -> u64 {
        self.worktree_mark
    }

    /// The agent's turn ended: what became of the review comments it was sent.
    pub fn recheck_review(&mut self, cx: &mut Context<Self>) {
        self.changes.update(cx, |c, cx| c.recheck_review(false, cx));
    }

    /// The branch work starts from, as compared with (`origin/main`).
    pub fn base_ref(&self) -> Option<&str> {
        self.branch_info.base.as_deref()
    }

    /// The base branch, as named for short (`main`), when it changed, as
    /// last fetched, the same lines as this branch.
    pub fn base_clash(&self) -> Option<&str> {
        let base = self.branch_info.base.as_deref().filter(|_| !self.branch_info.base_conflicts.is_empty())?;
        Some(base.strip_prefix("origin/").unwrap_or(base))
    }

    /// Commits not pushed: ahead of the upstream, or the branch's own ones
    /// before it is published.
    pub fn unpushed(&self) -> u32 {
        self.branch_info.ahead
    }

    /// The commit its upstream is at, as last fetched, where this copy is behind it; empty else.
    pub fn upstream_oid(&self) -> &str {
        &self.branch_info.upstream_oid
    }

    /// Nothing here its upstream lacks: no commit not pushed, no edit not committed.
    pub fn all_pushed(&self) -> bool {
        self.branch_info.ahead == 0 && self.change_count() == 0
    }

    /// HEAD's whole hash.
    pub fn head_oid(&self) -> &str {
        &self.branch_info.oid
    }

    /// The shell that waited for the task to be seen.
    fn wake_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::ShellLater)) else { return };
        let tab = Self::make_terminal(&self.root, self.hook_socket.as_ref(), Term::Shell { title: "shell".into(), seq: 1 }, None, self.terminal_env(), None, window, cx);
        let (id, pane, pinned) = (self.tabs[ix].id, self.tabs[ix].pane, self.tabs[ix].pinned);
        self.tabs[ix] = TabItem { id, pane, pinned, ..tab };
        cx.notify();
    }

    pub fn set_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            self.wake_shell(window, cx);
        }
        for tab in &self.tabs {
            if let TabKind::File(file) = &tab.kind {
                file.update(cx, |f, cx| f.hold_blame(!visible, cx));
            }
        }
        self.fill_tree(cx);
        self.sync_visibility(cx);
        if visible {
            // How the lists are shown may have changed in another task meanwhile.
            self.reorder_diffs(cx);
            // What it skipped while out of view.
            let _ = self.refresh_tx.try_send(());
            self.show_diff_if_seen(cx);
            self.fill_tree(cx);
            self.focus_active(window, cx);
            if self.panel_shown(RightPane::Run) && self.run_panel._listening_poll.is_none() {
                self.refresh_services(cx);
                self.watch_listening(cx);
            }
        }
    }

    /// Hidden terminals keep parsing but stop producing frames.
    fn sync_visibility(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            let shown = self.is_shown(tab.id);
            let visible = self.visible && shown;
            match &tab.kind {
                TabKind::Terminal(view) => view.read(cx).state.clone().update(cx, |s, cx| s.set_visible(visible, cx)),
                TabKind::Browser(view) => view.update(cx, |b, cx| b.set_visible(visible, cx)),
                _ => {}
            }
        }
    }

    /// Whether the keyboard is with the tab in front, for tests.
    #[cfg(all(test, unix))]
    pub fn front_tab_has_focus(&self, window: &Window, cx: &App) -> bool {
        match self.focused_ix().and_then(|ix| self.tabs.get(ix)).map(|t| &t.kind) {
            Some(TabKind::Terminal(view)) => view.read(cx).state.read(cx).focus_handle().is_focused(window),
            Some(TabKind::Chat(chat)) => chat.read(cx).is_focused(window, cx),
            Some(TabKind::File(file)) => file.read(cx).editor.read(cx).focus_handle(cx).is_focused(window),
            Some(TabKind::Browser(view)) => view.focus_handle(cx).is_focused(window),
            Some(TabKind::Changes) => self.changes.read(cx).diff.read(cx).focus_handle(cx).is_focused(window),
            _ => self.focus.is_focused(window),
        }
    }

    pub(crate) fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        // A task out of view has nothing the keyboard can go to: asked for
        // there (a tab restored at the start, a prompt sent as its agent's turn
        // ends), the focus would leave the task that is typed in for nothing
        // that is drawn. It takes the focus when it comes into view.
        if !self.visible {
            return;
        }
        match self.focused_ix().and_then(|ix| self.tabs.get(ix)).map(|t| &t.kind) {
            Some(TabKind::Terminal(view)) => {
                view.read(cx).state.read(cx).focus_handle().clone().focus(window, cx)
            }
            Some(TabKind::Chat(chat)) => {
                let handle = chat.read(cx).focus_handle(cx);
                handle.focus(window, cx)
            }
            Some(TabKind::File(file)) => file.update(cx, |f, cx| f.focus(window, cx)),
            Some(TabKind::Binary(view)) => {
                if let Some(picture) = &view.read(cx).picture {
                    picture.read(cx).focus_handle().clone().focus(window, cx)
                } else {
                    self.focus.focus(window, cx)
                }
            }
            Some(TabKind::Browser(view)) => view.focus_handle(cx).focus(window, cx),
            // A subagent's transcript: its keys scroll it.
            Some(TabKind::Child(view)) => {
                let handle = view.read(cx).focus_handle(cx);
                handle.focus(window, cx)
            }
            // Its keys (J, K, N, V…) are the diff's.
            Some(TabKind::Changes) => self.changes.read(cx).diff.read(cx).focus_handle(cx).focus(window, cx),
            _ => self.focus.focus(window, cx),
        }
    }

    /// The focused file goes to the front of the recent ones.
    fn note_recent(&mut self, cx: &App) {
        let Some(TabKind::File(file)) = self.focused_ix().map(|ix| &self.tabs[ix].kind) else { return };
        let f = file.read(cx);
        let entry = (f.path.clone(), f.cursor_line, f.cursor_col);
        self.recent.retain(|(p, _, _)| *p != entry.0);
        self.recent.insert(0, entry);
        self.recent.truncate(50);
    }

    /// Recent files for Ctrl+E, the one you are in left out.
    /// Those still there are told apart off the UI thread (palette.rs).
    pub fn recent_files(&self, cx: &App) -> Vec<PathBuf> {
        let current = match self.focused_ix().map(|ix| &self.tabs[ix].kind) {
            Some(TabKind::File(f)) => Some(f.read(cx).path.clone()),
            _ => None,
        };
        let mut files: Vec<PathBuf> = self.recent.iter().map(|(p, _, _)| p.clone()).collect();
        // Open tabs restored from the last run count too, after the ones visited.
        for tab in &self.tabs {
            if let TabKind::File(f) = &tab.kind {
                let path = f.read(cx).path.clone();
                if !files.contains(&path) {
                    files.push(path);
                }
            }
        }
        files.retain(|p| Some(p) != current.as_ref());
        files
    }

    /// Back to a recent file: its tab as it is, or opened where the cursor was.
    pub fn reopen_recent(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.text_tab(&path, cx);
        match open {
            Some(ix) => {
                self.record_nav(cx);
                self.activate(ix, window, cx);
            }
            None => {
                let (line, col) = self.recent.iter().find(|(p, _, _)| *p == path).map_or((0, 0), |(_, l, c)| (*l, *c));
                self.open_file_as(path, line, col, OpenAs::Kept, window, cx);
            }
        }
    }

    /// Out of the tabs, and given back: a question's, kept while hidden.
    /// The diff of Changes laid out and coloured goes: it is made again from what the task keeps when Changes is
    /// next looked at.
    fn release_changes(&mut self, cx: &mut Context<Self>) {
        let diff = self.changes.read(cx).diff.clone();
        diff.update(cx, |state, cx| state.set_files([], cx));
        self.changes.update(cx, |changes, cx| {
            changes.set_hunks(Rc::default(), cx);
            changes.first_lines = Rc::default();
        });
        self.diffs.diff_stale = true;
    }

    pub fn show_view(&mut self, which: usize, window: &mut Window, cx: &mut Context<Self>) {
        match which {
            0 => {
                self.start_main_agent(window, cx);
                if let Some(ix) = self.agent_ix(Who::Main).or_else(|| self.tabs.iter().position(|t| t.title == "shell")) {
                    self.activate(ix, window, cx);
                }
            }
            1 => self.show_tab(|k| matches!(k, TabKind::Changes), window, cx),
            2 => self.show_tab(|k| matches!(k, TabKind::History), window, cx),
            _ => match self.tabs.iter().position(|t| t.agent.is_none() && matches!(t.kind, TabKind::Terminal(_))) {
                Some(ix) => self.activate(ix, window, cx),
                None => self.new_terminal(window, cx),
            },
        }
    }

    /// Alt+1/2/3: shows the panel and moves the keyboard there. Arrows move,
    /// Enter opens, F4 opens a changed file itself, Escape goes back to the tab.
    pub fn show_side_panel(&mut self, which: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_focus_mode(window, cx);
        self.reveal_side_panel(which, cx);
        match self.keyed {
            RightPane::Files => self.tree.update(cx, |t, cx| t.focus(window, cx)),
            _ => self.side_focus.focus(window, cx),
        }
    }

    /// The panel comes up and the keyboard stays where it is.
    pub fn reveal_side_panel(&mut self, which: usize, cx: &mut Context<Self>) {
        if !self.offers(strip::PANES[which.min(strip::PANES.len() - 1)]) {
            return;
        }
        self.side_over = true;
        self.keyed = strip::PANES[which.min(strip::PANES.len() - 1)];
        self.open_panel(self.keyed, cx);
        self.side_selected = match self.keyed {
            // Start on the prompt in view, or the declaration the cursor is in.
            RightPane::Structure if self.agent_in_view().is_some() => self.chat_in_view().and_then(|(_, chat)| chat.read(cx).prompt_in_view()).unwrap_or(0),
            RightPane::Structure => at_cursor(&self.structure_items(cx), self.structure_cursor(cx)).unwrap_or(0),
            _ => 0,
        };
        self.structure_panel.structure_select = self.keyed == RightPane::Structure && self.agent_in_view().is_none() && !self.structure_ready();
        cx.notify();
    }

    fn side_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let len = match self.keyed {
            RightPane::Changes => self.diffs.files.len(),
            // Over an agent's tab: its prompts, or a plan to read.
            RightPane::Structure if self.agent_in_view().is_some() => self.structure_prompts(cx).len(),
            RightPane::Structure => self.structure_items(cx).len(),
            RightPane::Tabs => self.listed_tabs().len(),
            RightPane::Database if event.keystroke.key != "escape" => {
                // Not a letter typed into its search.
                if self.side_has_focus.get() && self.db_key(&event.keystroke.key, window, cx) {
                    cx.stop_propagation();
                }
                return;
            }
            RightPane::Database => 0,
            RightPane::Files | RightPane::Run | RightPane::Http | RightPane::Plan => return,
        };
        match event.keystroke.key.as_str() {
            "down" if len > 0 => self.side_selected = (self.side_selected + 1).min(len - 1),
            "up" => self.side_selected = self.side_selected.saturating_sub(1),
            "enter" if len > 0 => {
                let ix = self.side_selected.min(len - 1);
                match self.keyed {
                    RightPane::Changes => {
                        let path = self.diffs.files[ix].path.clone();
                        self.show_changed_file(path, window, cx);
                    }
                    RightPane::Tabs => {
                        if let Some(&(tab, _)) = self.listed_tabs().get(ix) {
                            self.activate(tab, window, cx);
                        }
                    }
                    _ if self.agent_in_view().is_some() => self.go_to_prompt(ix, window, cx),
                    _ => {
                        let line = self.structure_items(cx)[ix].line;
                        if let Some((id, file)) = self.structure_target() {
                            if let Some(tab) = self.tabs.iter().position(|t| t.id == id) {
                                self.activate(tab, window, cx);
                            }
                            file.update(cx, |f, cx| f.go_to_line(line, 0, window, cx));
                        }
                    }
                }
                return;
            }
            "space" if len > 0 && self.keyed == RightPane::Changes && !self.two_lists() => {
                let path = self.diffs.files[self.side_selected.min(len - 1)].path.to_string();
                let stage = self.tick_of(&path) != Tick::Whole;
                self.tick(vec![path], stage, window, cx);
            }
            "f4" if len > 0 && self.keyed == RightPane::Changes => {
                let file = &self.diffs.files[self.side_selected.min(len - 1)];
                if !matches!(file.status, DiffFileStatus::Deleted) {
                    let (path, line) = (self.root.join(file.path.as_ref()), file.first_line.saturating_sub(1));
                    self.open_file(path, line, window, cx);
                }
                return;
            }
            "escape" => return self.focus_active(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// What is selected in the file the keyboard is in, when it is a few
    /// words on one line: what a search started from there looks for.
    fn selected_words(&self, cx: &App) -> String {
        let Some(TabKind::File(file)) = self.focused_ix().map(|ix| &self.tabs[ix].kind) else { return String::new() };
        let editor = file.read(cx).editor.read(cx);
        let range = editor.selected_range();
        if range.is_empty() || range.len() > 200 {
            return String::new();
        }
        let text = editor.selected_text().to_string();
        if text.contains('\n') { String::new() } else { text }
    }

    /// The file whose structure is to show: the one in front where the
    /// keyboard is, or the one beside a terminal that has it.
    fn file_in_view(&self) -> Option<usize> {
        let file = |id: usize| self.tabs.iter().any(|t| t.id == id && matches!(t.kind, TabKind::File(_))).then_some(id);
        let focused = self.focused_ix().map(|ix| self.tabs[ix].id);
        let beside = Pane::ALL.into_iter().filter(|&pane| pane != self.current).find_map(|pane| self.shown_in(pane).and_then(file));
        focused.and_then(file).or(beside)
    }

    /// An agent's change of `path` (absolute or in the task) in the Changes
    /// tab, at its line, where it is staged or reverted by parts.
    pub(super) fn review_change(&mut self, path: &str, line: u32, window: &mut Window, cx: &mut Context<Self>) {
        let rel = self.rel_path(std::path::Path::new(path));
        if !self.changed_paths.contains(rel.as_str()) {
            window.push_notification(Notification::info(format!("{rel} has no uncommitted change now: committed or put back since.")), cx);
            return;
        }
        // Turned by the task, which Changes cannot read while it is updated.
        self.turn_changes_to(DiffScope::Uncommitted, cx);
        // Beside the chat, as the files it follows, not over it.
        self.show_changed_file(rel.clone().into(), window, cx);
        if let (Some(ix), Some(chat)) = (self.tabs.iter().position(|t| matches!(t.kind, TabKind::Changes)), self.agent_chat(Who::Main)) {
            self.beside_chat(&chat, ix, window, cx);
            self.show_changed_file(rel.clone().into(), window, cx);
            if let Some(chat) = self.agent_ix(Who::Main) {
                self.activate(chat, window, cx);
            }
        }
        self.changes.update(cx, |c, cx| {
            c.show_change_at(&rel, line, cx);
        });
    }

    fn show_changed_file(&mut self, path: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tab(|k| matches!(k, TabKind::Changes), window, cx);
        let diff = self.changes.read(cx).diff.clone();
        diff.update(cx, |state, cx| {
            state.set_file_collapsed(&path, false, cx);
            state.scroll_to_file(&path, cx);
        });
        self.changes.update(cx, |changes, cx| changes.review_from(path, cx));
    }

}

impl Render for TaskView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.side_has_focus.set(self.side_focus.is_focused(window) || self.peek_focus.is_focused(window));
        self.db_lines(cx);
        self.keys_to_tab_asks(window, cx);
        self.settle_side(cx);
        if !std::mem::replace(&mut self.tabs_placed, true) {
            self.tabs_to_side(cx);
        }
        // Structure is of the file in view: with none there it shows none, not the one that was.
        let in_view = self.file_in_view();
        self.structure_panel.structure_file = in_view;
        // Told apart from the Structure file, which a tab coming to the front has set already.
        if std::mem::replace(&mut self.files_tree.tree_followed, in_view) != in_view && in_view.is_some() && self.panel_shown(RightPane::Files) && crate::state::with_settings(|s| s.tree_follows) {
            // Not while drawing: the tree is another view.
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| this.locate_in_tree(cx));
            })
            .detach();
        }
        // Narrow, the side panel would leave the task too little: it goes over it.
        let narrow = window.viewport_size().width < NARROW_WINDOW;
        if narrow != self.narrow {
            self.narrow = narrow;
            self.side_over = false;
        }
        if self.job.action != self.job.told_action {
            self.job.told_action = self.job.action.clone();
            let seen = self.panel_shown(RightPane::Changes) && self.zoomed.is_none();
            if let Some((ok, message)) = self.job.action.clone().filter(|_| !seen && self.visible) {
                let note = if ok { Notification::info(message) } else { Notification::error(message) };
                window.push_notification(note.title("Git"), cx);
            }
        }
        let content = self.render_panes(cx);
        div()
            .size_full()
            .track_focus(&self.focus)
            // Capture phase: terminals and editors handle mouse downs themselves.
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if let MouseButton::Navigate(direction) = event.button {
                    cx.stop_propagation();
                    this.navigate(direction == NavigationDirection::Back, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleZoom, window, cx| this.toggle_zoom_focused(window, cx)))
            .on_action(cx.listener(|this, _: &ShowOutline, window, cx| this.show_outline(window, cx)))
            .on_action(cx.listener(|this, _: &ShowBookmarks, window, cx| this.show_bookmarks(window, cx)))
            .on_action(cx.listener(|this, _: &ShowUsages, window, cx| this.show_usages_at_cursor(window, cx)))
            .on_action(cx.listener(|this, _: &SendToAgent, window, cx| this.send_editor_selection(window, cx)))
            .on_action(cx.listener(|this, _: &CopyReference, _, cx| this.copy_reference(cx)))
            .on_action(cx.listener(|this, _: &CopyFilePath, _, cx| this.copy_file_path(cx)))
            .on_action(cx.listener(|this, _: &ShowFileInFiles, _, cx| this.show_file_in_files(cx)))
            .on_action(cx.listener(|this, _: &RevealFile, _, cx| this.reveal_file(cx)))
            .on_action(cx.listener(|this, _: &ShowBranches, window, cx| this.branches_dialog(window, cx)))
            .on_action(cx.listener(|this, _: &ShowFileHistory, window, cx| this.open_file_history(window, cx)))
            .on_action(cx.listener(|this, _: &CompareFileWith, window, cx| this.compare_open_file(window, cx)))
            .map(|view| {
                // Air: what is told of the branch above its card.
                let main = match crate::style::look().plates {
                    true => v_flex().size_full().min_w_0().children(self.render_off_default(cx)).children(self.render_off_own(cx)).child(self.render_branch(cx)),
                    false => v_flex().size_full().min_w_0().child(self.render_branch(cx)).children(self.render_off_default(cx)).children(self.render_off_own(cx)),
                }
                .child(div().flex_1().min_h_0().child(content));
                let held = self.side != [None, None];
                // Narrow, the side would leave the task too little: it is over it, on asking.
                let body: AnyElement = if narrow || !held {
                    main.into_any_element()
                } else {
                    h_resizable("task")
                        // Air: no line, as between the sidebar and the task; a grip in the middle of the room between.
                        .when(crate::style::look().plates, |group| group.with_handle_appearance(panes::grip()))
                        .on_resize(|state, _, cx| {
                            if let Some(width) = state.read(cx).sizes().get(1).copied() {
                                cx.set_global(SidePanelWidth(width));
                            }
                        })
                        .child(resizable_panel().child(main))
                        .child(
                            resizable_panel()
                                .map(|panel| {
                                    let (first, least, most) = crate::style::look().side_panel;
                                    panel.size(cx.try_global::<SidePanelWidth>().map_or(px(first), |w| w.0.clamp(px(least), px(most)))).size_range(px(least)..px(most))
                                })
                                .fixed()
                                // Air: off the grip as far as the task's cards are on its other side.
                                .child(match crate::style::look().plates {
                                    true => div()
                                        .size_full()
                                        .pl(panes::beside())
                                        .bg(crate::theme::air_ground(cx))
                                        .child(div().size_full().bg(cx.theme().background).child(self.render_side(cx)))
                                        .into_any_element(),
                                    false => self.render_side(cx),
                                }),
                        )
                        .into_any_element()
                };
                let over = (narrow && held && self.side_over).then(|| {
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .h_full()
                        .w(px(320.))
                        .bg(cx.theme().background)
                        .shadow_lg()
                        .occlude()
                        .child(self.render_side(cx))
                });
                view.child(
                    h_flex()
                        .size_full()
                        .child(div().relative().flex_1().min_w_0().h_full().child(body).children(over).children(self.render_peek(cx)))
                        .child(self.render_strip(cx)),
                )
                .children(self.render_link_menu())
            })
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "tests/disk.rs"]
mod disk_tests;

#[cfg(all(test, unix))]
#[path = "tests/open_file_scenario.rs"]
mod open_file_scenario;

#[cfg(test)]
#[path = "tests/diff_update.rs"]
mod diff_update_tests;

/// What a task's terminals are told of its tickets and request: ids and
/// addresses, never a ticket's words (they grow stale, and could carry
/// instructions). None while tickets are off.
pub fn ticket_env(links: &[crate::state::TaskLink]) -> Vec<(String, String)> {
    if !crate::state::with_settings(|s| s.tickets) {
        return Vec::new();
    }
    let mut env = Vec::new();
    let tickets: Vec<&crate::state::TaskLink> = links.iter().filter(|l| l.is_ticket()).collect();
    if let Some(first) = tickets.first() {
        env.push(("IDEAE_TICKET".to_string(), first.key.clone()));
        if !first.url.is_empty() {
            env.push(("IDEAE_TICKET_URL".to_string(), first.url.clone()));
        }
        if !first.tracker.is_empty() {
            env.push(("IDEAE_TICKET_KIND".to_string(), first.tracker.clone()));
        }
        let urls: Vec<&str> = tickets.iter().map(|t| t.url.as_str()).filter(|u| !u.is_empty()).collect();
        if !urls.is_empty() {
            env.push(("IDEAE_TICKET_URLS".to_string(), urls.join(" ")));
        }
    }
    if let Some(pr) = links.iter().find(|l| l.what == "pr").filter(|l| !l.url.is_empty()) {
        env.push(("IDEAE_PR_URL".to_string(), pr.url.clone()));
    }
    env
}

// They script repositories with bash, which Windows lacks or has as WSL's.
#[cfg(all(test, unix))]
#[path = "tests/review_push.rs"]
mod review_push_tests;

#[cfg(all(test, unix))]
#[path = "tests/hierarchy.rs"]
mod hierarchy_tests;

/// The variable a long command is typed from.
const RUN_ENV: &str = "IDEAE_RUN";

/// What is typed into a new terminal for `line`, and a variable it needs.
/// It is typed before the shell's line editor reads it, while the terminal
/// takes whole lines: macOS keeps 1024 bytes of one (Linux 4096) and drops
/// the rest with its Enter, so a longer one runs from a variable.
fn typed_line(line: String) -> (String, Option<(String, String)>) {
    if cfg!(windows) || line.len() < 900 {
        return (line, None);
    }
    (format!("eval \"${RUN_ENV}\""), Some((RUN_ENV.to_string(), line)))
}

#[cfg(test)]
#[path = "tests/typed.rs"]
mod typed_tests;

#[cfg(all(test, unix))]
#[path = "tests/viewed.rs"]
mod viewed_tests;

#[cfg(all(test, unix))]
#[path = "tests/ticks.rs"]
mod ticks_tests;

#[cfg(test)]
#[path = "tests/slashed.rs"]
mod slashed_tests;

#[cfg(all(test, unix))]
#[path = "tests/switched.rs"]
mod switched_tests;

#[cfg(all(test, unix))]
#[path = "tests/databases.rs"]
mod databases_tests;

#[cfg(all(test, unix))]
#[path = "tests/versions.rs"]
mod versions_tests;
