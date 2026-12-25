//! A task's tabs: their kinds, which is in front, closing them (one, many, those of a pane) and opening
//! closed ones again, dragging them.

use super::*;

impl TaskView {
    pub(super) fn ix_of(&self, id: usize) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn tabs_state(&self) -> TabsState {
        let focused = self.focused_ix();
        let front = focused.map(|ix| &self.tabs[ix]);
        let agent = |t: &TabItem| t.agent == Some(Who::Main);
        // The terminal Shell goes to: another one in front is not it.
        let shell = self.tabs.iter().position(|t| t.agent.is_none() && matches!(t.kind, TabKind::Terminal(_)));
        TabsState {
            closable: front.is_some_and(|t| !agent(t)),
            file: front.is_some_and(|t| matches!(t.kind, TabKind::File(_))),
            back: self.can_navigate(true),
            forward: self.can_navigate(false),
            reopen: !self.closed.is_empty(),
            front: front.and_then(|t| match &t.kind {
                TabKind::Terminal(_) if agent(t) => Some(FrontTab::Agent),
                TabKind::Changes => Some(FrontTab::Changes),
                TabKind::History => Some(FrontTab::History),
                TabKind::Terminal(_) if focused == shell => Some(FrontTab::Shell),
                _ => None,
            }),
            panels: strip::PANES.map(|pane| self.zoomed.is_none() && self.panel_shown(pane)),
        }
    }

    /// The tab in the pane that has focus.
    pub(super) fn focused_ix(&self) -> Option<usize> {
        self.shown_in(self.current).and_then(|id| self.ix_of(id))
    }

    /// Shows tab `ix` in its own pane and focuses that pane.
    pub(super) fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        if let (TabKind::Asleep, Some(Who::Question(n))) = (&self.tabs[ix].kind, self.tabs[ix].agent) {
            return self.show_question(n, window, cx);
        }
        if let (Some(Who::Question(n)), true) = (self.tabs[ix].agent, self.visible) {
            cx.emit(TaskEvent::Asked(Asked::Seen(n)));
        }
        if self.focused_ix() != Some(ix) {
            self.record_nav(cx);
            self.note_recent(cx);
        }
        self.tabs[ix].used = use_tick();
        let tab = &self.tabs[ix];
        if matches!(tab.kind, TabKind::File(_)) {
            self.structure_panel.structure_file = Some(tab.id);
        }
        self.active[tab.pane.ix()] = Some(tab.id);
        self.current = tab.pane;
        self.front_changed(window, cx);
        self.autosave_unfocused(cx);
        self.sync_visibility(cx);
        self.show_diff_if_seen(cx);
        self.focus_active(window, cx);
        self.note_recent(cx);
        // After those who hold an index of these tabs.
        cx.defer_in(window, |t, window, cx| t.close_children_over(window, cx));
        cx.notify();
    }

    pub(super) fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.tabs.get(ix).map_or(Pane::MAIN, |t| t.pane);
        self.close_tab_in(ix, from, window, cx)
    }

    /// Closed from `from`'s row: Air's views of the task shown in another pane than theirs go back to the left pane
    /// when closed there, and close when closed from where they stand.
    pub(super) fn close_tab_in(&mut self, ix: usize, from: Pane, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.get(ix).is_some_and(|t| goes_home(t) && from != self.views_pane()) {
            let id = self.tabs[ix].id;
            return self.send_home(&[id], window, cx);
        }
        match self.tabs.get(ix).map(|t| &t.kind) {
            Some(TabKind::File(file)) if file.read(cx).unsaved(cx) => {
                let title = self.tabs[ix].title.clone();
                let description = match (file.read(cx).sql_holds(cx), file.read(cx).dirty) {
                    (true, true) => "The unsaved edits will be lost, and so will its uncommitted transaction or cell changes not applied.",
                    (true, false) => "Its uncommitted transaction or cell changes not applied will be lost.",
                    _ => "The unsaved edits will be lost.",
                };
                let task = cx.weak_entity();
                let file_id = file.entity_id();
                crate::dialogs::confirm(window, cx, task, crate::dialogs::Ask::new(format!("Discard changes to {title}?"), "Discard", crate::dialogs::Danger::GoneForGood).told(description), move |t, window, cx| {
                    if let Some(ix) = t.tabs.iter().position(|tab| matches!(&tab.kind, TabKind::File(f) if f.entity_id() == file_id)) {
                        t.remember_closed(ix, cx);
                        t.remove_tab(ix, window, cx);
                    }
                });
            }
            Some(TabKind::Versions(_) | TabKind::ServerLog(_) | TabKind::Resources(_) | TabKind::Insights(_) | TabKind::Child(_)) => self.remove_tab(ix, window, cx),
            Some(TabKind::File(_) | TabKind::Browser(_) | TabKind::Binary(_) | TabKind::Diff(_) | TabKind::Changes | TabKind::History) => {
                self.remember_closed(ix, cx);
                self.remove_tab(ix, window, cx)
            }
            Some(TabKind::Asleep) => {
                if matches!(self.tabs[ix].agent, Some(Who::Question(_))) {
                    self.remove_tab(ix, window, cx);
                }
            }
            Some(TabKind::Terminal(_) | TabKind::Chat(_)) if self.tabs[ix].agent.is_some() => {
                if let Some(Who::Question(n)) = self.tabs[ix].agent {
                    self.hide_question(n, window, cx);
                }
            }
            Some(TabKind::Chat(_)) => {}
            Some(TabKind::Terminal(view)) => {
                let state = view.read(cx).state.clone();
                if !state.read(cx).needs_confirm_close() {
                    TermView::end(&view, cx);
                    self.remove_tab(ix, window, cx);
                    return;
                }
                // Something other than the shell runs there (claude, a server…).
                let program = state
                    .read(cx)
                    .foreground()
                    .map(|p| format!("`{}`", p.name()))
                    .unwrap_or_else(|| "a program".into());
                let title = self.tabs[ix].title.clone();
                let task = cx.weak_entity();
                let view_id = view.entity_id();
                let view = view.clone();
                let ask = crate::dialogs::Ask::new(format!("Close \"{title}\"?"), "Close", crate::dialogs::Danger::No).told(format!("It is still running {program}, which will be stopped."));
                crate::dialogs::confirm(window, cx, task, ask, move |t, window, cx| {
                    TermView::end(&view, cx);
                    if let Some(ix) = t.tabs.iter().position(|tab| matches!(&tab.kind, TabKind::Terminal(v) if v.entity_id() == view_id)) {
                        t.remove_tab(ix, window, cx);
                    }
                });
            }
            _ => {}
        }
    }

    pub(super) fn remember_closed(&mut self, ix: usize, cx: &App) {
        let Some(tab) = self.tabs.get(ix) else { return };
        let (path, line, col) = match &tab.kind {
            TabKind::File(f) => {
                let f = f.read(cx);
                (f.path.clone(), f.cursor_line, f.cursor_col)
            }
            TabKind::Binary(b) => (b.read(cx).path.clone(), 0, 0),
            _ => return,
        };
        self.closed.retain(|c| c.path != path);
        self.closed.push(ClosedTab { path, line, col, pane: tab.pane });
        if self.closed.len() > 30 {
            self.closed.remove(0);
        }
    }

    /// The last closed tab whose file is still there; those gone are dropped.
    pub fn reopen_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = self.closed.iter().map(|c| c.path.clone()).collect();
        let looked = cx.background_spawn(async move {
            let there: HashSet<PathBuf> = paths.iter().filter(|p| p.is_file()).cloned().collect();
            (paths.into_iter().collect::<HashSet<_>>(), there)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (asked, there) = looked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Those found gone go; one closed while they were looked for stays.
                this.closed.retain(|c| !asked.contains(&c.path) || there.contains(&c.path));
                let Some(at) = this.closed.iter().rposition(|c| there.contains(&c.path)) else { return };
                let closed = this.closed.remove(at);
                this.current = if this.has(closed.pane) { closed.pane } else { this.current };
                this.open_file_as(closed.path, closed.line, closed.col, OpenAs::Kept, window, cx);
            });
        })
        .detach();
    }

    pub fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.focused_ix() {
            self.close_tab(ix, window, cx);
        }
    }

    /// The tabs `which` picks in a pane that [`closed_in_bulk`] allows; the task's own views among them (Air), unless
    /// pinned, go back to the left pane.
    pub(super) fn close_many(&mut self, pane: Pane, which: impl Fn(usize, &TabItem) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        let home = self.sent_home_together(pane, &which);
        let ids: Vec<usize> = self.closed_together(pane, which, cx);
        for id in ids {
            if let Some(ix) = self.ix_of(id) {
                self.remember_closed(ix, cx);
                self.remove_tab(ix, window, cx);
            }
        }
        if !home.is_empty() {
            self.send_home(&home, window, cx);
        }
    }

    /// The ids of the views of the task [`Self::close_many`] would send back to the left pane.
    pub(super) fn sent_home_together(&self, pane: Pane, which: impl Fn(usize, &TabItem) -> bool) -> Vec<usize> {
        if pane == self.views_pane() {
            return Vec::new();
        }
        self.tabs.iter().enumerate().filter(|(ix, t)| t.pane == pane && which(*ix, t) && !t.pinned && goes_home(t)).map(|(_, t)| t.id).collect()
    }

    /// The ids of the tabs [`Self::close_many`] would close.
    pub(super) fn closed_together(&self, pane: Pane, which: impl Fn(usize, &TabItem) -> bool, cx: &App) -> Vec<usize> {
        self.tabs.iter().enumerate().filter(|(ix, t)| t.pane == pane && which(*ix, t) && closed_in_bulk(t, cx)).map(|(_, t)| t.id).collect()
    }

    pub(super) fn toggle_pin(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.pinned = !tab.pinned;
            tab.preview = false;
            cx.notify();
        }
    }

    pub(super) fn remove_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.take_tab(ix, window, cx);
        crate::procs::trim_memory_later();
    }

    pub(super) fn take_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> TabItem {
        let removed = self.tabs.remove(ix);
        if matches!(removed.kind, TabKind::Changes) {
            self.release_changes(cx);
        }
        // The server keeps every text it was given until told otherwise.
        if let TabKind::File(file) = &removed.kind {
            self.keep_bookmarks(file, cx);
            let f = file.read(cx);
            // A scratch file left empty is nothing to keep; what is on disk decides.
            if f.sql.is_some() && f.editor.read(cx).text().len() == 0 && crate::db::scratch::is_scratch(&f.path) {
                crate::db::scratch::drop_if_empty(f.path.clone());
            }
            if let Some(client) = f.lsp_client.clone() {
                let path = f.path.clone();
                cx.background_spawn(crate::procs::on_thread(move || {
                    let _ = client.did_close(&path);
                }))
                .detach();
            }
        }
        // The pane that showed it moves to its left neighbour in that pane, not
        // onto whatever comes next (a diff the same click would hit).
        let neighbour = self.tabs[..ix.min(self.tabs.len())]
            .iter()
            .rev()
            .chain(self.tabs[ix.min(self.tabs.len())..].iter())
            .find(|t| t.pane == removed.pane)
            .map(|t| t.id);
        if self.active[removed.pane.ix()] == Some(removed.id) {
            self.active[removed.pane.ix()] = neighbour;
        }
        self.normalize();
        self.sync_visibility(cx);
        // The tab that comes to the front may be Changes, with an older diff.
        self.show_diff_if_seen(cx);
        self.front_changed(window, cx);
        self.focus_active(window, cx);
        cx.notify();
        removed
    }

    /// Shows the Changes or History tab, opening it in the pane you are in
    /// when it is not open yet.
    pub(super) fn show_tab(&mut self, pick: impl Fn(&TabKind) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        // A chat's git is out of sight.
        if self.chat {
            return;
        }
        let ix = match self.tabs.iter().position(|t| pick(&t.kind)) {
            Some(ix) => ix,
            None => {
                let (title, kind) = if pick(&TabKind::Changes) {
                    ("Changes", TabKind::Changes)
                } else if pick(&TabKind::History) {
                    ("History", TabKind::History)
                } else {
                    return;
                };
                let mut tab = TabItem::new(title, kind);
                tab.pane = self.current;
                self.tabs.push(tab);
                self.tabs.len() - 1
            }
        };
        self.activate(ix, window, cx);
    }
}

pub(super) enum TabKind {
    Terminal(Entity<TermView>),
    /// The place of an agent that is not running (`TabItem::agent`): opened,
    /// a question's goes on; the task's own waits to be started.
    Asleep,
    /// An agent that speaks ACP: its conversation and a prompt.
    Chat(Entity<ChatView>),
    Changes,
    History,
    File(Entity<FileView>),
    Browser(Entity<crate::browser::BrowserView>),
    /// A file that cannot be shown as text: binary, or unreadable.
    Binary(Entity<BinaryView>),
    /// The worktree against a commit, a branch or a stash: not kept over a restart.
    Diff(Entity<DiffTab>),
    /// A file's versions, each with what it changed: not kept over a restart.
    Versions(Entity<versions::VersionsView>),
    /// A language server's log: not kept over a restart.
    ServerLog(Entity<server_log::ServerLogView>),
    Resources(Entity<resources::ResourcesView>),
    /// A project's Insights, in its main checkout: not kept over a restart.
    Insights(Entity<insights::InsightsView>),
    /// A subagent's transcript, read: not kept over a restart.
    Child(Entity<child::ChildView>),
    /// The task's shell, started when the task is first seen: a run of many
    /// tasks starts no shell (and what its rc runs) for those not looked at.
    ShellLater,
}

/// What the menu bar's tab items have to act on.
pub struct TabsState {
    pub closable: bool,
    pub file: bool,
    pub back: bool,
    pub forward: bool,
    pub reopen: bool,
    pub front: Option<FrontTab>,
    /// The side panels in view, by their place in the order of their keys:
    /// none in focus mode, or of a narrow window's hidden side.
    pub panels: [bool; 8],
}

/// The tabs the menu bar names, when one is in front.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum FrontTab {
    Agent,
    Changes,
    History,
    Shell,
}

/// What is being dragged, set when the drag starts. Pane dividers drag too
/// (gpui's drag-and-drop does not say what is dragged), and those must not
/// show the drop zones.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Drag {
    None,
    Tab,
    Files,
}

pub(super) static DRAG: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub(super) fn start_drag(drag: Drag) {
    DRAG.store(drag as u8, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn drag_active(cx: &App) -> Drag {
    if !cx.has_active_drag() {
        DRAG.store(0, std::sync::atomic::Ordering::Relaxed);
        return Drag::None;
    }
    match DRAG.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Drag::Tab,
        2 => Drag::Files,
        _ => Drag::None,
    }
}

/// A tab being dragged to the other pane; also its drag preview.
#[derive(Clone)]
pub(super) struct DraggedTab {
    pub(super) tab_id: usize,
    pub(super) title: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        drag_preview(self.title.clone(), cx)
    }
}

pub(super) fn drag_preview(title: SharedString, cx: &App) -> impl IntoElement {
    div()
        .px_3()
        .py_1()
        .text_sm()
        .rounded_md()
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().primary)
        .child(title)
}

pub(super) struct TabItem {
    /// Stable across inserts and removals, unlike the index.
    pub(super) id: usize,
    pub(super) title: SharedString,
    pub(super) kind: TabKind,
    pub(super) pane: Pane,
    /// What the tab's label needs of its view, kept here: the task is not
    /// to be drawn again whenever a terminal or a page draws a frame, as it
    /// would be if drawing it read them. The terminal's or the page's
    /// title, whether the file has unsaved edits, the service it runs.
    pub(super) shown: SharedString,
    pub(super) dirty: bool,
    pub(super) service: Option<String>,
    /// A file opened to look at, not to work in: the next one opened that
    /// way takes its place. Editing it, double-clicking it or moving it to
    /// the other pane keeps it.
    pub(super) preview: bool,
    /// Pinned: left alone by Close others and the like, by the preview tab
    /// and by the limit of file tabs.
    pub(super) pinned: bool,
    /// When it was last brought to the front, for closing the file tabs
    /// left longest when there are more than the limit.
    pub(super) used: u64,
    /// The agent it runs: its terminal or its chat.
    pub(super) agent: Option<Who>,
    /// A database table's rows, not a file as the name would tell.
    pub(super) table: bool,
}

pub(super) fn use_tick() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl TabItem {
    pub(super) fn new(title: impl Into<SharedString>, kind: TabKind) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        Self {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            title: title.into(),
            kind,
            pane: Pane::MAIN,
            shown: SharedString::default(),
            dirty: false,
            service: None,
            preview: false,
            pinned: false,
            used: use_tick(),
            agent: None,
            table: false,
        }
    }
}

pub(super) struct ClosedTab {
    pub(super) path: PathBuf,
    pub(super) line: u32,
    pub(super) col: u32,
    pub(super) pane: Pane,
}

/// A tab's ×, a middle click on it and its Close: every tab but the agent's
/// (a terminal or a chat).
pub(super) fn closable(tab: &TabItem) -> bool {
    !matches!(tab.agent, Some(Who::Main))
}

/// Air: where a view of the task stands at the start of the left pane's row, those open: its agent, Changes,
/// History. None for the rest, the documents after them.
pub(super) fn view_rank(tab: &TabItem) -> Option<u8> {
    match &tab.kind {
        _ if tab.agent == Some(Who::Main) => Some(0),
        TabKind::Changes => Some(1),
        TabKind::History => Some(2),
        _ => None,
    }
}

/// Air: one of the task's own views shown in another pane than the left one, where it stands: closed there, it goes
/// back.
pub(super) fn goes_home(tab: &TabItem) -> bool {
    crate::style::look().tab_heads && tab.pane != Pane::MAIN && view_rank(tab).is_some()
}

/// Close others, to the right and all close without asking: files, pictures,
/// pages and the views that come back with a key (Changes, History). Pinned
/// tabs, files with unsaved edits and terminals stay; so do the task's views
/// where they are drawn apart, first in the left pane (Air), whatever their
/// place in the list: shown in another pane, they go back there ([`goes_home`]).
pub(super) fn closed_in_bulk(tab: &TabItem, cx: &App) -> bool {
    !tab.pinned
        && closable(tab)
        && !(crate::style::look().tab_heads && view_rank(tab).is_some())
        && match &tab.kind {
            TabKind::File(f) => !f.read(cx).must_keep(cx),
            TabKind::Binary(_) | TabKind::Browser(_) | TabKind::Diff(_) | TabKind::Versions(_) | TabKind::ServerLog(_) | TabKind::Resources(_) | TabKind::Insights(_) | TabKind::Child(_) | TabKind::Changes | TabKind::History => true,
            TabKind::Terminal(_) | TabKind::Chat(_) | TabKind::Asleep | TabKind::ShellLater => false,
        }
}

#[cfg(test)]
#[path = "tabs/tests.rs"]
mod closing_tests;
