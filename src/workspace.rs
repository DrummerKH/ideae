//! The window: projects and their tasks in the sidebar, the task in view, and
//! the state saved between runs.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    notification::Notification,
    h_flex, v_flex,
};
use gpui_kit::*;

use crate::{
    agent, git, naming,
    state::{self, ProjectState, State, TaskSession, TaskState},
    task::{SidePanelWidth, TaskEvent, TaskView},
    theme::{self, Appearance},
};

pub mod agents_ui;
pub mod archive_ui;
mod repeats_ui;
pub mod chats;
pub mod children;
mod steps_ui;
mod insights;
mod elsewhere;
mod hosts_ui;
mod clone_ui;
pub(crate) use hosts_ui::HostState;
mod merged_ui;
pub mod overlaps;
pub mod automation;
pub mod layered;
mod links_ui;
mod review_ui;
#[cfg(test)]
pub(crate) use review_ui::named_skill;
mod tickets_ui;
pub(crate) mod tickets_view;
pub mod present;
pub mod questions;
mod crew;
mod linked;
mod db_ui;
pub mod side;
pub mod spaces;
mod start;
mod quit;
mod debug_aids;
mod hooks;
mod persist;
mod model;
mod new_task;
mod pending;
mod tasks;
pub(crate) mod notes;
mod projects;
mod asleep;
mod usage_ui;
mod machine_ui;
mod settings;
mod desktop_ui;
mod updates_ui;
pub use model::{Project, TaskEntry, TaskLive};
pub mod variants;
pub mod welcome;

pub struct Workspace {
    pub projects: Vec<Project>,
    /// The task in view, by worktree path.
    pub active: Option<PathBuf>,
    pub(crate) sidebar: crate::sidebar::Sidebar,
    /// Set while the window is shown to others: what is left in it.
    pub presenting: Option<present::Presenting>,
    /// The spaces, the one in the window (none: all of them), and the
    /// task last looked at in each.
    pub spaces: Vec<spaces::Space>,
    pub space: Option<String>,
    last_in_space: std::collections::HashMap<Option<String>, PathBuf>,
    /// The agent given on the command line, over Settings.
    agent_override: Option<Option<String>>,
    hook_socket: Option<String>,
    /// Kept alive for the app's lifetime: dropping it removes the socket.
    _bridge: Option<agent::Bridge>,
    pub appearance: Appearance,
    power: machine_ui::Power,
    /// When the window last lost the keyboard; None while it has it.
    window_left: Option<std::time::Instant>,
    /// In the GNOME dash; asked once, not while the menu opens.
    /// How the app stands with the desktop, and whether it was told once that it is not listed there.
    pub desk: crate::desktop::Standing,
    told_unlisted: bool,
    /// Taps of a modifier, for Search everywhere's Shift twice (watched in
    /// the window's keystrokes, not bound: see `everywhere::Taps`).
    pub(crate) taps: Rc<std::cell::RefCell<crate::everywhere::Taps>>,
    pub sysmon: Entity<crate::sysmon::SysMon>,
    /// How far down the window's buttons were last placed (macOS): Air's title bar is higher.
    #[cfg(target_os = "macos")]
    pub(crate) window_buttons_y: Option<f32>,
    saves: persist::Saves,
    /// Tasks open in the last run and not loaded yet, the next one last.
    restoring: Vec<PathBuf>,
    /// Agents tasks' agents started (crew.rs).
    crew: crew::Crew,
    /// What agents asked of the user about other projects (linked.rs).
    link_asks: linked::Asks,
    /// The machine's store this window opened (crate::machine): its saves go to that one alone.
    store: u64,
    pub(crate) hosts: hosts_ui::Hosts,
    /// The next task made sends its prompt: the dialog filled it, nobody
    /// has anything to add.
    send_next_prompt: bool,
    /// What the next task made gives its agent with its prompt: files of its dialog.
    next_files: crate::attach::Attached,
    /// The next task made is made out of view: an agent's, the user allowed it (crew.rs).
    made_aside: bool,
    /// Tasks named by a ticket's key alone, named once from their agent.
    naming_tasks: std::collections::HashSet<PathBuf>,
    asides: questions::Asides,
    _subscriptions: Vec<Subscription>,
    _tick: Task<()>,
    pub build: crate::build_watch::BuildWatch,
    /// Clicked notifications send their task here.
    /// A clicked notification: its task, and the question it was of.
    open_task_tx: async_channel::Sender<(PathBuf, Option<u32>)>,
    /// Where the window is, to open there next time.
    window_place: Option<state::WindowPlace>,
    /// Where the window was asked to open, and when: some window managers
    /// place it a fixed offset away (frame or shadow insets), which would
    /// otherwise add up with every restart.
    requested_origin: Option<(Point<Pixels>, std::time::Instant)>,
    origin_offset: Point<Pixels>,
    pub(crate) updates: crate::update::Updates,
    /// Quitting while the agents go on: a restart, or the window's ×.
    keep_terminals: bool,
    overlap: overlaps::Tracked,
    /// What Insights follows as it happens, and its new findings by project.
    pub(crate) insight: insights::Watch,
    /// When each project's base branch was last fetched in the background.
    fetched: std::collections::HashMap<PathBuf, std::time::Instant>,
    /// Integrations whose reading went wrong this run: told once, and left
    /// alone a while when the tracker asked to slow down.
    pub(crate) ticket_trouble: std::collections::HashMap<String, (crate::integrations::IntError, std::time::Instant)>,
    /// The sidebar's Tickets: your lists as last read, what is open in them.
    pub(crate) tickets: tickets_view::Tickets,
    /// The group of variants whose screen is in view, in place of a task.
    pub active_group: Option<String>,
    /// On the group's screen, the variant the menu bar's task items act on: the one clicked last.
    pub group_card: Option<PathBuf>,
    pub(crate) groups: variants::Groups,
    pub(crate) used: usage_ui::Used,
    polling: children::Polling,
    /// Setups, teardowns, checks and what they wait for.
    auto: automation::AutoState,
    /// Where tasks are archived (archive.rs).
    pub archive_dir: PathBuf,
    waking: archive_ui::Waking,
    /// Settings asked for and being opened (the language servers looked for first): asked again, nothing more.
    pub(crate) settings_opening: bool,
    /// Where agents' reports go, from this machine's daemon and others'.
    #[cfg_attr(not(unix), allow(dead_code))]
    hook_tx: async_channel::Sender<agent::HookEvent>,
}

impl Workspace {

    // ------------------------------------------------------------ lookup

    /// Why a new task cannot go to `path` on `branch`: a task is there
    /// already. Two rows of one path would be one task twice.
    pub(super) fn task_in_the_way(&self, project: usize, path: &Path, branch: &str) -> Option<String> {
        let there = self.projects.iter().flat_map(|p| &p.tasks).find(|t| t.path == path);
        let on_it = || self.projects.get(project)?.tasks.iter().find(|t| !t.main && t.branch == branch);
        let t = there.or_else(on_it)?;
        Some(format!("A task is on {branch} already: {}. Switch to it, or give the new one words of its own.", t.label()))
    }

    /// The row of a task that could not be made, and none other of its path.
    pub(super) fn drop_unmade(&mut self, path: &Path) {
        for p in &mut self.projects {
            if let Some(ti) = p.tasks.iter().rposition(|t| t.path == path && t.live.busy.is_some()) {
                p.tasks.remove(ti);
                return;
            }
        }
    }

    /// The task of that worktree.
    pub fn entry(&self, path: &Path) -> Option<&TaskEntry> {
        self.find(path).map(|(pi, ti)| &self.projects[pi].tasks[ti])
    }

    /// The project whose main checkout is at `path`.
    pub fn project_at(&self, path: &Path) -> Option<usize> {
        self.projects.iter().position(|p| p.path == path)
    }

    /// `f` on the task in view, when there is one.
    pub fn in_view<R>(&self, cx: &mut App, f: impl FnOnce(&mut TaskView, &mut Context<TaskView>) -> R) -> Option<R> {
        self.active_view().map(|view| view.update(cx, f))
    }

    pub fn find(&self, path: &Path) -> Option<(usize, usize)> {
        self.projects.iter().enumerate().find_map(|(pi, p)| {
            p.tasks.iter().position(|t| t.path == path).map(|ti| (pi, ti))
        })
    }

    fn entry_mut(&mut self, path: &Path) -> Option<&mut TaskEntry> {
        let (pi, ti) = self.find(path)?;
        Some(&mut self.projects[pi].tasks[ti])
    }

    pub fn views(&self) -> Vec<Entity<TaskView>> {
        self.projects.iter().flat_map(|p| &p.tasks).filter_map(|t| t.live.view.clone()).collect()
    }

    pub fn active_view(&self) -> Option<Entity<TaskView>> {
        let (pi, ti) = self.find(self.active.as_ref()?)?;
        self.projects[pi].tasks[ti].live.view.clone()
    }

    /// The project of the task in view; a chat's is none (chats.rs).
    pub fn active_project(&self) -> Option<usize> {
        self.active.as_ref().and_then(|a| self.find(a)).map(|(pi, _)| pi).filter(|&pi| !self.projects[pi].chats)
    }

    // ------------------------------------------------------------ tasks

    pub(super) fn stop(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let entry = &mut self.projects[pi].tasks[ti];
        let Some(view) = entry.live.view.take() else { return };
        entry.session = view.read(cx).session(cx);
        entry.session.pause_agent();
        // What runs for its group ends with it: a check in it, a judge reading it.
        let group = entry.group.clone();
        if !group.is_empty() {
            self.stop_runs(&group, window, cx);
        }
        let entry = &mut self.projects[pi].tasks[ti];
        view.update(cx, |t, cx| t.shut_down(cx));
        // Their agents end with it; each goes on when its question is opened.
        for q in entry.questions.iter_mut().filter(|q| q.closed == 0) {
            q.asleep = true;
        }
        // Their subagents end with them: no rows left of them, none "at work".
        // Nor found again in their files when it goes on.
        for row in entry.live.children.drain(..) {
            entry.live.children_gone.insert(row.child.id);
        }
        // Nor waited for: a turn of before does not end when it goes on.
        entry.live.waiting.clear();
        entry.live.child_readers.clear();
        entry.live.child_plans.clear();
        // Paused as any task is, the main thread too: the branch work starts
        // from is one click away, with its tabs.
        if !entry.main {
            self.teardown(path, window, cx);
        }
        if self.active.as_deref() == Some(path) {
            self.active = None;
            // Not one out of the window: another space's, or left out of a presentation.
            let next = self
                .projects
                .iter()
                .enumerate()
                .flat_map(|(pi, p)| p.tasks.iter().enumerate().map(move |(ti, t)| (pi, ti, t)))
                .filter(|(pi, ti, t)| t.live.view.is_some() && self.shows(*pi, *ti))
                .map(|(_, _, t)| t)
                .max_by_key(|t| t.last_active);
            if let Some(next) = next.map(|t| t.path.clone()) {
                self.switch(&next, window, cx);
            }
        }
        self.save_later(cx);
        crate::procs::trim_memory_later();
        cx.notify();
    }

    /// Classes, files, symbols, commands and text in one list (Shift
    /// twice): the task in view's, the window's commands without one.
    pub fn search_everywhere(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<crate::everywhere::Everywhere> {
        let entries = self.palette_entries(cx);
        let task = self.active_view();
        let (root, files, symbols) = match &task {
            Some(task) => {
                let (root, files, symbols) = task.read(cx).search_sources();
                (Some(root), files, symbols)
            }
            None => (None, Default::default(), None),
        };
        let task = task.map(|t| t.downgrade()).unwrap_or_else(WeakEntity::new_invalid);
        crate::everywhere::open(root, files, symbols, entries, task, window, cx)
    }

    /// `given`: its prompt is sent, not left for you to finish.
    /// `files`: what its agent is given with the prompt (crate::attach).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_worktree_task(&mut self, project: usize, title: String, prompt: String, notes: Vec<String>, agents: Vec<String>, given: bool, files: crate::attach::Attached, window: &mut Window, cx: &mut Context<Self>) {
        // Variants are sent their prompt anyway.
        if notes.len() > 1 {
            return self.create_variants(project, title, prompt, notes, agents, files, window, cx);
        }
        // A colleague's request pasted: a task on its branch.
        if let Some((kind, number, url)) = title.split_whitespace().find_map(|w| crate::integrations::request_of_url(w).map(|(k, n)| (k, n, w.to_string()))) {
            return self.create_request_task(project, kind, number, url, prompt, agents, given, files, window, cx);
        }
        let Some(p) = self.projects.get(project) else { return };
        let branch = naming::branch_name_as(&title, &p.values().branch);
        self.create_task_on_branch(project, branch, title, prompt, agents, given, false, files, window, cx);
    }

    /// A task on `branch`: origin's of that name when it has one (git), else
    /// a new one from the base. `review`: on a colleague's branch, to review.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_task_on_branch(
        &mut self,
        project: usize,
        branch: String,
        title: String,
        prompt: String,
        agents: Vec<String>,
        given: bool,
        review: bool,
        files: crate::attach::Attached,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.projects.get(project) else { return };
        let (repo, base) = (p.path.clone(), p.values().base.clone());
        let path = git::task_worktree_dir(&repo, &branch);
        if let Some(why) = self.task_in_the_way(project, &path, &branch) {
            window.push_notification(Notification::error(why).title("Could not create the task"), cx);
            return;
        }
        let p = &mut self.projects[project];
        p.collapsed = false;
        let links = crate::integrations::tickets::links_for_task(&title, &prompt, &crate::integrations::of_resolved(&p.resolved));
        p.tasks.push(TaskEntry {
            rec: crate::state::TaskRecord {
                path: path.clone(),
                branch: branch.clone(),
                links,
                links_read: true,
                title,
                last_active: state::now(),
                prompt: prompt.clone(),
                created: state::now(),
                agent: agents_ui::pick_profile(agents.first().map_or("", String::as_str)),
                choices: agents_ui::pick_choices(agents.first().map_or("", String::as_str)),
                fresh: true,
                review,
                ..Default::default()
            },
            live: TaskLive { busy: Some("creating…".into()), ..Default::default() },
            ..Default::default()
        });
        // In view at once, unless an agent started it: what you look at stays.
        let sends = state::settings().send_new_prompt || given || self.made_aside || std::env::var_os("IDEAE_NEW_TASK").is_some();
        let stage = self.making(&path, !self.made_aside, sends && !prompt.is_empty(), window, cx);
        if let Some(link) = self.projects[project].tasks.last().and_then(|t| t.ticket().cloned()) {
            self.ask_for_integration(project, &link, window, cx);
        }
        cx.notify();
        let project_root = repo.clone();
        cx.spawn_in(window, async move |this, cx| {
            let copy_env = state::settings().copy_env;
            let result = cx
                .background_spawn(async move {
                    stage.set("Asking origin, making the worktree");
                    let copy = crate::project_config::resolve(&repo).config.task.copy;
                    let copy_env = copy_env && copy.is_none();
                    // A review is of a branch there is, never a new one from the base.
                    let made = if review { git::review_worktree(&repo, &branch, copy_env) } else { git::new_task_worktree(&repo, &branch, &base, copy_env) };
                    made_ready(&repo, &made, copy, &stage);
                    made
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok((_, told)) => {
                        // Not from the base: on origin's branch of its name, or one here.
                        if let Some(told) = told {
                            window.push_notification(Notification::info(told).title("On a branch there was already").autohide(false), cx);
                        }
                        if let Some(news) = crate::project_config::clone_news(&project_root) {
                            window.push_notification(Notification::info(news).title("Built from scratch"), cx);
                        }
                        let spawned = this.entry_mut(&path).is_some_and(|entry| entry.spawned_by.is_some());
                        // Sent when Settings say so, and always when nobody is there to press Enter (IDEAE_NEW_TASK,
                        // an agent's task) or there is nothing to finish (a prompt the dialog filled).
                        let send = state::settings().send_new_prompt || spawned || given || std::env::var_os("IDEAE_NEW_TASK").is_some();
                        this.made(&path, (!prompt.is_empty() || !files.is_empty()).then_some((prompt, send)), files, window, cx);
                        this.task_made(&path, window, cx);
                        this.check_ticket(&path, window, cx);
                    }
                    Err(e) => {
                        let draft = this.unmade(&path, window, cx);
                        window.push_notification(Notification::error(pending::with_draft(e, draft, cx)).title("Could not create the task"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ order

    /// What the agent of a task said, as far as it is to be shown: not
    /// while presenting, not when turned off. Whole, for a notification.
    pub fn said_shown(&self, view: &Entity<crate::task::TaskView>, cx: &App) -> Option<SharedString> {
        if self.is_presenting() || !state::with_settings(|s| s.show_said) {
            return None;
        }
        view.read(cx).agent.shown_said().map(|said| said.whole.clone())
    }

    pub fn placed_at(&mut self, origin: Option<Point<Pixels>>) {
        self.requested_origin = origin.map(|o| (o, std::time::Instant::now()));
    }

}

/// The base of a task's work: the branch its request goes into, else the one its project's new tasks start from;
/// none for the remote's default branch.
fn base_hint(pr: Option<&crate::pr::Pr>, project_base: &str) -> Option<String> {
    pr.map(|pr| pr.target.trim())
        .filter(|target| !target.is_empty())
        .or(Some(project_base.trim()).filter(|base| !base.is_empty()))
        .map(str::to_string)
}

/// The repository a path is in: its main worktree, or the path itself.
fn project_root(path: &Path) -> Option<PathBuf> {
    let path = std::fs::canonicalize(path).ok()?;
    Some(git::main_worktree(&path).unwrap_or(path))
}

/// Lets what else waits for the UI thread (a frame, input) go first.
fn yield_now() -> impl std::future::Future<Output = ()> {
    let mut yielded = false;
    std::future::poll_fn(move |cx| {
        if std::mem::replace(&mut yielded, true) {
            return std::task::Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    })
}

use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;

#[cfg(test)]
mod base_hint_tests {
    use crate::pr::{Checks, Pr, PrState};

    /// A task's base: the branch its request goes into, else its project's for new tasks, else none (the remote's
    /// default).
    #[test]
    fn a_task_s_base_is_its_request_s_then_its_project_s() {
        let pr = |target: &str| Pr { number: 1, url: "u".into(), state: PrState::Open, checks: Checks::None, open_feedback: 0, open_threads: 0, review: Default::default(), conflicts: false, target: target.into(), failed: Vec::new() };
        assert_eq!(super::base_hint(Some(&pr("production")), "develop").as_deref(), Some("production"));
        assert_eq!(super::base_hint(Some(&pr("")), " develop ").as_deref(), Some("develop"), "a request that does not say");
        assert_eq!(super::base_hint(None, "develop").as_deref(), Some("develop"));
        assert_eq!(super::base_hint(None, " "), None);
    }
}

#[cfg(test)]
mod paused_tests {
    use super::TaskEntry;
    use crate::state::{TabSession, TaskSession, TaskState};

    /// A task not open when the app stopped comes back paused: its agent waits
    /// for its tab in front; one open then goes on as it opens.
    #[test]
    fn a_task_not_open_at_the_last_stop_is_paused() {
        let session = TaskSession { tabs: vec![TabSession { kind: "agent".into(), ..Default::default() }, TabSession { kind: "file".into(), ..Default::default() }], ..Default::default() };
        let task = |open| TaskEntry::of_saved(&TaskState { open, session: session.clone(), ..Default::default() });
        assert!(task(true).session.agent_runs());
        assert!(!task(false).session.agent_runs());
        assert_eq!(task(false).session.tabs[0].kind, "paused-agent");
        assert!(TaskSession::default().agent_runs(), "a new task's starts");
    }
}

/// A new worktree made ready for its task: the ignored files the project
/// copies, its build folders cloned; `stage` told of each.
pub(super) fn made_ready<T>(repo: &Path, made: &Result<(PathBuf, T), String>, copy: Option<Vec<String>>, stage: &pending::Stage) {
    let Ok((dir, _)) = made else { return };
    if let Some(copy) = copy {
        stage.set("Copying the project's files");
        crate::project_config::copy_ignored(repo, dir, &copy);
    }
    stage.set("Cloning build folders");
    crate::project_config::clone_folders(repo, &[dir]);
}
