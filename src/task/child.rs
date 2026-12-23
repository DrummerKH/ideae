//! A subagent's transcript in a tab of its task: what it was asked, what
//! it did and what it reported, as a chat's entries, read as it grows.

use super::*;
use crate::workspace::children::{ChildRow, ChildState};
use ideae_core::children::Reader;

/// How often a transcript that grew lately is read again, and one that did not.
const BUSY: std::time::Duration = std::time::Duration::from_secs(1);
const QUIET: std::time::Duration = std::time::Duration::from_secs(4);

pub struct ChildView {
    pub row: ChildRow,
    chat: Entity<chat::ChatView>,
    /// The model its answers name, when its files did not say.
    model: Option<String>,
    hidden_thinking: bool,
    /// The worktree of the task it is shown in.
    root: PathBuf,
    task: WeakEntity<TaskView>,
    /// Its row is put away: its tab goes too, once it is not looked at.
    over: bool,
    _reading: Task<()>,
}

impl ChildView {
    fn new(row: ChildRow, root: PathBuf, task: WeakEntity<TaskView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let chat = cx.new(|cx| chat::ChatView::reader(format!("child-{}", row.child.id), root.clone(), task.clone(), window, cx));
        let mut this = ChildView { row, chat, model: None, hidden_thinking: false, root, task, over: false, _reading: Task::ready(()) };
        this.read(cx);
        this
    }

    pub fn id(&self) -> &str {
        &self.row.child.id
    }

    /// What its task knows of it now; its transcript read anew when that is first known.
    pub fn update(&mut self, mut row: ChildRow, cx: &mut Context<Self>) {
        let moved = row.child.transcript != self.row.child.transcript;
        // What this tab read is as new as its task's, or newer.
        if !moved && row.spent.values().map(|s| s.output).sum::<u64>() <= self.row.spent.values().map(|s| s.output).sum::<u64>() {
            row.files = std::mem::take(&mut self.row.files);
            row.spent = std::mem::take(&mut self.row.spent);
            row.usd = self.row.usd;
            row.context = self.row.context;
        }
        self.row = row;
        self.over = false;
        if moved {
            self.chat.update(cx, |c, cx| c.read(vec![crate::acp::thread::Op::Reset { thread: Box::default() }], cx));
            self.read(cx);
        }
        cx.notify();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let path = self.row.child.transcript.clone();
        if path.as_os_str().is_empty() {
            return;
        }
        self._reading = cx.spawn(async move |this, cx| {
            let mut reader = Reader::of(&path);
            let mut quiet = 0u32;
            loop {
                let file = path.clone();
                let (back, ops) = cx
                    .background_spawn(async move {
                        // A remote task's through its host.
                        let ops = reader.read_by(&file, |offset| crate::hostfs::read_from(&file, offset)).unwrap_or_default();
                        (reader, ops)
                    })
                    .await;
                reader = back;
                quiet = if ops.is_empty() { quiet.saturating_add(1) } else { 0 };
                let (model, hidden) = (reader.model.clone(), reader.hidden_thinking);
                let (files, spent, usd, context) = (reader.files.clone(), reader.spent.clone(), reader.usd, reader.context);
                let gone = this
                    .update(cx, |this, cx| {
                        if !ops.is_empty() || this.model != model || this.row.usd != usd || this.row.context != context || this.row.spent != spent || this.hidden_thinking != hidden {
                            this.model = model;
                            this.hidden_thinking = hidden;
                            // Read here as it grows: newer than its task's last look.
                            this.row.files = files;
                            this.row.spent = spent;
                            this.row.usd = usd;
                            this.row.context = context;
                            this.chat.update(cx, |c, cx| c.read(ops, cx));
                            cx.notify();
                        }
                    })
                    .is_err();
                if gone {
                    break;
                }
                cx.background_executor().timer(if quiet < 30 { BUSY } else { QUIET }).await;
            }
        });
    }
}

impl Focusable for ChildView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.chat.read(cx).focus_handle(cx)
    }
}

impl Render for ChildView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let row = &self.row;
        let (state, color) = match row.state {
            ChildState::Running if row.child.background => ("At work in the background", theme.primary),
            ChildState::Running => ("At work", theme.primary),
            ChildState::Done => ("Done", theme.success),
            ChildState::Interrupted => ("Ended with its agent", theme.warning),
        };
        let model = self.model.clone().or_else(|| row.child.model.clone());
        let facts: Vec<String> = [row.child.kind.clone().filter(|kind| *kind != row.title()), model, Some(row.took()), row.in_context(), row.cost()].into_iter().flatten().collect();
        let files = row.files.clone();
        let root = self.root.clone();
        let task = self.task.clone();
        let mut notes = Vec::new();
        if self.hidden_thinking {
            notes.push("Its thinking is not kept by the agent: only what it said and did.".to_string());
        }
        match &row.child.worktree {
            Some(worktree) if *worktree == self.root => notes.push("Its own worktree: what it changed is in Changes.".to_string()),
            Some(worktree) => notes.push(format!("It works in its own worktree, {}: listed under the task among the agents' worktrees.", worktree.display())),
            None => {}
        }
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .flex_none()
                    .gap_0p5()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().min_w_0().truncate().font_semibold().child(row.title()))
                            .child(div().flex_none().text_xs().text_color(color).child(state)),
                    )
                    .child(div().text_xs().text_color(muted).child(facts.join(" · ")))
                    .when(!files.is_empty(), |s| {
                        let count = format!("Changed {} file{}:", files.len(), if files.len() == 1 { "" } else { "s" });
                        s.child(
                            h_flex()
                                .flex_wrap()
                                .gap_x_2()
                                .text_xs()
                                .child(div().text_color(muted).child(count))
                                .children(files.into_iter().enumerate().map(|(ix, file)| {
                                    // A remote task's agent names its files there.
                                    let path = crate::hostfs::rekey(&root, PathBuf::from(&file));
                                    let shown = path.strip_prefix(&root).map(|p| p.display().to_string()).unwrap_or(file);
                                    let task = task.clone();
                                    div()
                                        .id(("child-file", ix))
                                        .cursor_pointer()
                                        .text_color(theme.link)
                                        .hover(|s| s.underline())
                                        .child(shown)
                                        .on_click(move |_, window, cx| {
                                            let _ = task.update(cx, |t, cx| t.open_file(path.clone(), 0, window, cx));
                                        })
                                })),
                        )
                        .child(div().text_xs().text_color(muted).child("As its edits tell: a command it ran may have changed others."))
                    })
                    .children(notes.into_iter().map(|n| div().text_xs().text_color(muted).child(n))),
            )
            .child(div().flex_1().min_h_0().child(self.chat.clone()))
    }
}

impl TaskView {
    /// A subagent's transcript in a tab: brought to the front, made when there is none.
    pub fn open_child(&mut self, row: ChildRow, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Child(view) if view.read(cx).id() == row.child.id));
        if let Some(ix) = found {
            if let TabKind::Child(view) = &self.tabs[ix].kind {
                view.update(cx, |v, cx| v.update(row, cx));
            }
            self.activate(ix, window, cx);
            return;
        }
        let label = ideae_core::text::ellipsized(&row.title(), 40).into_owned();
        let (root, task) = (self.root.clone(), cx.weak_entity());
        let view = cx.new(|cx| ChildView::new(row, root, task, window, cx));
        self.place_tab(TabItem::new(label, TabKind::Child(view)), OpenAs::Kept, window, cx);
    }

    /// You went on: the tabs of subagents no longer among `rows` go as
    /// their rows did, one in front when you leave it.
    pub fn put_away_children(&mut self, rows: &[String], window: &mut Window, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let TabKind::Child(view) = &tab.kind {
                view.update(cx, |v, _| v.over = !rows.contains(&v.row.child.id));
            }
        }
        self.close_children_over(window, cx);
    }

    pub(super) fn close_children_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let over = |t: &TaskView, cx: &App| t.tabs.iter().position(|tab| matches!(&tab.kind, TabKind::Child(view) if view.read(cx).over) && !t.is_shown(tab.id));
        while let Some(ix) = over(self, cx) {
            self.remove_tab(ix, window, cx);
        }
    }

    /// How many entries the first subagent tab shows, for the tests.
    #[cfg(test)]
    pub fn child_entries(&self, cx: &App) -> Option<usize> {
        self.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Child(view) => Some(view.read(cx).chat.read(cx).thread.entries.len()),
            _ => None,
        })
    }

    /// What its agent is to be given once it is up, for the tests.
    #[cfg(test)]
    pub fn queued_for_agent(&self) -> Option<(String, bool)> {
        self.agent_of(Who::Main).and_then(|a| a.pending_prompt.clone())
    }

    /// Whether the first subagent tab has the keyboard (its keys scroll it), for the tests.
    #[cfg(test)]
    pub fn child_has_keys(&self, window: &Window, cx: &App) -> bool {
        self.tabs.iter().any(|t| matches!(&t.kind, TabKind::Child(view) if view.read(cx).focus_handle(cx).is_focused(window)))
    }

    /// The subagents its tabs show, as they show them, for the tests.
    #[cfg(test)]
    pub fn child_rows(&self, cx: &App) -> Vec<ChildRow> {
        self.tabs.iter().filter_map(|t| if let TabKind::Child(view) = &t.kind { Some(view.read(cx).row.clone()) } else { None }).collect()
    }

    /// Its subagents' tabs closed, for the tests.
    #[cfg(test)]
    pub fn close_child_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(ix) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Child(_))) {
            self.close_tab(ix, window, cx);
        }
    }

    /// What the task's subagents are now, for their open tabs.
    pub fn children_changed(&mut self, rows: &[ChildRow], cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let TabKind::Child(view) = &tab.kind {
                let id = view.read(cx).id().to_string();
                if let Some(row) = rows.iter().find(|r| r.child.id == id) {
                    let row = row.clone();
                    view.update(cx, |v, cx| v.update(row, cx));
                }
            }
        }
    }
}
