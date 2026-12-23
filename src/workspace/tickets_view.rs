//! The sidebar's Tickets, apart from how it is drawn: your lists read with
//! your token (once at the start, on opening it, every 5 minutes while it
//! is open, on ⟳), kept in memory; each ticket's sessions found by its key
//! (a task's links, title or branch; a question's title; an archived
//! task's), no record of their own; what a ticket's row does: a task, a
//! question or a review of it in one of its projects, its page.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Workspace;
use crate::integrations::search::{Found, Listed};
use crate::integrations::{IntError, Integration, read::TicketBody};

/// How often lists are read again while Tickets is open.
const EVERY: Duration = Duration::from_secs(300);
/// Opened again sooner than this, Tickets shows what it read.
const FRESH: Duration = Duration::from_secs(60);
/// The most tickets whose description is kept (those opened).
const BODIES: usize = 40;

/// A list as it asks: its integration and its query. A list renamed or
/// moved keeps what it read.
pub(crate) type ListKey = (String, String);

/// What a list read last.
pub(crate) struct Listing {
    pub found: Result<Found, String>,
}

/// One of a ticket's sessions: a task, or a question of one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Session {
    Task(PathBuf),
    Question(PathBuf, u32),
}

impl Session {
    /// Its task's folder.
    pub(crate) fn path(&self) -> &PathBuf {
        match self {
            Session::Task(path) | Session::Question(path, _) => path,
        }
    }
}

/// What came of a key asked of a tracker by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    Reading,
    /// The tracker does not know it.
    Unknown,
    /// No answer: not asked again till the lists are read again.
    Failed,
}

/// The tickets' sessions by key, made of the tasks as they were at a save.
#[derive(Default)]
pub(crate) struct Index {
    pub sessions: HashMap<String, Vec<Session>>,
    /// Each task's keys, those it is found by.
    pub keys: HashMap<PathBuf, Vec<String>>,
}

#[derive(Default)]
pub(crate) struct Tickets {
    /// Tickets is in the sidebar in place of the projects.
    pub shown: bool,
    pub read: HashMap<ListKey, Listing>,
    /// Where each key is in `read`: the first list holding it.
    by_key: HashMap<String, (ListKey, usize)>,
    /// Lists being read now.
    pub reading: usize,
    /// Asked to read while reading: once more when that ends (a list changed meanwhile).
    again: bool,
    /// The lists changed elsewhere (Settings, another window): read at the next tick while Tickets is shown.
    pub stale: bool,
    last: Option<Instant>,
    /// The ticket opened in the list, its description read then (or why not).
    pub open: Option<String>,
    pub bodies: HashMap<String, Result<TicketBody, String>>,
    /// The open ticket was brought into view by a task's mark: marked until another is opened.
    pub marked: bool,
    /// What you folded: kept over a restart, a search changes none of it.
    pub folds: crate::state::TicketFolds,
    /// What is folded while a search is typed: all open at first, gone when it is cleared.
    pub searched: crate::state::TicketFolds,
    /// The project a ticket's next session goes to, as chosen in its row.
    pub project_for: HashMap<String, PathBuf>,
    /// Archived tasks by the keys they hold, read with the lists.
    pub archived: Rc<HashMap<String, Vec<crate::archive::Archived>>>,
    /// Starred's and With sessions' tickets none of your lists held, read by their keys, each with the Jira read.
    pub keyed: HashMap<String, (Listed, String)>,
    /// Keys asked by themselves: being read, unknown to the tracker or not answered.
    asked: HashMap<String, Asked>,
    /// Tickets whose sessions are shown under them: folded at first, to the button on their row.
    pub unfolded: HashSet<String>,
    /// A key the search asked Jira for, none of the shown holding it: shown under the search.
    pub looked_up: Option<String>,
    index: std::cell::RefCell<Option<(u64, Rc<Index>)>>,
    timer: Option<Task<()>>,
}

impl Tickets {
    pub(crate) fn shown(shown: bool, folds: crate::state::TicketFolds) -> Self {
        Self { shown, folds, ..Default::default() }
    }

    /// What a list read, kept, where its keys are noted again.
    fn keep_read(&mut self, key: ListKey, found: Result<Found, String>) {
        self.read.insert(key, Listing { found });
        self.note_keys();
    }

    fn note_keys(&mut self) {
        self.by_key.clear();
        for (list, l) in &self.read {
            for (ix, t) in l.found.as_ref().map(|f| f.tickets.as_slice()).unwrap_or_default().iter().enumerate() {
                self.by_key.entry(t.key.clone()).or_insert_with(|| (list.clone(), ix));
            }
        }
    }

    /// A ticket as your lists read it, with the integration read.
    fn listed(&self, key: &str) -> Option<(&Listed, &str)> {
        let (list, ix) = self.by_key.get(key)?;
        let t = self.read.get(list)?.found.as_ref().ok()?.tickets.get(*ix)?;
        Some((t, list.0.as_str()))
    }

    /// A ticket as last read: by a list of yours, else by its key.
    fn ticket(&self, key: &str) -> Option<(&Listed, &str)> {
        self.listed(key).or_else(|| self.keyed.get(key).map(|(t, i)| (t, i.as_str())))
    }
}

/// A key in capitals, copied only when it is not already.
fn upper(key: &str) -> std::borrow::Cow<'_, str> {
    if key.chars().any(char::is_lowercase) { key.to_uppercase().into() } else { key.into() }
}

/// A block of Tickets that folds.
#[derive(Clone)]
pub(crate) enum TicketFold {
    List(String),
    Starred,
    Working,
}

/// The keys a task is found by: its tickets', the one its title starts
/// with, those in its branch; in capitals, each once.
pub(crate) fn keys_of(links: &[crate::state::TaskLink], title: &str, branch: &str) -> Vec<String> {
    let mut keys: Vec<String> = links.iter().filter(|l| l.is_ticket()).map(|l| l.key.clone()).collect();
    keys.extend(crate::integrations::tickets::key_at_start(title).map(str::to_string));
    keys.extend(crate::integrations::tickets::keys_in(branch));
    let mut seen = HashSet::new();
    keys.into_iter().map(|k| k.to_uppercase()).filter(|k| seen.insert(k.clone())).collect()
}

/// `from` put just before `to`, or last when `to` is past the end, as a project dragged; whether it moved.
pub(crate) fn moved<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from >= items.len() || to > items.len() || to == from || to == from + 1 {
        return false;
    }
    let item = items.remove(from);
    items.insert(if to > from { to - 1 } else { to }, item);
    true
}

fn index_of(projects: &[super::Project]) -> Index {
    let mut index = Index::default();
    for t in projects.iter().flat_map(|p| &p.tasks) {
        // An agent's own worktree is its task's; a task being made is not one yet.
        if t.live.side.is_none() && !t.main {
            let keys = keys_of(&t.links, &t.title, &t.branch);
            for key in &keys {
                index.sessions.entry(key.clone()).or_default().push(Session::Task(t.path.clone()));
            }
            index.keys.insert(t.path.clone(), keys);
        }
        for q in t.questions.iter().filter(|q| q.closed == 0) {
            if let Some(key) = crate::integrations::tickets::key_at_start(&q.title) {
                index.sessions.entry(key.to_uppercase()).or_default().push(Session::Question(t.path.clone(), q.id));
            }
        }
    }
    index
}

impl Workspace {
    /// The integrations a list may ask: Jira's, of Settings, then of each project's layers.
    fn list_integrations(&self) -> Vec<Integration> {
        let global: Vec<Integration> = crate::state::with_settings(|s| s.integrations.iter().filter_map(|e| Integration::from_entry(e, crate::layers::Layer::Global)).collect());
        let projects = self.projects.iter().filter(|p| !p.chats).flat_map(|p| crate::integrations::of_resolved(&p.resolved));
        crate::integrations::for_lists(global.into_iter().chain(projects))
    }

    /// After the layers were resolved again: the list the first Jira brings, put among yours once.
    pub(super) fn note_default_jira(&mut self, cx: &mut Context<Self>) {
        if !crate::state::with_settings(|s| s.default_ticket_list) {
            return;
        }
        let Some(jira) = self.list_integrations().into_iter().next().map(|i| i.id) else { return };
        let mut settings = crate::state::settings();
        if crate::state::TicketList::seed(&mut settings, Some(&jira)) {
            crate::state::set_settings(settings);
            self.save_later(cx);
        }
    }

    /// The lists of Tickets, in their order.
    pub(crate) fn ticket_lists(&self) -> Vec<crate::state::TicketList> {
        crate::state::with_settings(|s| s.ticket_lists.clone())
    }

    /// Whether the sidebar shows Tickets now, in place of the projects.
    pub(crate) fn showing_tickets(&self) -> bool {
        self.tickets.shown && self.tickets_offered()
    }

    /// A list's dialog from the sidebar (`New` adds one): what it keeps goes into Settings at once, read then.
    pub(crate) fn ticket_list_dialog(&mut self, editing: crate::ticket_lists_ui::Editing, window: &mut Window, cx: &mut Context<Self>) {
        use crate::ticket_lists_ui::Editing;
        let settings = crate::state::settings();
        let start = match editing {
            Editing::New => crate::state::TicketList::default(),
            Editing::At(ix) => settings.ticket_lists.get(ix).cloned().unwrap_or_default(),
        };
        let draft = Rc::new(std::cell::RefCell::new(settings));
        let layers = Rc::new(std::cell::RefCell::new(self.layer_drafts()));
        let (this, kept) = (cx.weak_entity(), draft.clone());
        let then: crate::ticket_lists_ui::Kept = Rc::new(move |window, cx| {
            let lists = kept.borrow().ticket_lists.clone();
            let _ = this.update(cx, |w, cx| {
                w.set_ticket_lists(lists, cx);
                w.read_ticket_lists(window, cx);
            });
        });
        crate::ticket_lists_ui::dialog(editing, start, draft, layers, Some(then), window, cx);
    }

    /// Your lists exported as text to send: the one at `only` at once, else those chosen in a dialog.
    pub(crate) fn export_ticket_lists(&mut self, only: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let (lists, known) = (self.ticket_lists(), self.list_integrations());
        match only {
            Some(ix) => {
                if let Some(list) = lists.get(ix) {
                    crate::ticket_lists_ui::export_one(list.clone(), &known, window, cx);
                }
            }
            None => crate::ticket_lists_ui::export_dialog(lists, known, window, cx),
        }
    }

    /// Lists another sent, from the clipboard or pasted: those chosen after yours, read at once.
    pub(crate) fn import_ticket_lists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let add: crate::ticket_lists_ui::Add = Rc::new(move |taken, window, cx| {
            let _ = this.update(cx, |w, cx| {
                let mut lists = w.ticket_lists();
                lists.extend(taken);
                w.set_ticket_lists(lists, cx);
                w.read_ticket_lists(window, cx);
            });
        });
        crate::ticket_lists_ui::import_dialog(self.ticket_lists(), self.list_integrations(), add, window, cx);
    }

    /// Your lists changed from the sidebar: in Settings as they are now otherwise.
    fn set_ticket_lists(&mut self, lists: Vec<crate::state::TicketList>, cx: &mut Context<Self>) {
        self.set_tickets_setting(cx, |s| s.ticket_lists = lists);
    }

    /// One of Tickets' own settings changed (its lists, stars, With sessions): none a layer or anything else reads,
    /// so kept without settings applied again.
    fn set_tickets_setting(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut crate::state::Settings)) {
        let mut settings = crate::state::settings();
        change(&mut settings);
        crate::state::set_settings(settings);
        self.save_later(cx);
        cx.notify();
    }

    /// A list put just before the one at `to`, or last past the end (dragged, Move up or down).
    pub(crate) fn move_ticket_list(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let mut lists = self.ticket_lists();
        if moved(&mut lists, from, to) {
            self.set_ticket_lists(lists, cx);
        }
    }

    /// A list removed, once the user says so.
    pub(crate) fn remove_ticket_list(&mut self, li: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.ticket_lists().get(li).map(|l| l.name.clone()) else { return };
        let ask = crate::dialogs::Ask::new(format!("Remove the list \"{name}\"?"), "Remove", crate::dialogs::Danger::GoneForGood).told("Its query is gone with it.");
        let me = cx.weak_entity();
        crate::dialogs::confirm(window, cx, me, ask, move |w, _, cx| {
            let mut lists = w.ticket_lists();
            // The one asked about, though the lists changed meanwhile.
            if lists.get(li).is_some_and(|l| l.name == name) {
                lists.remove(li);
                w.set_ticket_lists(lists, cx);
            }
        });
    }

    /// Whether Tickets' search has words in it: its folds are then its own.
    pub(crate) fn searching_tickets(&self, cx: &App) -> bool {
        !self.sidebar.ticket_search.read(cx).value().trim().is_empty()
    }

    /// What is folded as Tickets shows now: yours, or the search's while one is typed.
    pub(crate) fn ticket_folds(&self, cx: &App) -> &crate::state::TicketFolds {
        if self.searching_tickets(cx) { &self.tickets.searched } else { &self.tickets.folds }
    }

    /// What is folded changed: yours, kept; the search's while one is typed, gone with it.
    fn change_ticket_folds(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut crate::state::TicketFolds)) {
        let searching = self.searching_tickets(cx);
        change(if searching { &mut self.tickets.searched } else { &mut self.tickets.folds });
        if !searching {
            self.save_later(cx);
        }
        cx.notify();
    }

    /// A block folded or unfolded.
    pub(crate) fn toggle_ticket_fold(&mut self, fold: TicketFold, cx: &mut Context<Self>) {
        self.change_ticket_folds(cx, |folds| match fold {
            TicketFold::List(name) => {
                if !folds.lists.remove(&name) {
                    folds.lists.insert(name);
                }
            }
            TicketFold::Starred => folds.starred = !folds.starred,
            TicketFold::Working => folds.working = !folds.working,
        });
    }

    /// Whether every block shown is folded: the lists, and Starred and With sessions while they are there.
    pub(crate) fn ticket_lists_folded(&self, cx: &App) -> bool {
        let folds = self.ticket_folds(cx);
        let lists = crate::state::with_settings(|s| !s.ticket_lists.is_empty() && s.ticket_lists.iter().all(|l| folds.lists.contains(&l.name)));
        lists && (folds.starred || self.starred_keys().is_empty()) && (folds.working || self.working_tickets(cx).is_empty())
    }

    /// Every block folded; when they are, unfolded.
    pub(crate) fn fold_ticket_lists(&mut self, cx: &mut Context<Self>) {
        let folded = self.ticket_lists_folded(cx);
        let names: Vec<String> = self.ticket_lists().into_iter().map(|l| l.name).collect();
        self.change_ticket_folds(cx, |folds| {
            if folded {
                folds.lists.clear();
            } else {
                folds.lists.extend(names);
            }
            (folds.starred, folds.working) = (!folded, !folded);
        });
    }

    /// Whether Tickets is offered: tickets on, Tickets in the sidebar, a list to show.
    pub(crate) fn tickets_offered(&self) -> bool {
        crate::state::with_settings(|s| s.tickets && s.tickets_view && (!s.ticket_lists.is_empty() || !s.starred_tickets.is_empty()))
    }

    /// Each ticket's sessions, made again only after a change was saved.
    pub(crate) fn ticket_sessions(&self) -> Rc<Index> {
        let at = self.saves.save_seq;
        if let Some((_, index)) = self.tickets.index.borrow().as_ref().filter(|(made, _)| *made == at) {
            return index.clone();
        }
        let index = Rc::new(index_of(&self.projects));
        *self.tickets.index.borrow_mut() = Some((at, index.clone()));
        index
    }

    /// At the start, once the teams' files are read (their integrations):
    /// the lists read, and Tickets opened again if it was open.
    pub(super) fn start_tickets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update_in(cx, |w, window, cx| match w.tickets.shown {
                true => w.show_tickets(true, window, cx),
                false => w.read_ticket_lists(window, cx),
            });
        })
        .detach();
    }

    /// Tickets shown or not: while it is, read now unless just read, and
    /// every 5 minutes.
    pub(crate) fn show_tickets(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.tickets.shown = on;
        self.tickets.timer = None;
        if on {
            let failed = self.tickets.read.values().any(|l| l.found.is_err());
            let unread = self.ticket_lists().iter().any(|l| !self.tickets.read.contains_key(&(l.integration.clone(), l.asks())));
            if failed || unread || self.tickets.last.is_none_or(|at| at.elapsed() >= FRESH) {
                self.read_ticket_lists(window, cx);
            }
            self.tickets.timer = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(EVERY).await;
                    if this.update_in(cx, |w, window, cx| w.read_ticket_lists(window, cx)).is_err() {
                        break;
                    }
                }
            }));
        }
        self.save_later(cx);
        cx.notify();
    }

    /// Reads every list, each off the UI thread, and the archive's tickets.
    /// A tracker that asked to slow down, or refused the token, is left
    /// alone as it is for a ticket's mark; a list's own trouble (its query)
    /// is told in its group.
    pub(crate) fn read_ticket_lists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tickets.stale = false;
        let lists = if self.tickets_offered() { self.ticket_lists() } else { Vec::new() };
        if self.tickets.reading > 0 {
            self.tickets.again = true;
            return;
        }
        self.read_missing_tickets(true, window, cx);
        self.read_archived_tickets(cx);
        if lists.is_empty() {
            return;
        }
        self.tickets.last = Some(Instant::now());
        let wanted: HashSet<ListKey> = lists.iter().map(|l| (l.integration.clone(), l.asks())).collect();
        self.tickets.read.retain(|key, _| wanted.contains(key));
        self.tickets.note_keys();
        let jira = self.list_integrations();
        let mut asked = HashSet::new();
        for list in lists {
            let key: ListKey = (list.integration.clone(), list.asks());
            // Two lists asking the same: read once.
            if !asked.insert(key.clone()) {
                continue;
            }
            let Some(integration) = jira.iter().find(|i| i.id == list.integration).cloned() else {
                self.tickets.keep_read(key, Err(format!("Its integration, {}, is not set up: choose another in Settings → Integrations.", list.integration)));
                continue;
            };
            if let Err(e) = self.may_ask(&integration) {
                // What it read before stays, while the tracker is left alone.
                if !self.tickets.read.contains_key(&key) {
                    self.tickets.keep_read(key, Err(e.to_string()));
                }
                continue;
            }
            self.tickets.reading += 1;
            let found = crate::integrations::secret_store::with_token(&integration, cx, move |i, token| crate::integrations::search::list(i, &list.query, &list.filter, token, crate::integrations::search::MOST));
            cx.spawn_in(window, async move |this, cx| {
                let found = found.await;
                let _ = this.update_in(cx, |w, window, cx| {
                    w.tickets.reading = w.tickets.reading.saturating_sub(1);
                    w.tracker_answered(&integration, found.as_ref().err(), window, cx);
                    w.tickets.keep_read(key, found.map_err(|e| e.to_string()));
                    if w.tickets.reading == 0 {
                        w.keep_listed_bodies();
                        if std::mem::take(&mut w.tickets.again) {
                            w.read_ticket_lists(window, cx);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// A tracker answered a list or keys: as it is for a ticket's mark, its trouble noted or cleared. A list's own
    /// trouble (its query, a key it does not know) is the list's, not the tracker's.
    fn tracker_answered(&mut self, integration: &Integration, failed: Option<&IntError>, window: &mut Window, cx: &mut Context<Self>) {
        match failed {
            None => {
                self.ticket_trouble.remove(&integration.id);
            }
            Some(e @ (IntError::NotSignedIn { .. } | IntError::Forbidden | IntError::RateLimited)) => self.reading_failed(integration, e.clone(), window, cx),
            Some(_) => {}
        }
    }

    /// The descriptions kept: of tickets still listed, a bounded few.
    fn keep_listed_bodies(&mut self) {
        let Tickets { bodies, by_key, keyed, open, .. } = &mut self.tickets;
        bodies.retain(|key, _| by_key.contains_key(key) || keyed.contains_key(key));
        // Too many: all but the open one's.
        if bodies.len() > BODIES {
            bodies.retain(|key, _| open.as_ref() == Some(key));
        }
    }

    /// The archive's tasks by the keys they hold, off the UI thread (with the lists, and when a task is archived or
    /// restored).
    pub(crate) fn read_archived_tickets(&mut self, cx: &mut Context<Self>) {
        if !self.tickets_offered() {
            return;
        }
        let root = self.archive_dir.clone();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    let mut by_key: HashMap<String, Vec<crate::archive::Archived>> = HashMap::new();
                    for a in crate::archive::list(&root) {
                        for key in keys_of(&a.meta.links, &a.meta.title, &a.meta.branch) {
                            by_key.entry(key).or_default().push(a.clone());
                        }
                    }
                    by_key
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.tickets.archived = Rc::new(found);
                cx.notify();
            });
        })
        .detach();
    }

    /// A ticket's row clicked: opened (its description read then), or closed.
    pub(crate) fn toggle_ticket(&mut self, key: &str, integration: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.tickets.marked = false;
        if self.tickets.open.as_deref() == Some(key) {
            self.tickets.open = None;
            return cx.notify();
        }
        self.tickets.open = Some(key.to_string());
        cx.notify();
        self.read_ticket_body(key, integration, window, cx);
    }

    /// An opened ticket's description, read once while it is listed.
    fn read_ticket_body(&mut self, key: &str, integration: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Read once; one that failed, again.
        match self.tickets.bodies.get(key) {
            Some(Ok(_)) => return,
            Some(Err(_)) => {
                self.tickets.bodies.remove(key);
            }
            None => {}
        }
        let Some(integration) = self.ticket_reader(key, integration) else { return };
        let read = self.read_ticket(integration, key.to_string(), window, cx);
        let key = key.to_string();
        cx.spawn(async move |this, cx| {
            let body = read.await;
            let _ = this.update(cx, |w, cx| {
                w.tickets.bodies.insert(key, body.map_err(|e| e.to_string()));
                cx.notify();
            });
        })
        .detach();
    }

    /// The projects a ticket's session may go to: those whose integration
    /// owns its prefix (all of them when none does), the one of its latest
    /// session first, else the one chosen in its row.
    pub(crate) fn ticket_projects(&self, key: &str) -> Vec<usize> {
        let mut owners: Vec<usize> = (0..self.projects.len())
            .filter(|&pi| !self.projects[pi].chats && crate::integrations::tickets::owner(key, &crate::integrations::of_resolved(&self.projects[pi].resolved)).is_some())
            .collect();
        if owners.is_empty() {
            owners = (0..self.projects.len()).filter(|&pi| !self.projects[pi].chats).collect();
        }
        let first = self.ticket_project(key);
        if let Some(at) = first.and_then(|pi| owners.iter().position(|&o| o == pi)) {
            let pi = owners.remove(at);
            owners.insert(0, pi);
        }
        owners
    }

    /// A ticket's project: chosen in its row, else its latest session's.
    pub(crate) fn ticket_project(&self, key: &str) -> Option<usize> {
        if let Some(pi) = self.tickets.project_for.get(key).and_then(|path| self.project_at(path)) {
            return Some(pi);
        }
        let live = self.latest_session(key).map(|(pi, _)| pi);
        live.or_else(|| self.tickets.archived.get(key).and_then(|all| all.iter().max_by_key(|a| a.meta.archived)).and_then(|a| self.project_at(&a.meta.project)))
    }

    /// The task a session is of, and its project.
    pub(crate) fn session_task(&self, session: &Session) -> Option<(usize, &super::TaskEntry)> {
        self.find(session.path()).map(|(pi, ti)| (pi, &self.projects[pi].tasks[ti]))
    }

    /// The task of a ticket's session last active, and its project.
    fn latest_session(&self, key: &str) -> Option<(usize, PathBuf)> {
        let index = self.ticket_sessions();
        index.sessions.get(key).into_iter().flatten().filter_map(|s| self.session_task(s)).max_by_key(|(_, t)| t.last_active).map(|(pi, t)| (pi, t.path.clone()))
    }

    /// Opens a ticket's page where its project's links open: in a tab, in
    /// the task of its session last active, else in its project's main
    /// thread (as Insights is); else in the system's browser.
    pub(crate) fn open_ticket_page(&mut self, key: &str, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, path)) = self.latest_session(key) {
            return self.open_link(&path, url, window, cx);
        }
        let Some(pi) = self.ticket_projects(key).first().copied() else { return cx.open_url(url) };
        let root = self.projects[pi].path.clone();
        if !crate::browser::opens_in_tab(&root, url) {
            return cx.open_url(url);
        }
        if !self.projects[pi].tasks.iter().any(|t| t.main) {
            self.open_main(pi, window, cx);
        }
        self.open_link(&root, url, window, cx);
    }

    /// A new task for a ticket in a project: its dialog with the key, which
    /// reads the ticket for its title and prompt (as `ideae ticket KEY`).
    pub(crate) fn ticket_task(&mut self, key: &str, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_ticket_project(key, pi);
        self.new_task_dialog_with(pi, Some((key.to_string(), String::new())), window, cx);
    }

    /// A question about a ticket, beside a project's main thread: named
    /// `KEY title`, its prompt starting with the ticket.
    pub(crate) fn ticket_question(&mut self, key: &str, title: &str, url: &str, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_ticket_project(key, pi);
        let named = if title.is_empty() { key.to_string() } else { format!("{key} {title}") };
        let start = format!("About the ticket {key}{}: {title}\n\n", if url.is_empty() { String::new() } else { format!(" ({url})") });
        self.ask_question_dialog_about(pi, Some((named, start)), window, cx);
    }

    /// Review… of a ticket's request, found by its key.
    pub(crate) fn ticket_review(&mut self, key: &str, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_ticket_project(key, pi);
        self.review_dialog_with(pi, Some(key.to_string()), window, cx);
    }

    fn remember_ticket_project(&mut self, key: &str, pi: usize) {
        if let Some(p) = self.projects.get(pi) {
            self.tickets.project_for.insert(key.to_string(), p.path.clone());
        }
    }

    /// A task's ticket shown in Tickets: opened there, marked, its list unfolded.
    pub(crate) fn show_ticket_of(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let key = key.to_uppercase();
        if !self.tickets.shown {
            self.show_tickets(true, window, cx);
        }
        self.tickets.marked = true;
        self.tickets.open = Some(key.clone());
        self.tickets.unfolded.insert(key.clone());
        // Unfolded in yours and in the search's, whichever is shown.
        let starred = self.is_starred(&key);
        let working = !starred && self.working_tickets(cx).iter().any(|(k, _)| *k == key);
        let holding: Vec<String> = self
            .ticket_lists()
            .into_iter()
            .filter(|list| self.tickets.read.get(&(list.integration.clone(), list.asks())).and_then(|l| l.found.as_ref().ok()).is_some_and(|f| f.tickets.iter().any(|t| t.key == key)))
            .map(|list| list.name)
            .collect();
        for folds in [&mut self.tickets.folds, &mut self.tickets.searched] {
            folds.lists.retain(|name| !holding.contains(name));
            folds.starred &= !starred;
            folds.working &= !working;
        }
        self.save_later(cx);
        if let Some((_, integration)) = self.ticket_read(&key) {
            self.read_ticket_body(&key, &integration, window, cx);
        }
        cx.notify();
    }

    /// Whether Tickets holds a ticket: your lists, Starred or With sessions read it (and Tickets is offered).
    pub(crate) fn in_tickets(&self, key: &str) -> bool {
        self.tickets_offered() && self.tickets.ticket(&upper(key)).is_some()
    }

    /// The ticket Tickets puts a task under when the task keeps no link of its own (a key its title starts with, one
    /// in its branch): its mark in Sessions, so the two say the same. Nothing is kept: its links stay as they are.
    pub(crate) fn found_ticket(&self, task: &super::TaskEntry) -> Option<(crate::state::TaskLink, String)> {
        if task.ticket().is_some() || !self.tickets_offered() {
            return None;
        }
        let index = self.ticket_sessions();
        let (key, (listed, integration)) = index.keys.get(&task.path)?.iter().find_map(|key| self.tickets.ticket(key).map(|t| (key, t)))?;
        let link = crate::state::TaskLink { what: "ticket".into(), key: key.clone(), integration: integration.to_string(), title: listed.title.clone(), status: listed.status.clone(), ..Default::default() };
        Some((link, key.clone()))
    }

    /// A ticket's title as your lists, Starred or With sessions last read it.
    pub(crate) fn listed_title(&self, key: &str) -> Option<&str> {
        self.tickets.ticket(&upper(key)).map(|(t, _)| t.title.as_str())
    }

    pub(crate) fn tickets_reading(&self) -> bool {
        self.tickets.reading > 0
    }
}

/// The Jira that reads a ticket's key: one owning its prefix with a token, else one at an owner's address with
/// a token (a team's file may name the prefixes, your Settings give the token), else, owned by none, the only
/// Jira with a token.
pub(crate) fn reader_of<'a>(jira: &'a [Integration], key: &str) -> Option<&'a Integration> {
    let prefix = key.split_once('-')?.0;
    let owners: Vec<&Integration> = jira.iter().filter(|i| i.owns(prefix)).collect();
    owners.iter().copied().find(|i| i.connected).or_else(|| jira.iter().find(|i| i.connected && owners.iter().any(|o| o.base == i.base))).or_else(|| {
        let mut connected = jira.iter().filter(|i| i.connected);
        match (owners.is_empty(), connected.next(), connected.next()) {
            (true, Some(only), None) => Some(only),
            _ => None,
        }
    })
}

/// Settings saved from their window, made of what they were at its opening (`opened`): what the sidebar changed of
/// Tickets' own meanwhile (`now`) is kept, the stars and With sessions (not in that window), the lists unless
/// changed there.
pub(crate) fn keep_tickets_settings(opened: &crate::state::Settings, now: crate::state::Settings, saved: &mut crate::state::Settings) {
    saved.starred_tickets = now.starred_tickets;
    saved.tickets_working = now.tickets_working;
    if saved.ticket_lists == opened.ticket_lists {
        (saved.ticket_lists, saved.default_ticket_list) = (now.ticket_lists, now.default_ticket_list);
    }
}

/// Whether a ticket is starred.
pub(crate) fn is_starred(key: &str) -> bool {
    crate::state::with_settings(|s| s.starred_tickets.iter().any(|t| t.key.eq_ignore_ascii_case(key)))
}

/// With sessions' order: the keys at work, each with when it last did, those starred left to Starred, the
/// latest first.
pub(crate) fn working_order(mut at_work: Vec<(String, u64)>, starred: &[String]) -> Vec<String> {
    at_work.retain(|(key, _)| !starred.contains(key));
    at_work.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    at_work.into_iter().map(|(key, _)| key).collect()
}

/// Starred and With sessions: tickets kept by you above your lists, and those you have a session at work on.
impl Workspace {
    /// The keys starred, the latest first.
    pub(crate) fn starred_keys(&self) -> Vec<String> {
        crate::state::with_settings(|s| s.starred_tickets.iter().map(|t| t.key.clone()).collect())
    }

    pub(crate) fn is_starred(&self, key: &str) -> bool {
        is_starred(key)
    }

    /// A ticket starred, first in Starred, or unstarred: in Settings at once, read when no list holds it.
    /// `integration`: the one it was read with, if it was.
    pub(crate) fn star_ticket(&mut self, key: &str, integration: &str, window: &mut Window, cx: &mut Context<Self>) {
        let key = key.to_uppercase();
        let mut starred = false;
        self.set_tickets_setting(cx, |s| {
            let had = s.starred_tickets.len();
            s.starred_tickets.retain(|t| t.key != key);
            if s.starred_tickets.len() == had {
                s.starred_tickets.insert(0, crate::state::StarredTicket { key, integration: integration.to_string() });
                starred = true;
            }
        });
        // Starred where it is seen: unfolded.
        if starred {
            self.change_ticket_folds(cx, |folds| folds.starred = false);
        }
        self.read_missing_tickets(false, window, cx);
    }

    /// When a session last did something, while it is at work: a task open or its agent busy (neither paused
    /// nor archived), a question open with its agent awake.
    fn session_at_work(&self, session: &Session, cx: &App) -> Option<u64> {
        let (_, t) = self.session_task(session)?;
        match session {
            Session::Task(_) => (!t.paused()).then_some(t.last_active),
            Session::Question(_, id) => {
                let q = t.questions.iter().find(|q| q.id == *id && q.closed == 0)?;
                t.live.view.as_ref().is_some_and(|v| !v.read(cx).question_asleep(*id)).then_some(q.active.max(q.created))
            }
        }
    }

    /// With sessions: the tickets of Jira you have a session at work on, none starred, the one worked on last
    /// first; each with those sessions, the latest first.
    pub(crate) fn working_tickets(&self, cx: &App) -> Vec<(String, Vec<Session>)> {
        if !crate::state::with_settings(|s| s.tickets_working) {
            return Vec::new();
        }
        let index = self.ticket_sessions();
        let jira = self.list_integrations();
        let mut sessions: HashMap<String, Vec<(u64, Session)>> = HashMap::new();
        for (key, all) in &index.sessions {
            if reader_of(&jira, key).is_none() {
                continue;
            }
            let mut at: Vec<(u64, Session)> = all.iter().filter_map(|s| self.session_at_work(s, cx).map(|when| (when, s.clone()))).collect();
            if !at.is_empty() {
                at.sort_by(|a, b| b.0.cmp(&a.0));
                sessions.insert(key.clone(), at);
            }
        }
        let latest = sessions.iter().map(|(key, at)| (key.clone(), at[0].0)).collect();
        working_order(latest, &self.starred_keys())
            .into_iter()
            .filter_map(|key| sessions.remove(&key).map(|at| (key, at.into_iter().map(|(_, s)| s).collect())))
            .collect()
    }

    /// The Jira a ticket is read with: the one given, else the one that can read its key.
    pub(crate) fn ticket_reader(&self, key: &str, integration: &str) -> Option<Integration> {
        let jira = self.list_integrations();
        jira.iter().find(|i| i.id == integration && i.connected).or_else(|| reader_of(&jira, key)).cloned()
    }

    /// A ticket's page in its Jira.
    pub(crate) fn ticket_url(&self, key: &str, integration: &str) -> Option<String> {
        let jira = self.list_integrations();
        jira.iter().find(|i| i.id == integration).or_else(|| reader_of(&jira, key)).and_then(|i| i.tracker()).map(|t| t.url_for(key))
    }

    /// A ticket's page opened where its project's links open (its row's menu).
    pub(crate) fn open_ticket_page_of(&mut self, key: &str, integration: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = self.ticket_url(key, integration) {
            self.open_ticket_page(key, &url, window, cx);
        }
    }

    /// A ticket as last read, with the Jira read: by a list of yours, else by its key.
    pub(crate) fn ticket_read(&self, key: &str) -> Option<(Listed, String)> {
        self.tickets.ticket(key).map(|(t, i)| (t.clone(), i.to_string()))
    }

    /// What a session's task knows of a ticket till Jira is asked: its title and status by its link.
    pub(crate) fn ticket_known(&self, key: &str) -> Listed {
        let link = self.ticket_sessions().sessions.get(key).into_iter().flatten().filter_map(|s| self.session_task(s)).find_map(|(_, t)| t.links.iter().find(|l| l.is_ticket() && l.key.eq_ignore_ascii_case(key)).cloned());
        Listed { key: key.to_string(), title: link.as_ref().map(|l| l.title.clone()).unwrap_or_default(), status: link.map(|l| l.status).unwrap_or_default(), ..Default::default() }.searchable()
    }

    /// With active sessions shown above your lists, or not (Tickets' ⋯): in Settings at once, its tickets read.
    pub(crate) fn show_working_tickets(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.set_tickets_setting(cx, |s| s.tickets_working = on);
        self.read_missing_tickets(false, window, cx);
    }

    /// A ticket's sessions shown under it, or folded into the button on its row.
    pub(crate) fn toggle_sessions(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.tickets.unfolded.remove(key) {
            self.tickets.unfolded.insert(key.to_string());
        }
        cx.notify();
    }

    /// What came of a key asked of its tracker by itself, if it was.
    pub(crate) fn ticket_asked(&self, key: &str) -> Option<Asked> {
        self.tickets.asked.get(key).copied()
    }

    /// Starred's, With sessions' and the search's tickets none of your lists holds, read by their keys: a
    /// query a Jira. `again`: all of them (the lists read again); else those not asked yet.
    pub(crate) fn read_missing_tickets(&mut self, again: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tickets_offered() {
            return;
        }
        let mut wanted: Vec<(String, String)> = crate::state::with_settings(|s| s.starred_tickets.iter().map(|t| (t.key.clone(), t.integration.clone())).collect());
        wanted.extend(self.working_tickets(cx).into_iter().map(|(key, _)| (key, String::new())));
        wanted.extend(self.tickets.looked_up.clone().map(|key| (key, String::new())));
        if again {
            self.tickets.asked.retain(|_, asked| *asked == Asked::Reading);
            let keep: HashSet<&str> = wanted.iter().map(|(key, _)| key.as_str()).collect();
            self.tickets.keyed.retain(|key, _| keep.contains(key.as_str()));
        }
        // Read again with the lists (what was read stays till the answer); each tick, nothing to ask, nothing more done.
        wanted.retain(|(key, _)| !self.tickets.asked.contains_key(key) && (again || !self.tickets.keyed.contains_key(key)) && !self.tickets.by_key.contains_key(key));
        if wanted.is_empty() {
            return;
        }
        let jira = self.list_integrations();
        let mut asks: HashMap<String, (Integration, Vec<String>)> = HashMap::new();
        for (key, chosen) in wanted {
            if asks.values().any(|(_, keys)| keys.contains(&key)) {
                continue;
            }
            let Some(integration) = jira.iter().find(|i| i.id == chosen && i.connected).or_else(|| reader_of(&jira, &key)) else { continue };
            if self.may_ask(integration).is_err() {
                continue;
            }
            let (_, keys) = asks.entry(integration.id.clone()).or_insert_with(|| (integration.clone(), Vec::new()));
            if keys.len() < crate::integrations::search::MOST {
                keys.push(key);
            }
        }
        for (_, (integration, keys)) in asks {
            self.tickets.asked.extend(keys.iter().map(|key| (key.clone(), Asked::Reading)));
            let asked = keys.clone();
            let found = crate::integrations::secret_store::with_token(&integration, cx, move |i, token| crate::integrations::search::by_keys(i, &asked, token));
            cx.spawn_in(window, async move |this, cx| {
                let found = found.await;
                let _ = this.update_in(cx, |w, window, cx| {
                    w.tracker_answered(&integration, found.as_ref().err(), window, cx);
                    for key in &keys {
                        w.tickets.asked.remove(key);
                    }
                    match found {
                        Ok(found) => {
                            w.tickets.asked.extend(keys.iter().filter(|key| !found.iter().any(|t| &t.key == *key)).map(|key| (key.clone(), Asked::Unknown)));
                            for t in found.into_iter().filter(|t| keys.contains(&t.key)) {
                                w.tickets.keyed.insert(t.key.clone(), (t, integration.id.clone()));
                            }
                        }
                        Err(_) => w.tickets.asked.extend(keys.iter().map(|key| (key.clone(), Asked::Failed))),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The key a search is (`DEV-123`, or its ticket's link), when nothing in Tickets holds it: one to look up.
    pub(crate) fn key_searched(&self, query: &str, cx: &App) -> Option<String> {
        let query = query.trim();
        let key = if query.contains("://") {
            crate::integrations::tickets::ticket_of_url(query, &self.list_integrations())?.ticket.key
        } else {
            let upper = query.to_uppercase();
            crate::integrations::tickets::key_at_start(&upper).filter(|key| key.len() == upper.len())?.to_string()
        };
        let shown = self.tickets.by_key.contains_key(&key) || self.is_starred(&key) || self.working_tickets(cx).iter().any(|(k, _)| *k == key);
        (!shown).then_some(key)
    }

    /// A ticket the search named, asked of Jira and shown under it.
    pub(crate) fn look_up_ticket(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.tickets.looked_up = Some(key.to_string());
        if self.tickets.asked.get(key) != Some(&Asked::Reading) {
            self.tickets.asked.remove(key);
        }
        self.read_missing_tickets(false, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{keep_tickets_settings, keys_of, moved};
    use crate::state::{Settings, TaskLink, TicketList};

    /// Settings saved from their window keep what the sidebar changed while it was open: a star, With sessions,
    /// a list added; a list changed in the window is the window's.
    #[test]
    fn settings_saved_keep_what_the_sidebar_changed() {
        let list = |name: &str| TicketList { name: name.into(), integration: "acme".into(), query: "assignee = currentUser()".into(), ..Default::default() };
        let opened = Settings { ticket_lists: vec![list("Mine")], ..Default::default() };
        let mut now = opened.clone();
        now.starred_tickets.push(crate::state::StarredTicket { key: "DEV-1".into(), integration: "acme".into() });
        now.tickets_working = true;
        now.ticket_lists.push(list("Review"));
        let mut saved = Settings { hump_words: !opened.hump_words, ..opened.clone() };
        keep_tickets_settings(&opened, now.clone(), &mut saved);
        assert_eq!((saved.starred_tickets.len(), saved.tickets_working, saved.ticket_lists.len()), (1, true, 2), "the sidebar's, kept");
        assert_ne!(saved.hump_words, opened.hump_words, "the window's own change stays");
        let mut saved = Settings { ticket_lists: vec![list("Edited")], ..opened.clone() };
        keep_tickets_settings(&opened, now, &mut saved);
        assert_eq!(saved.ticket_lists.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Edited"], "lists changed in the window: the window's");
    }

    #[test]
    fn with_sessions_leaves_the_starred_to_starred() {
        let at = |k: &str, when: u64| (k.to_string(), when);
        let order = super::working_order(vec![at("DEV-1", 10), at("DEV-2", 30), at("DEV-3", 20)], &["DEV-2".to_string()]);
        assert_eq!(order, ["DEV-3", "DEV-1"], "the latest first, the starred one not twice");
    }

    #[test]
    fn a_key_is_read_by_the_jira_that_can() {
        use crate::integrations::{Integration, Kind};
        let jira = |id: &str, base: &str, keys: &[&str], connected: bool| Integration {
            id: id.into(),
            kind: Kind::Jira,
            name: id.into(),
            base: base.into(),
            keys: keys.iter().map(|k| k.to_string()).collect(),
            from: crate::layers::Layer::Global,
            account: String::new(),
            connected,
            agent_read: false,
        };
        let id = |i: Option<&Integration>| i.map(|i| i.id.clone());
        // A team's file names the prefix, your Settings hold the token for the same address.
        let both = [jira("team", "https://acme.example.com", &["DEV"], false), jira("mine", "https://acme.example.com", &[], true)];
        assert_eq!(id(super::reader_of(&both, "DEV-1")), Some("mine".into()));
        assert_eq!(id(super::reader_of(&both, "OPS-1")), Some("mine".into()), "owned by none: the only one with a token");
        let other = [jira("team", "https://acme.example.com", &["DEV"], false), jira("else", "https://else.example.com", &[], true)];
        assert_eq!(id(super::reader_of(&other, "DEV-1")), None, "its Jira has no token: not another's");
        assert_eq!(id(super::reader_of(&other, "DEV")), None, "not a key");
    }

    #[test]
    fn a_list_moves_before_the_one_it_is_dropped_on() {
        let order = |from, to| {
            let mut v = vec!['a', 'b', 'c', 'd'];
            let changed = moved(&mut v, from, to);
            (v.into_iter().collect::<String>(), changed)
        };
        assert_eq!(order(3, 0), ("dabc".into(), true), "the last onto the first");
        assert_eq!(order(0, 2), ("bacd".into(), true), "down, before the third");
        assert_eq!(order(1, 4), ("acdb".into(), true), "below the last: last");
        assert_eq!(order(1, 1), ("abcd".into(), false), "onto itself");
        assert_eq!(order(1, 2), ("abcd".into(), false), "before the one after it: where it is");
        assert_eq!(order(4, 0), ("abcd".into(), false), "none such");
        assert_eq!(order(0, 5), ("abcd".into(), false));
    }

    #[test]
    fn a_jira_brings_its_list_once() {
        let mine = TicketList { name: "Mine".into(), integration: "acme".into(), query: "assignee = currentUser()".into(), ..Default::default() };
        let mut settings = Settings { ticket_lists: vec![mine.clone()], ..Default::default() };
        assert!(!TicketList::seed(&mut settings, None), "no Jira yet: it waits");
        assert!(settings.default_ticket_list);
        assert!(TicketList::seed(&mut settings, Some("acme")));
        assert_eq!(settings.ticket_lists.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Assigned to me", "Mine"], "first, a list as yours are");
        settings.ticket_lists.remove(0);
        assert!(!TicketList::seed(&mut settings, Some("acme")), "removed, it does not come back");
        assert_eq!(settings.ticket_lists, [mine.clone()]);
        let same = TicketList { name: "Open".into(), query: TicketList::default_for("acme").query.split_whitespace().collect::<Vec<_>>().join(" "), ..TicketList::default_for("acme") };
        let mut settings = Settings { ticket_lists: vec![mine, same], ..Default::default() };
        assert!(TicketList::seed(&mut settings, Some("acme")));
        assert_eq!(settings.ticket_lists.len(), 2, "one of yours asks the same: not twice");
    }

    #[test]
    fn a_task_is_found_by_its_ticket_s_key() {
        let link = TaskLink { what: "ticket".into(), key: "OPS-7".into(), ..Default::default() };
        assert_eq!(keys_of(&[link], "DEV-1 Fix the login", "DEV-2_fix-login"), ["OPS-7", "DEV-1", "DEV-2"]);
        assert_eq!(keys_of(&[], "Fix DEV-1 later", "main"), Vec::<String>::new(), "a key in its title counts at its start alone");
        assert_eq!(keys_of(&[TaskLink { what: "pr".into(), key: "#4".into(), ..Default::default() }], "DEV-1 x", "DEV-1-x"), ["DEV-1"], "a request is no ticket; each key once");
    }
}
