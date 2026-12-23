use super::*;

// ---------------------------------------------------------------- changes

#[derive(Clone, Copy, PartialEq)]
pub enum DiffScope {
    /// The worktree against HEAD.
    Uncommitted,
    /// The worktree against where the branch forked from its base.
    Branch,
    /// One step of its agent's plan: the worktree when it was done against
    /// the step before (steps.rs).
    Step,
    /// One commit of the branch's own, against its first parent (by_commit.rs).
    Commit,
    /// HEAD against the commit a review was read to, with what the branch
    /// took in from its base since (`git::since_review`): what came since.
    Since,
}

impl DiffScope {
    /// A diff of then, not of the worktree: nothing in it is staged, reverted
    /// or looked up on disk. Since review's newer side is HEAD.
    pub fn of_then(self) -> bool {
        matches!(self, DiffScope::Step | DiffScope::Commit | DiffScope::Since)
    }
}

/// What the toolbar shows of its task, told by the task: read while the task draws
/// Changes' head as its own (Air), the task cannot be.
#[derive(Clone, Copy, Default)]
pub(super) struct OfTask {
    /// Its request can still be reviewed.
    pub request_open: bool,
    /// The steps of its agent's plan done, and its branch's own commits.
    pub steps: usize,
    pub commits: usize,
}

pub struct ChangesView {
    /// Air: how far the files' frames are off the sides, as its pane's card is (`TaskView::pane_insets`).
    pub(super) insets: std::cell::Cell<(Pixels, Pixels)>,
    pub(super) root: PathBuf,
    pub diff: Entity<DiffState>,
    pub(super) scope: DiffScope,
    /// File counts for the scopes, and the base branch, for the toggle.
    pub(super) counts: (usize, usize, usize),
    pub(super) base: Option<String>,
    /// The task was out of view and counted its changes alone: the diff is
    /// of before until its refresh in view, drawn faint meanwhile.
    pub(super) outdated: bool,
    /// The commit a review was read to, short.
    pub(super) read_to: Option<String>,
    /// The task is a review: Mark reviewed is offered.
    pub(super) review_task: bool,
    /// First changed line per file in the diff shown, for "open".
    pub(super) first_lines: Rc<HashMap<String, u32>>,
    /// The single changes of the diff shown: each can be taken back or
    /// staged without the rest of its file.
    pub(super) hunks: Rc<Vec<git::Hunk>>,
    /// Where each file's are in `hunks`: looked up for every hunk drawn.
    hunks_of: Rc<HashMap<String, Vec<usize>>>,
    /// Those of them that are staged, by `staged_key`.
    pub(super) staged: Rc<HashSet<u64>>,
    pub(super) selection: Option<DiffLineRange>,
    pub(super) task: WeakEntity<TaskView>,
    /// The branches to compare with: other tasks' first, then the rest
    /// (`git::bases`), listed off the UI thread when the list opens.
    pub(super) bases: Rc<(Vec<String>, Vec<String>)>,
    /// The list's search: typed into as it opens.
    pub(super) base_pick: Entity<gpui_kit::component::command::CommandState>,
    /// Review comments on lines of the diff, sent to the agent as one message.
    pub(super) review: Vec<crate::state::ReviewNote>,
    /// The request's open review threads, under their lines.
    pub(super) pr_threads: Rc<super::pr::ShownThreads>,
    /// The text of the last selection: a click in the context menu clears
    /// the selection before its action runs.
    pub(super) selected_code: String,
    /// Each shown file's part of the patch, hashed: what the selection was made in.
    pub(super) shown_keys: Rc<HashMap<String, u64>>,
    /// Where the keyboard review is: the file, and in it the change (its
    /// `git::Hunk` line and side) the keys act on.
    pub(super) review_file: Option<SharedString>,
    pub(super) review_change: Option<(u32, bool)>,
    /// The step By step shows, of the task's steps done.
    pub(super) step: usize,
    /// The commit By commit shows, of the branch's own, oldest first.
    pub(super) commit: usize,
    /// The list of them in its head: typed into as it opens.
    pub(super) commit_pick: Entity<gpui_kit::component::command::CommandState>,
    /// The commit whose whole message is shown over its diff, not its first lines.
    pub(super) commit_body_open: Option<String>,
}

actions!(ideae_review, [NextChange, PrevChange, NextChangedFile, PrevChangedFile, ToggleFileViewed, StageChange, RevertChange, CommentOnChange, JumpToSource, NextPiece, PrevPiece]);

/// The most of a file read for where the pieces of its diff are.
const STRUCTURE_MOST: usize = 2 << 20;

/// What a changed file declares, as its newer side on disk has it (read on a
/// background thread): each gap of its diff tells where the next piece is,
/// `Class > method()`. A file gone, a large one or one in no language known
/// tells nothing.
fn structure_of(root: PathBuf) -> gpui_kit::component::diff::DiffStructureSource {
    use gpui_kit::component::diff::DiffDeclaration;
    std::sync::Arc::new(move |file: &DiffFile| {
        if file.status() == DiffFileStatus::Deleted {
            return Vec::new();
        }
        let path = root.join(file.path().as_ref());
        // Its size asked first: a large one is not read at all.
        if crate::hostfs::stat(&path).map_or(true, |stat| !stat.file || stat.len > STRUCTURE_MOST as u64) {
            return Vec::new();
        }
        let Ok(text) = crate::hostfs::read_to_string(&path) else { return Vec::new() };
        super::outline::outline(&path, &text)
            .into_iter()
            .filter(|item| item.end > item.line)
            .map(|item| {
                let called = item.kind.contains("function") || item.kind.contains("method") || item.kind == "constructor";
                let name = if called { format!("{}()", item.name) } else { item.name };
                DiffDeclaration { line: item.line, end: item.end, name: name.into() }
            })
            .collect()
    })
}

/// Where a review note is in the diff: its line, on the side it was made on.
fn note_at(note: &crate::state::ReviewNote) -> DiffLinePosition {
    let side = if note.modified_side { DiffSide::Modified } else { DiffSide::Original };
    DiffLinePosition::new(note.path.clone(), side, note.line)
}

impl ChangesView {
    /// The branches to compare with, read again: the list shows them as they come.
    fn load_bases(&self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let bases = cx.background_spawn(async move { git::bases(&root) }).await;
            let _ = this.update(cx, |this, cx| {
                this.bases = Rc::new(bases);
                cx.notify();
            });
        })
        .detach();
    }

    /// ▾ beside Branch: what to compare with. Typed into as it opens, the
    /// list narrowed with every key; other tasks' branches first.
    fn render_base_pick(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::command::{Command, CommandGroup, CommandItem};
        let (task, view, bases, current, pick) = (self.task.clone(), cx.weak_entity(), self.bases.clone(), self.base.clone(), self.base_pick.clone());
        let opened = (view.clone(), pick.clone());
        gpui_kit::component::popover::Popover::new("pick-base")
            .track_focus(&pick.read(cx).focus_handle(cx))
            .on_open_change(move |open, window, cx| {
                if *open {
                    let (view, pick) = &opened;
                    pick.update(cx, |p, cx| p.set_query("", window, cx));
                    let _ = view.update(cx, |c, cx| c.load_bases(cx));
                }
            })
            .trigger(Button::new("pick-base-button").small().ghost().label("▾").tooltip("Compare with another branch"))
            .content(move |_, _, cx| {
                let popover = cx.entity().downgrade();
                let lists = [&bases.0, &bases.1];
                // The list numbers its sections: the item alone first, then a group for each list not empty.
                let shown: Vec<usize> = (0..lists.len()).filter(|&k| !lists[k].is_empty()).collect();
                let mut list = Command::new(&pick)
                    .bordered(false)
                    .w(px(380.))
                    .max_h(px(420.))
                    .placeholder("Since the branch left: find a branch…")
                    .item(CommandItem::new().label("With a branch, tag or commit as it is…"));
                for &k in &shown {
                    let items = lists[k].iter().map(|branch| CommandItem::new().label(branch.clone()).checked(current.as_ref() == Some(branch)));
                    list = list.group(CommandGroup::new().label(["Branches of tasks", "Other branches"][k]).items(items));
                }
                let (task, view, bases) = (task.clone(), view.clone(), bases.clone());
                list.on_confirm(move |index, window, cx| {
                    if let Some(popover) = popover.upgrade() {
                        popover.update(cx, |p, cx| p.dismiss(window, cx));
                    }
                    if index.section == 0 {
                        let _ = task.update(cx, |t, cx| t.compare_with_dialog(None, window, cx));
                        return;
                    }
                    let lists = [&bases.0, &bases.1];
                    let Some(name) = shown.get(index.section - 1).and_then(|&k| lists[k].get(index.row)).cloned() else { return };
                    let _ = task.update(cx, |t, cx| t.set_base(name, cx));
                    let _ = view.update(cx, |c, cx| c.set_scope(DiffScope::Branch, cx));
                })
            })
    }

    pub(super) fn new(root: PathBuf, task: WeakEntity<TaskView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mode = if crate::state::with_settings(|s| s.diff_unified) { DiffMode::Unified } else { DiffMode::Split };
        let diff = cx.new(|cx| DiffState::new([], cx).with_mode(mode).with_more_context(true).with_file_marks(true).with_file_frames(crate::style::look().plates).with_structure_source(structure_of(root.clone())));
        cx.observe(&diff, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&diff, window, |this, _, event: &DiffEvent, window, cx| match event {
            DiffEvent::SelectionEnded(range) => {
                this.selection = Some(range.clone());
                this.selected_code = this.diff.read(cx).selected_text(cx);
                cx.notify();
            }
            // More of a file than its patch has: the task reads the whole of it.
            // Handed what it needs: this view is being updated, the task cannot read it.
            DiffEvent::MoreContext { path, line, how } => {
                let commit = (this.scope == DiffScope::Commit).then(|| this.task.upgrade().map(|t| t.read(cx).steps_view.commit_shown.tree.clone())).flatten().filter(|hash| !hash.is_empty());
                let asked = super::refresh::MoreAsked { scope: this.scope, base: this.base.clone(), commit, diff: this.diff.clone(), path: path.clone(), line: *line, how: *how };
                let _ = this.task.update(cx, |t, cx| t.more_context(asked, window, cx));
            }
            // Not cleared on SelectionChanged(None): pressing the Open button
            // clears the diff selection, which would remove the button mid-click.
            _ => {}
        })
        .detach();
        let base_pick = cx.new(|cx| gpui_kit::component::command::CommandState::new(window, cx));
        let commit_pick = cx.new(|cx| gpui_kit::component::command::CommandState::new(window, cx));
        Self {
            insets: std::cell::Cell::new((px(16.), px(16.))),
            root,
            diff,
            scope: DiffScope::Uncommitted,
            counts: (0, 0, 0),
            base: None,
            outdated: false,
            read_to: None,
            review_task: false,
            first_lines: Rc::default(),
            selection: None,
            task,
            review: Vec::new(),
            selected_code: String::new(),
            shown_keys: Rc::default(),
            bases: Rc::default(),
            base_pick,
            hunks: Rc::default(),
            hunks_of: Rc::default(),
            staged: Rc::default(),
            review_file: None,
            review_change: None,
            step: 0,
            commit: 0,
            commit_pick,
            commit_body_open: None,
            pr_threads: Rc::default(),
        }
    }

    /// The selected lines: where they are, their text, their language.
    pub(super) fn selected(&self, cx: &App) -> Option<(String, String, &'static str)> {
        let range = self.selected_range(cx)?;
        let mut code = self.diff.read(cx).selected_text(cx);
        if code.is_empty() {
            code = self.selected_code.clone();
        }
        if code.is_empty() {
            return None;
        }
        Some((location_of(&range), code, lsp::language_for(std::path::Path::new(range.path().as_ref()))))
    }

    pub(super) fn selected_range(&self, cx: &App) -> Option<DiffLineRange> {
        self.diff.read(cx).selected_lines().or(self.selection.clone())
    }

    /// A review note for `range`: the selected text when that is the range,
    /// else the lines read from the file (the changed side).
    pub(super) fn note_for(&self, range: &DiffLineRange, cx: &App) -> crate::state::ReviewNote {
        let modified = range.end_side() == DiffSide::Modified;
        let mut code = String::new();
        if self.selected_range(cx).as_ref() == Some(range) {
            code = self.diff.read(cx).selected_text(cx);
            if code.is_empty() {
                code = self.selected_code.clone();
            }
        }
        // A diff of then: its lines are in it, the file on disk is another.
        if code.is_empty() && self.scope.of_then() {
            let (a, b) = (range.start().min(range.end()), range.start().max(range.end()));
            let side = if modified { DiffSide::Modified } else { DiffSide::Original };
            if let Some(file) = self.diff.read(cx).files().iter().find(|f| f.path() == range.path()) {
                code = file.text_for_lines(side, a, b).trim_end_matches(['\n', '\r']).to_string();
            }
        }
        if code.is_empty() && modified && !self.scope.of_then() {
            if let Ok(text) = std::fs::read_to_string(self.root.join(range.path().as_ref())) {
                let (a, b) = (range.start().min(range.end()), range.start().max(range.end()));
                code = text.lines().skip(a.saturating_sub(1)).take(b + 1 - a.max(1)).collect::<Vec<_>>().join("\n");
            }
        }
        crate::state::ReviewNote {
            location: location_of(range),
            code,
            language: lsp::language_for(std::path::Path::new(range.path().as_ref())).to_string(),
            text: String::new(),
            path: range.path().to_string(),
            modified_side: modified,
            line: range.end(),
            commit: self.shown_commit(cx).map(|c| format!("{} {}", c.short, c.subject)).unwrap_or_default(),
            ..Default::default()
        }
    }

    /// Asks for a comment on the selected lines and adds it to the review.
    pub(super) fn comment_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = self.selected_range(cx) else { return };
        let note = self.note_for(&range, cx);
        self.ask_comment(note, window, cx);
    }

    pub(super) fn ask_comment(&mut self, note: crate::state::ReviewNote, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("Comment on {}", note.location);
        ask_text(
            title,
            "What should change here?",
            ("review-add", "Add comment"),
            move |this: &mut Self, text, _, cx| {
                this.review.push(crate::state::ReviewNote { text, ..note.clone() });
                cx.notify();
            },
            window,
            cx,
        );
    }

    /// The open review comments to the agent in one message, sent: new
    /// ones, and those sent before whose code is still as it was after the
    /// agent's turn. They stay, marked sent, to be looked at again when its
    /// turn ends ([`Self::recheck_review`]); with no agent running to take
    /// them, as they were.
    pub(super) fn send_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before: Vec<_> = self.review.iter().map(|c| (c.sent, c.changed)).collect();
        let Some(message) = self.review_message() else { return };
        cx.notify();
        // Once this view's own update is over: the task may show this view
        // a newer diff on the way, which reads it.
        let (task, this) = (self.task.clone(), cx.entity().downgrade());
        window.defer(cx, move |window, cx| {
            let told = task.update(cx, |t, cx| t.hand_to_agent(message, window, cx));
            if told.is_ok_and(|t| t != Told::Not) {
                return;
            }
            let _ = this.update(cx, |c, cx| {
                if c.review.len() == before.len() {
                    for (note, (sent, changed)) in c.review.iter_mut().zip(before) {
                        (note.sent, note.changed) = (sent, changed);
                    }
                }
                cx.notify();
            });
            window.push_notification(Notification::warning("Start the task's agent first: the comments stay as they were.").title("Review not sent"), cx);
        });
    }

    /// The reviewer's findings not kept yet, kept, and with the other open
    /// comments the message that goes to the agent by itself, after `lead`.
    pub(super) fn findings_to_send(&mut self, lead: &str) -> Option<String> {
        for note in self.review.iter_mut().filter(|n| n.proposed) {
            note.proposed = false;
        }
        self.review_message().map(|message| format!("{lead}{message}"))
    }

    /// The open comments as one message, marked sent; none when none is open.
    fn review_message(&mut self) -> Option<String> {
        let item = |n: usize, c: &crate::state::ReviewNote| {
            let of = if c.commit.is_empty() { String::new() } else { format!(" (as of commit {})", c.commit) };
            format!("\n{n}. {}{of}\n```{}\n{}\n```\n{}\n", c.location, c.language, c.code.trim_end_matches('\n'), c.text)
        };
        let (new, again): (Vec<&crate::state::ReviewNote>, Vec<&crate::state::ReviewNote>) = self.review.iter().filter(|c| c.open()).partition(|c| c.sent == 0);
        if new.is_empty() && again.is_empty() {
            return None;
        }
        let mut message = String::new();
        if !new.is_empty() {
            message.push_str("Review comments on the changes:\n");
            for (i, c) in new.iter().enumerate() {
                message.push_str(&item(i + 1, c));
            }
        }
        if !again.is_empty() {
            message.push_str(if new.is_empty() { "" } else { "\n" });
            message.push_str("Still open from the review before: the code there has not changed.\n");
            for (i, c) in again.iter().enumerate() {
                message.push_str(&item(new.len() + i + 1, c));
            }
        }
        for c in self.review.iter_mut().filter(|c| c.open()) {
            c.sent += 1;
            c.changed = None;
        }
        Some(message)
    }

    /// The agent's turn ended (`again` false): each comment sent is looked
    /// for in its file, off the UI thread. Its code still there moves the
    /// comment to where it is now; gone or changed, the comment says to look
    /// again. `again`, the files changed: those looked at after a turn are
    /// looked at once more (you may have changed the code yourself); one
    /// just sent waits for the agent's turn.
    pub(super) fn recheck_review(&mut self, again: bool, cx: &mut Context<Self>) {
        let asked: Vec<(usize, crate::state::ReviewNote)> =
            self.review.iter().cloned().enumerate().filter(|(_, n)| n.sent > 0 && n.modified_side && n.changed.is_some() == again).collect();
        if asked.is_empty() {
            return;
        }
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    asked
                        .into_iter()
                        .map(|(i, note)| {
                            let at = std::fs::read_to_string(root.join(&note.path)).ok().and_then(|text| note.find_in(&text));
                            (i, note, at)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |c, cx| {
                for (i, before, at) in found {
                    // Not one removed or sent again meanwhile.
                    let Some(note) = c.review.get_mut(i).filter(|n| **n == before) else { continue };
                    if note.changed == Some(at.is_none()) && at.is_none_or(|end| end == note.line) {
                        continue;
                    }
                    note.changed = Some(at.is_none());
                    if let Some(end) = at {
                        let lines = before.code.trim_end_matches('\n').matches('\n').count();
                        note.line = end;
                        note.location = if lines == 0 { format!("{}:{end}", note.path) } else { format!("{}:{}-{end}", note.path, end - lines) };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Air: the toolbar as the head of the Changes tab, in its pane's card under the tabs.
    /// Drawn by the task as it draws itself, which cannot be read then: it says what the
    /// toolbar shows of it.
    pub(super) fn render_head(&self, of_task: OfTask, cx: &mut Context<Self>) -> AnyElement {
        let wanted = if crate::state::with_settings(|s| s.diff_unified) { DiffMode::Unified } else { DiffMode::Split };
        self.render_toolbar(wanted, of_task, cx)
    }

    /// The line over the diff: what is compared, how it is shown, what is done to all of it.
    /// Air: each group of controls on a ground of its own, the commands' words shorter, and
    /// what does not fit on a line of its own rather than cut off.
    fn render_toolbar(&self, mode: DiffMode, of_task: OfTask, cx: &mut Context<Self>) -> AnyElement {
        let OfTask { request_open, steps, commits } = of_task;
        let look = crate::style::look();
        let uncommitted = Button::new("scope-uncommitted")
            .small()
            .ghost()
            .label(format!("Uncommitted ({})", self.counts.0))
            .selected(self.scope == DiffScope::Uncommitted)
            .on_click(cx.listener(|this, _, _, cx| this.set_scope(DiffScope::Uncommitted, cx)));
        let branch = Button::new("scope-branch")
            .small()
            .ghost()
            .disabled(self.base.is_none())
            .label(match &self.base {
                Some(base) => format!("Branch vs {base} ({})", self.counts.1),
                None => "Branch (no base found)".to_string(),
            })
            .selected(self.scope == DiffScope::Branch)
            .on_click(cx.listener(|this, _, _, cx| this.set_scope(DiffScope::Branch, cx)));
        let by_step = Button::new("scope-step")
            .small()
            .ghost()
            .disabled(steps == 0)
            .label(if steps == 0 { "By step".to_string() } else { format!("By step ({steps})") })
            .tooltip("The diff of each step its agent marked done in its plan, one after another")
            .selected(self.scope == DiffScope::Step)
            .on_click(cx.listener(|this, _, _, cx| {
                let task = this.task.clone();
                this.set_scope(DiffScope::Step, cx);
                cx.defer(move |cx| {
                    let _ = task.update(cx, |t, cx| t.steps_of_now(cx));
                });
            }));
        let by_commit = Button::new("scope-commit")
            .small()
            .ghost()
            .disabled(commits == 0)
            .label(if commits == 0 { "By commit".to_string() } else { format!("By commit ({commits})") })
            .tooltip("The branch's own commits, since it left its base, one at a time")
            .selected(self.scope == DiffScope::Commit)
            .on_click(cx.listener(|this, _, _, cx| this.set_scope(DiffScope::Commit, cx)));
        let base_pick = self.render_base_pick(cx).into_any_element();
        // What a review's branch got since it was read to.
        let since = self.read_to.clone().map(|read_to| {
            Button::new("scope-since")
                .small()
                .ghost()
                .label(format!("Since review ({})", self.counts.2))
                .tooltip(format!("What the branch got since the review was read to {read_to}, not what it took in from its base"))
                .selected(self.scope == DiffScope::Since)
                .on_click(cx.listener(|this, _, _, cx| this.set_scope(DiffScope::Since, cx)))
        });
        let mark_reviewed = self.review_task.then(|| {
            let task = self.task.clone();
            Button::new("mark-reviewed")
                .small()
                .ghost()
                .label("Mark reviewed")
                .tooltip("Read to here: Since review shows what comes after this commit")
                .on_click(move |_, _, cx| {
                    let _ = task.update(cx, |t, cx| t.mark_reviewed(cx));
                })
        });
        // Both named, the one in use lit: one word alone read as a label, not as a switch.
        let modes = [("mode-split", "Split", DiffMode::Split, "Old and new side by side"), ("mode-unified", "Unified", DiffMode::Unified, "Old and new one under the other")].map(|(id, label, to, tip)| {
            Button::new(id).small().ghost().label(label).tooltip(tip).selected(mode == to).on_click(cx.listener(move |this, _, _, cx| {
                let mut settings = crate::state::settings();
                settings.diff_unified = to == DiffMode::Unified;
                crate::state::set_settings(settings);
                this.diff.update(cx, |d, cx| d.set_mode(to, cx));
            }))
        });
        let folds = [("fold-all", "Collapse all", super::FOLD_MARKS[0], true, "Every file to its header"), ("unfold-all", "Expand all", super::FOLD_MARKS[1], false, "Every file open, those viewed too")].map(|(id, label, mark, folded, tip)| {
            super::marked_button(Button::new(id).small().ghost(), label, mark, tip, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.diff.update(cx, |d, cx| d.set_all_files_collapsed(folded, cx));
            }))
        });
        let all_viewed = {
            // Every file viewed at once, or, all viewed (the mark lit), none.
            let all = self.diff.read(cx).all_marked();
            let (label, tip) = match all {
                false => ("Mark all viewed", "Every file viewed and folded"),
                true => ("Unmark all viewed", "No file viewed, each one open again"),
            };
            super::marked_button(Button::new("all-viewed").small().ghost(), label, "side-icons/check-check.svg", tip, cx).selected(all).on_click(cx.listener(move |this, _, window, cx| {
                let (task, scope) = (this.task.clone(), this.scope);
                // The task folds this view's files as it marks them.
                window.defer(cx, move |_, cx| {
                    let _ = task.update(cx, |t, cx| t.set_all_viewed(scope, !all, cx));
                });
            }))
        };
        let hint = div()
            .id("changes-hint")
            .px_1()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("ⓘ")
            .tooltip(|window, cx| {
                let key = crate::keymap::label;
                gpui_kit::component::tooltip::Tooltip::new(format!(
                    "{} a line to open the file there. Select lines by their numbers to comment on them or send them to the agent (right-click).\n\n\
                     In the diff:\n\
                     {} / {}, {} / {}   the next / previous change\n\
                     {} / {}   the next / previous file\n\
                     {}   the file viewed, on to the next\n\
                     {} stage, {} revert, {} comment on the change\n\
                     {}   the file, at the line\n\n\
                     A viewed file folds, and is not viewed any more once it changes again.\n\
                     On the scrollbar: a dash where each file starts, a bar of the accent's color over the viewed ones.",
                    crate::keys::label("Ctrl+Click"),
                    key("review_next_change"),
                    key("review_prev_change"),
                    key("next_difference"),
                    key("prev_difference"),
                    key("review_next_file"),
                    key("review_prev_file"),
                    key("review_viewed"),
                    key("review_stage"),
                    key("review_revert"),
                    key("review_comment"),
                    key("review_open_file"),
                ))
                .build(window, cx)
            });
        let threads = self.render_pr_threads(cx);
        let open_at = self.selection.clone().map(|range| {
            Button::new("open-at-line")
                .small()
                .primary()
                .label(format!("Open {}:{}", range.path(), range.start()))
                .on_click(cx.listener(|this, _, window, cx| this.open_selection(window, cx)))
        });
        if look.tab_heads {
            let ground = crate::theme::air_group(cx);
            // As high as the groups of the tabs and of the branch's line over it.
            let group = || h_flex().flex_none().h(px(30.)).px(px(2.)).gap(px(2.)).items_center().rounded(px(4.)).bg(ground);
            // The head of its tab, under the tabs in the pane's card, which frames it; 8 in, as the tabs are.
            return h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap(px(10.))
                .px(px(8.))
                .py(px(2.))
                .child(files_button("changes-files"))
                .child(group().child(uncommitted).child(h_flex().child(branch).child(base_pick)).children(since).child(by_commit).child(by_step))
                .children(mark_reviewed)
                .child(group().children(modes))
                .child(group().child(whitespace_button("changes-whitespace")))
                // The commands at the end, as far right as the line goes; on a line of their own when it is narrow.
                .child(h_flex().min_w_0().flex_wrap().justify_end().ml_auto().gap_1().items_center().children(folds).child(all_viewed).child(hint).children(threads).children(self.render_notes(cx)).children(self.render_post_review(request_open)).children(open_at))
                .into_any_element();
        }
        // Each group of controls on a ground of its own, no higher than its buttons.
        let ground = crate::theme::air_group(cx);
        let group = || h_flex().flex_none().px(px(1.)).gap(px(1.)).items_center().rounded(px(4.)).bg(ground);
        h_flex()
            // What does not fit goes on a line of its own, the review's comments too, rather than out of sight.
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_1()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(files_button("changes-files"))
            .child(group().child(uncommitted).child(branch).child(base_pick).children(since).child(by_commit).child(by_step))
            .children(mark_reviewed)
            .child(group().children(modes))
            .child(whitespace_button("changes-whitespace"))
            .child(h_flex().ml_auto().gap_1().items_center().children(folds).child(all_viewed).child(hint).children(threads).children(self.render_post_review(request_open)).children(open_at))
            .into_any_element()
    }

    /// Classic: the review comments in a panel under the toolbar, each to its line at a click.
    pub(super) fn render_review(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.review.is_empty() {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        Some(
            v_flex()
                .px_3()
                .py_2()
                .gap_1()
                .border_b_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().secondary.opacity(0.5))
                .child(
                    h_flex()
                        .justify_between()
                        .child(div().text_xs().text_color(muted).child(format!("REVIEW ({})", self.review.len())))
                        .child(
                            h_flex()
                                .gap_1()
                                .when(self.review.iter().any(|c| c.changed == Some(true)), |row| {
                                    row.child(
                                        Button::new("review-done")
                                            .xsmall()
                                            .ghost()
                                            .label("Remove changed")
                                            .tooltip("The comments whose code the agent changed, once you have looked")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.review.retain(|c| c.changed != Some(true));
                                                cx.notify();
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("review-clear")
                                        .xsmall()
                                        .ghost()
                                        .label("Clear")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.review.clear();
                                            cx.notify();
                                        })),
                                )
                                .child({
                                    let open = self.review.iter().filter(|c| c.open()).count();
                                    Button::new("review-send")
                                        .xsmall()
                                        .primary()
                                        .disabled(open == 0)
                                        .label(send_label(open, self.review.len(), self.review.iter().any(|c| c.proposed)))
                                        .tooltip("New comments, and those sent before whose code the agent has not changed")
                                        .on_click(cx.listener(|this, _, window, cx| this.send_review(window, cx)))
                                }),
                        ),
                )
                .children(self.review.iter().enumerate().map(|(i, c)| {
                    let at = note_at(c);
                    h_flex()
                        .id(("review-note-line", i))
                        .gap_2()
                        .text_sm()
                        .rounded(px(3.))
                        .cursor_pointer()
                        .hover(|row| row.bg(cx.theme().list_hover))
                        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Its line in the diff").build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.diff.update(cx, |d, cx| d.scroll_to_line_in_view(at.clone(), cx))))
                        .child(div().flex_none().font_family(cx.theme().mono_font_family.clone()).text_xs().text_color(muted).child(c.location.clone()))
                        // A finding's title alone: the whole is under its line.
                        .child(div().flex_1().min_w_0().truncate().child(if c.from_agent || !c.reviewer.is_empty() { c.text.lines().next().unwrap_or_default().to_string() } else { c.text.clone() }))
                        .children(note_author(c).map(|mark| div().flex_none().text_xs().text_color(muted).child(mark)))
                        .children(note_state(c, cx).map(|(state, color)| div().flex_none().text_xs().text_color(color).child(state)))
                        .children(c.proposed.then(|| keep_button(("review-keep", i), cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.keep_note(i, cx);
                        }))))
                        .child(
                            Button::new(("review-remove", i))
                                .xsmall()
                                .ghost()
                                .label(if c.proposed { "Drop" } else { "×" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if i < this.review.len() {
                                        this.review.remove(i);
                                    }
                                    cx.notify();
                                })),
                        )
                }))
                .into_any_element(),
        )
    }

    /// The request's open review threads in the toolbar: how many, and the
    /// list at a click, each to its line (in the diff, or in its file when
    /// the diff has it not), or to its page when it is not in the code.
    fn render_pr_threads(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let threads = self.pr_threads.clone();
        if threads.threads.is_empty() {
            return None;
        }
        let count = threads.threads.len();
        let label = format!("PR #{} · {count} thread{} ▾", threads.number, if count == 1 { "" } else { "s" });
        let view = cx.weak_entity();
        let list = gpui_kit::component::popover::Popover::new("pr-threads")
            .anchor(gpui_kit::Anchor::TopRight)
            .trigger(Button::new("pr-threads-button").small().ghost().label(label).tooltip("The request's open review threads, each to its line"))
            .content(move |_, _, cx| {
                let popover = cx.entity();
                let muted = cx.theme().muted_foreground;
                let rows = threads.threads.iter().zip(&threads.lines).enumerate().map(|(i, (t, placed))| {
                    let at = match placed.map(|(line, _)| u64::from(line)).or(t.line) {
                        Some(line) => format!("{}:{line}", t.path),
                        None => t.path.clone(),
                    };
                    let tag = match placed {
                        Some((_, true)) => Some("changed since"),
                        Some(_) => None,
                        None if threads.elsewhere.is_some() => None,
                        None if t.left => Some("on a removed line"),
                        None if t.line.is_none() && !t.outdated => Some("on the file"),
                        None => Some("outdated"),
                    };
                    let said = t.comments.first().map(|(who, text)| format!("{who}: {}", text.lines().next().unwrap_or_default())).unwrap_or_default();
                    let (view, popover, path, url, placed) = (view.clone(), popover.clone(), t.path.clone(), t.url.clone(), *placed);
                    v_flex()
                        .id(("pr-thread-row", i))
                        .px_2()
                        .py_1()
                        .gap(px(2.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(|row| row.bg(cx.theme().list_hover))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(if placed.is_some() { "Its line" } else { "Its page: it is not in the code" }).build(window, cx)
                        })
                        .on_click(move |_, window, cx| {
                            match placed {
                                Some((line, _)) => {
                                    let _ = view.update(cx, |c, cx| {
                                        // The diff has its file but perhaps not its line, away from the changes.
                                        let at = DiffLinePosition::new(path.clone(), DiffSide::Modified, line as usize);
                                        if c.diff.read(cx).has_line(&at) {
                                            c.diff.update(cx, |d, cx| d.scroll_to_line_in_view(at, cx));
                                        } else {
                                            c.open_at(path.clone().into(), line.saturating_sub(1), window, cx);
                                        }
                                    });
                                }
                                None if !url.is_empty() => cx.open_url(&url),
                                None => {}
                            }
                            popover.update(cx, |p, cx| p.dismiss(window, cx));
                        })
                        .child(
                            h_flex()
                                .gap_2()
                                .child(div().flex_1().min_w_0().truncate().font_family(cx.theme().mono_font_family.clone()).text_xs().text_color(muted).child(at))
                                .children(tag.map(|tag| div().flex_none().text_xs().text_color(muted).child(tag))),
                        )
                        .child(div().min_w_0().truncate().text_sm().child(said))
                });
                v_flex()
                    .w(px(560.))
                    .gap_2()
                    .child(div().text_xs().text_color(muted).child(format!("PR #{} · OPEN THREADS · {count}", threads.number)))
                    .children(threads.elsewhere.clone().map(|why| div().text_xs().text_color(muted).child(why)))
                    .child(v_flex().id("pr-threads-list").max_h(px(420.)).overflow_y_scroll().gap(px(2.)).children(rows))
                    .into_any_element()
            });
        Some(list.into_any_element())
    }

    /// Post review…, when the task has an open request: its comments (yours
    /// and the agent's findings) posted on it with a verdict.
    fn render_post_review(&self, request_open: bool) -> Option<AnyElement> {
        if !request_open {
            return None;
        }
        let task = self.task.clone();
        Some(
            Button::new("review-post")
                .small()
                .ghost()
                .label("Post review…")
                .tooltip("The comments here posted on the request, with a text: Comment, Request changes or Approve")
                .on_click(move |_, window, cx| {
                    let task = task.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = task.update(cx, |t, cx| t.post_review_dialog(window, cx));
                    });
                })
                .into_any_element(),
        )
    }

    /// The review comments in a corner of the toolbar, not over the diff, where each one
    /// shows under its line already: how many, the list at a click (each to its line, ×
    /// to drop it, the changed ones and all at once), and Send to agent beside it.
    fn render_notes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.review.is_empty() {
            return None;
        }
        let count = self.review.len();
        let open = self.review.iter().filter(|c| c.open()).count();
        let look = self.review.iter().filter(|c| c.changed == Some(true)).count();
        let label = match look {
            0 => format!("{count} note{} ▾", if count == 1 { "" } else { "s" }),
            n => format!("{count} note{} · {n} to look at ▾", if count == 1 { "" } else { "s" }),
        };
        let view = cx.weak_entity();
        let list = gpui_kit::component::popover::Popover::new("review-notes")
            .anchor(gpui_kit::Anchor::TopRight)
            .trigger(Button::new("review-notes-button").small().ghost().label(label).tooltip("Review comments for the agent: the list, each to its line"))
            .content(move |_, _, cx| {
                let popover = cx.entity();
                let Some(notes) = view.upgrade().map(|v| v.read(cx).review.clone()) else { return div().into_any_element() };
                let muted = cx.theme().muted_foreground;
                // What changes the list: the view's, then the list drawn again.
                let change = |edit: fn(&mut Vec<crate::state::ReviewNote>, usize), i: usize| {
                    let (view, popover) = (view.clone(), popover.clone());
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        cx.stop_propagation();
                        let _ = view.update(cx, |c, cx| {
                            edit(&mut c.review, i);
                            cx.notify();
                        });
                        popover.update(cx, |_, cx| cx.notify());
                    }
                };
                v_flex()
                    .w(px(560.))
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(div().flex_1().text_xs().text_color(muted).child(format!("REVIEW COMMENTS · {}", notes.len())))
                            .when(notes.iter().any(|c| c.changed == Some(true)), |row| {
                                row.child(
                                    Button::new("review-done")
                                        .xsmall()
                                        .ghost()
                                        .label("Remove changed")
                                        .tooltip("The comments whose code the agent changed, once you have looked")
                                        .on_click(change(|notes, _| notes.retain(|c| c.changed != Some(true)), 0)),
                                )
                            })
                            .child(Button::new("review-clear").xsmall().ghost().label("Clear").on_click(change(|notes, _| notes.clear(), 0))),
                    )
                    .child(
                        v_flex().id("review-notes-list").max_h(px(420.)).overflow_y_scroll().gap(px(2.)).children(notes.iter().enumerate().map(|(i, c)| {
                            let at = note_at(c);
                            let (view, popover) = (view.clone(), popover.clone());
                            v_flex()
                                .id(("review-note-row", i))
                                .px_2()
                                .py_1()
                                .gap(px(2.))
                                .rounded(px(5.))
                                .cursor_pointer()
                                .hover(|row| row.bg(cx.theme().list_hover))
                                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Its line in the diff").build(window, cx))
                                .on_click(move |_, window, cx| {
                                    let at = at.clone();
                                    let _ = view.update(cx, |c, cx| c.diff.update(cx, |d, cx| d.scroll_to_line_in_view(at, cx)));
                                    popover.update(cx, |p, cx| p.dismiss(window, cx));
                                })
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(div().flex_1().min_w_0().truncate().font_family(cx.theme().mono_font_family.clone()).text_xs().text_color(muted).child(c.location.clone()))
                                        .children(note_author(c).map(|mark| div().flex_none().text_xs().text_color(muted).child(mark)))
                                        .children(note_state(c, cx).map(|(state, color)| div().flex_none().text_xs().text_color(color).child(state)))
                                        .children(c.proposed.then(|| {
                                            keep_button(("review-keep", i), change(|notes, i| {
                                                if let Some(note) = notes.get_mut(i) {
                                                    note.proposed = false;
                                                }
                                            }, i))
                                        }))
                                        .child(
                                            Button::new(("review-remove", i))
                                                .xsmall()
                                                .ghost()
                                                .label(if c.proposed { "Drop" } else { "×" })
                                                .tooltip("Drop this comment")
                                                .on_click(change(|notes, i| {
                                                    if i < notes.len() {
                                                        notes.remove(i);
                                                    }
                                                }, i)),
                                        ),
                                )
                                .child(div().min_w_0().text_sm().child(c.text.clone()))
                        })),
                    )
                    .into_any_element()
            });
        let send = Button::new("review-send")
            .small()
            .primary()
            .disabled(open == 0)
            .label(send_label(open, count, self.review.iter().any(|c| c.proposed)))
            .tooltip("New comments, and those sent before whose code the agent has not changed")
            .on_click(cx.listener(|this, _, window, cx| this.send_review(window, cx)));
        Some(h_flex().flex_none().gap_1().items_center().child(list).child(send).into_any_element())
    }

    /// The lines selected by their numbers, to the agent with their location.
    pub(super) fn send_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((location, code, language)) = self.selected(cx) else { return };
        let task = self.task.clone();
        window.defer(cx, move |window, cx| {
            let _ = task.update(cx, |t, cx| t.send_to_agent(location, code, language, window, cx));
        });
    }

    pub(super) fn set_hunks(&mut self, hunks: Rc<Vec<git::Hunk>>, cx: &mut Context<Self>) {
        let mut of: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, hunk) in hunks.iter().enumerate() {
            of.entry(hunk.path.clone()).or_default().push(i);
        }
        self.hunks_of = Rc::new(of);
        self.hunks = hunks;
        // The change at hand, staged or reverted, is marked no more.
        let current = self.review_hunk(cx).map(|hunk| change_range(&hunk));
        self.diff.update(cx, |d, cx| d.set_current_lines(current, cx));
    }

    fn hunks_in(&self, path: &str) -> &[usize] {
        self.hunks_of.get(path).map_or(&[], Vec::as_slice)
    }

    /// A scope's files in the diff, with their first lines and hunks.
    pub(super) fn show_scoped(&mut self, scope: DiffScope, scoped: super::refresh::ScopeDiff, cx: &mut Context<Self>) {
        let super::refresh::ScopeDiff { files, lines, hunks, keys } = scoped;
        self.scope = scope;
        self.first_lines = lines;
        self.set_hunks(hunks, cx);
        // Keyed as a refresh keys them: more of a file is read only for one whose key is known.
        let keyed = files.into_iter().map(|file| {
            let key = keys.get(file.path().as_ref()).copied().unwrap_or(0);
            (file, key)
        });
        self.diff.update(cx, |d, cx| d.set_keyed_files(keyed, cx));
        self.shown_keys = keys;
        cx.notify();
    }

    pub(super) fn set_scope(&mut self, scope: DiffScope, cx: &mut Context<Self>) {
        if self.scope == scope {
            return;
        }
        // Read from the task rather than asking it to push: it would read this
        // view back while it is being updated.
        let Ok(scoped) = self.task.read_with(cx, |task, _| task.scope_data(scope)) else {
            return;
        };
        self.show_scoped(scope, scoped, cx);
        // The other scope's files: those viewed fold there too.
        let diff = self.diff.clone();
        let task = self.task.clone();
        let step = (scope == DiffScope::Step).then_some(self.step);
        let commit = (scope == DiffScope::Commit).then_some(self.commit);
        cx.defer(move |cx| {
            let _ = task.update(cx, |task, cx| {
                // Chosen here: Review again's turn to Since review, not read yet, does not override it.
                task.diffs.turn_to_since = false;
                task.seen.folded_viewed.clear();
                task.fold_viewed(&diff, cx);
                // Its diff read when it is first asked for.
                if let Some(step) = step {
                    task.load_step(step, cx);
                }
                if let Some(commit) = commit {
                    task.load_commit(commit, cx);
                }
            });
        });
        cx.notify();
    }

    pub(super) fn open_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = self.selection.clone() else { return };
        self.open_at(range.path().clone(), range.start().saturating_sub(1) as u32, window, cx);
    }

    /// F4, as JetBrains' Jump to Source: the file at the lines selected, else
    /// at the change J/K came to, else at its first change. Not a file deleted.
    fn jump_to_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (path, line) = if let Some(range) = self.diff.read(cx).selected_lines() {
            (range.path().clone(), range.start().saturating_sub(1) as u32)
        } else if let Some(hunk) = self.review_hunk(cx).filter(|hunk| hunk.modified) {
            (hunk.path.into(), hunk.line.saturating_sub(1))
        } else if let Some(file) = self.review_file(cx) {
            let first = self.hunks_in(&file).iter().map(|&i| &self.hunks[i]).find(|hunk| hunk.modified);
            let line = first.map_or(0, |hunk| hunk.line.saturating_sub(1));
            (file, line)
        } else {
            return;
        };
        let deleted = self.diff.read(cx).files().iter().any(|f| *f.path() == path && f.status() == DiffFileStatus::Deleted);
        if !deleted {
            self.open_at(path, line, window, cx);
        }
    }

    /// A file clicked in the Changes panel: the review keys and F4 go on from it.
    pub(super) fn review_from(&mut self, path: SharedString, cx: &mut Context<Self>) {
        self.review_file = Some(path.clone());
        self.review_change = None;
        match self.hunks_in(&path).first().map(|&i| self.hunks[i].clone()) {
            Some(hunk) if !self.diff.read(cx).is_file_collapsed(&path) => self.select_change(&hunk, false, cx),
            _ => self.diff.update(cx, |d, cx| d.set_current_lines(None, cx)),
        }
        cx.notify();
    }

    fn open_at(&mut self, path: SharedString, line: u32, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.root.join(path.as_ref());
        let task = self.task.clone();
        window.defer(cx, move |window, cx| {
            let _ = task.update(cx, |task, cx| task.open_file(path, line, window, cx));
        });
    }
}

/// Reviewing by keys: J/K and F7 from change to change, N/P from file to
/// file, V, S, R and C on the one at hand.
impl ChangesView {
    /// The files in the order shown.
    fn shown_files(&self, cx: &App) -> Vec<SharedString> {
        self.diff.read(cx).files().iter().map(|f| f.path().clone()).collect()
    }

    /// The file the keys act on: the one moved to last, else the one at the top.
    fn review_file(&self, cx: &App) -> Option<SharedString> {
        let files = self.shown_files(cx);
        self.review_file.clone().filter(|f| files.contains(f)).or_else(|| self.diff.read(cx).top_file())
    }

    /// The changes in the order shown, those of folded files left out
    /// unless every file is folded.
    fn review_order(&self, cx: &App) -> Vec<usize> {
        let diff = self.diff.read(cx);
        let by_file = |open_only: bool| -> Vec<usize> {
            let mut order = Vec::new();
            for file in diff.files() {
                if open_only && diff.is_file_collapsed(file.path()) {
                    continue;
                }
                order.extend(self.hunks_in(file.path()).iter().copied());
            }
            order
        };
        let open = by_file(true);
        if open.is_empty() { by_file(false) } else { open }
    }

    /// The change the keys act on, if it is still there.
    fn review_hunk(&self, cx: &App) -> Option<git::Hunk> {
        let (line, modified) = self.review_change?;
        let file = self.review_file(cx)?;
        self.hunks_in(&file).iter().map(|&i| &self.hunks[i]).find(|h| h.line == line && h.modified == modified).cloned()
    }

    fn step_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let order = self.review_order(cx);
        if order.is_empty() {
            return;
        }
        let file = self.review_file(cx);
        let at = |i: usize| &self.hunks[order[i]];
        let in_file = |i: usize| file.as_ref().is_some_and(|f| at(i).path == f.as_ref());
        let current = self.review_change.and_then(|(line, modified)| (0..order.len()).find(|&i| in_file(i) && at(i).line == line && at(i).modified == modified));
        let next = match current {
            Some(i) if forward => (i + 1) % order.len(),
            Some(i) => (i + order.len() - 1) % order.len(),
            // Gone (reverted) or none yet: from where it was in its file, else
            // from the file at the top.
            None => {
                let near = self.review_change.and_then(|(line, _)| match forward {
                    true => (0..order.len()).find(|&i| in_file(i) && at(i).line >= line),
                    false => (0..order.len()).rev().find(|&i| in_file(i) && at(i).line < line),
                });
                near.or_else(|| (0..order.len()).find(|&i| in_file(i))).unwrap_or(0)
            }
        };
        let hunk = self.hunks[order[next]].clone();
        self.select_change(&hunk, true, cx);
    }

    /// The change of `path` at or after `line` (else its last), as the
    /// one at hand, in view.
    pub(super) fn show_change_at(&mut self, path: &str, line: u32, cx: &mut Context<Self>) -> bool {
        let found = {
            let hunks = self.hunks_in(path);
            hunks.iter().map(|&i| &self.hunks[i]).find(|h| h.line >= line).or_else(|| hunks.last().map(|&i| &self.hunks[i])).cloned()
        };
        match found {
            Some(hunk) => {
                self.select_change(&hunk, true, cx);
                true
            }
            None => false,
        }
    }

    /// Marks `hunk` as the change at hand, beside its lines: what is
    /// selected stays selected.
    fn select_change(&mut self, hunk: &git::Hunk, scroll: bool, cx: &mut Context<Self>) {
        let range = change_range(hunk);
        self.diff.update(cx, |d, cx| {
            if scroll {
                d.scroll_to_line_in_view(DiffLinePosition::new(range.path().clone(), range.side(), range.start()), cx);
            }
            d.set_current_lines(Some(range), cx);
        });
        self.review_file = Some(hunk.path.clone().into());
        self.review_change = Some((hunk.line, hunk.modified));
        cx.notify();
    }

    /// The next or previous file, or the next one not viewed (`unviewed`).
    fn step_file(&mut self, forward: bool, unviewed: bool, cx: &mut Context<Self>) {
        let files = self.shown_files(cx);
        if files.is_empty() {
            return;
        }
        let current = self.review_file(cx).and_then(|f| files.iter().position(|p| *p == f));
        let viewed = |path: &str| unviewed && self.task.upgrade().is_some_and(|t| t.read(cx).viewed_in(self.scope, path));
        let count = files.len();
        let target = (1..=count)
            .map(|step| match (current, forward) {
                (Some(i), true) => (i + step) % count,
                (Some(i), false) => (i + count - step % count) % count,
                (None, _) => step - 1,
            })
            .find(|&i| !viewed(&files[i]));
        let Some(target) = target else { return };
        let path = files[target].clone();
        self.diff.update(cx, |d, cx| d.scroll_to_file(&path, cx));
        self.review_file = Some(path.clone());
        self.review_change = None;
        match self.hunks_in(&path).first().map(|&i| self.hunks[i].clone()) {
            Some(hunk) if !self.diff.read(cx).is_file_collapsed(&path) => self.select_change(&hunk, false, cx),
            _ => self.diff.update(cx, |d, cx| d.set_current_lines(None, cx)),
        }
        cx.notify();
    }

    /// V: the file viewed (it folds) and on to the next one not viewed; or
    /// not viewed any more, staying.
    fn toggle_file_viewed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.review_file(cx) else { return };
        self.toggle_viewed_of(path, window, cx);
    }

    /// `path` viewed and on to the next file not viewed, or not viewed any
    /// more: V on the file in hand, a click on a file's Viewed.
    pub(super) fn toggle_viewed_of(&mut self, path: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.review_file = Some(path.clone());
        let (task, view, scope) = (self.task.clone(), cx.weak_entity(), self.scope);
        // The task updates this view as it folds the file.
        window.defer(cx, move |_, cx| {
            let Ok(viewed) = task.update(cx, |t, cx| {
                t.toggle_viewed_in(scope, &path, cx);
                t.viewed_in(scope, &path)
            }) else {
                return;
            };
            if viewed {
                let _ = view.update(cx, |c, cx| c.step_file(true, true, cx));
            }
        });
    }

    fn act_on_change(&mut self, revert: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hunk) = self.review_hunk(cx) else { return };
        if !revert && self.scope != DiffScope::Uncommitted || self.scope.of_then() {
            return;
        }
        let staged = self.staged.contains(&staged_key(&hunk.path, &hunk.changes)) || self.task.upgrade().is_some_and(|task| task.read(cx).ticked(&hunk.path));
        let task = self.task.clone();
        window.defer(cx, move |window, cx| {
            let _ = task.update(cx, |t, cx| match revert {
                true => t.revert_hunk(hunk, window, cx),
                false => t.stage_hunk(hunk, !staged, window, cx),
            });
        });
    }

    fn comment_on_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hunk) = self.review_hunk(cx) else { return self.comment_selection(window, cx) };
        let mut note = self.note_for(&change_range(&hunk), cx);
        // Its own lines, removed ones too, rather than the file's.
        let sign = if hunk.modified { '+' } else { '-' };
        note.code = hunk.changes.lines().filter_map(|l| l.strip_prefix(sign)).collect::<Vec<_>>().join("\n");
        self.ask_comment(note, window, cx);
    }
}

impl Render for ChangesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Split or unified is one choice for every task's Changes, kept over a restart.
        let wanted = if crate::state::with_settings(|s| s.diff_unified) { DiffMode::Unified } else { DiffMode::Split };
        if self.diff.read(cx).mode() != wanted {
            self.diff.update(cx, |d, cx| d.set_mode(wanted, cx));
        }
        let mode = wanted;
        let look = crate::style::look();
        let empty = self.diff.read(cx).files().is_empty();
        // Its own drawing, not the task's: the task can be read.
        let of_task = if look.tab_heads { OfTask::default() } else { self.task.upgrade().map(|task| task.read(cx).changes_told()).unwrap_or_default() };
        v_flex()
            .size_full()
            // Air: the sidebar's darker ground, the toolbar and the files' frames lighter on it.
            .when(look.plates, |view| view.bg(crate::theme::air_ground(cx)))
            // Air: the toolbar is the head of its tab, in the pane's card (`render_head`).
            .when(!look.tab_heads, |view| view.child(self.render_toolbar(mode, of_task, cx)).children(self.render_review(cx)))
            .when(self.scope == DiffScope::Step, |view| view.children(self.render_step_head(cx)))
            .when(self.scope == DiffScope::Commit, |view| view.children(self.render_commit_head(cx)))
            .child(div().id("changes-diff").key_context("Changes").relative().flex_1().min_h_0()
                .when(self.outdated, |this| this.opacity(0.5))
                // Air: the files' frames off the edges, as far as the pane's card is, as the sidebar's blocks are off its edge.
                .when(look.plates, |diff| diff.pl(self.insets.get().0).pr(self.insets.get().1))
                .child(crate::zoom::wheel(crate::zoom::Kind::Changes))
                .on_action(cx.listener(|this, _: &NextChange, _, cx| this.step_change(true, cx)))
                .on_action(cx.listener(|this, _: &PrevChange, _, cx| this.step_change(false, cx)))
                .on_action(cx.listener(|this, _: &NextChangedFile, _, cx| this.step_file(true, false, cx)))
                .on_action(cx.listener(|this, _: &PrevChangedFile, _, cx| this.step_file(false, false, cx)))
                .on_action(cx.listener(|this, _: &ToggleFileViewed, window, cx| this.toggle_file_viewed(window, cx)))
                .on_action(cx.listener(|this, _: &StageChange, window, cx| this.act_on_change(false, window, cx)))
                .on_action(cx.listener(|this, _: &RevertChange, window, cx| this.act_on_change(true, window, cx)))
                .on_action(cx.listener(|this, _: &CommentOnChange, window, cx| this.comment_on_change(window, cx)))
                .on_action(cx.listener(|this, _: &JumpToSource, window, cx| this.jump_to_source(window, cx)))
                .on_action(cx.listener(|this, _: &NextPiece, _, cx| this.step_piece(true, cx)))
                .on_action(cx.listener(|this, _: &PrevPiece, _, cx| this.step_piece(false, cx)))
                .on_action(cx.listener(|this, _: &SendDiffToAgent, window, cx| this.send_selection(window, cx)))
                .on_action(cx.listener(|this, _: &CommentOnDiff, window, cx| this.comment_selection(window, cx)))
                .context_menu(|menu, _, _| {
                    menu.menu("Copy", Box::new(gpui_kit::component::input::Copy))
                        .separator()
                        .menu("Comment on selected lines…", Box::new(CommentOnDiff))
                        .menu("Send selected lines to Agent", Box::new(SendDiffToAgent))
                })
                .map(|this| {
                if empty {
                    this.flex()
                        .items_center()
                        .justify_center()
                        .text_color(cx.theme().muted_foreground)
                        .child(match self.scope {
                            DiffScope::Uncommitted => "No uncommitted changes",
                            DiffScope::Branch => "The branch changes nothing",
                            DiffScope::Step => "No step chosen, or it changed nothing",
                            DiffScope::Commit => "No commit chosen, or it changed nothing",
                            DiffScope::Since => "Nothing new since the review was read to",
                        })
                } else {
                    let notes = Rc::new(self.review.clone());
                    // A note made By commit is on that commit's lines: shown there alone, and only those there.
                    let of_commit = self.shown_commit(cx).map(|c| format!("{} {}", c.short, c.subject));
                    let here = move |n: &crate::state::ReviewNote| match &of_commit {
                        Some(commit) => n.commit == *commit,
                        None => n.commit.is_empty(),
                    };
                    let (threads, thread_task) = (self.pr_threads.clone(), self.task.clone());
                    let view = cx.weak_entity();
                    let add_view = cx.weak_entity();
                    let staging = self.scope == DiffScope::Uncommitted;
                    let files = self.diff.clone();
                    this.child(with_file_list(
                        &files,
                        "changes-file-list",
                        marked(Diff::new(&self.diff))
                            .binary_content({
                                // Uncommitted or the branch: the after side of a change not staged is the worktree's file.
                                let root = self.root.clone();
                                move |file, split, window, cx| crate::image_diff::render(file, split, &root, true, window, cx)
                            })
                            .annotations(
                                notes
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, n)| here(n))
                                    .map(|(i, n)| {
                                        DiffAnnotation::line(("review-note", i), note_at(n))
                                    })
                                    // The request's threads, on the worktree's side: every scope's newer one.
                                    .chain(threads.threads.iter().zip(&threads.lines).enumerate().filter_map(|(i, (t, line))| {
                                        let (line, _) = (*line)?;
                                        Some(DiffAnnotation::line(("pr-thread", i), DiffLinePosition::new(t.path.clone(), DiffSide::Modified, line as usize)))
                                    }))
                                    .collect::<Vec<_>>(),
                            )
                            .render_annotation(move |annotation, _, cx| {
                                let (kind, i) = match annotation.id() {
                                    ElementId::NamedInteger(kind, i) => (kind.as_ref(), *i as usize),
                                    _ => ("", usize::MAX),
                                };
                                if kind == "pr-thread" {
                                    let Some(thread) = threads.threads.get(i) else { return div().into_any_element() };
                                    let changed = threads.lines.get(i).copied().flatten().is_some_and(|(_, changed)| changed);
                                    return div().mx_2().my_1().child(super::pr::render_thread(thread, i, changed, &thread_task, None, cx)).into_any_element();
                                }
                                let text = notes.get(i).map(|n| n.text.clone()).unwrap_or_default();
                                let state = notes.get(i).and_then(|n| note_state(n, cx));
                                let author = notes.get(i).and_then(note_author);
                                let proposed = notes.get(i).is_some_and(|n| n.proposed);
                                let view = view.clone();
                                let theme = cx.theme();
                                // Air: a plate of its own in the file's frame, framed as the cards are, the
                                // sidebar's stripe at its left and the mark of a note before the words.
                                let look = crate::style::look();
                                h_flex()
                                    .map(|note| match look.plates {
                                        true => note
                                            .relative()
                                            .items_start()
                                            .mx(px(8.))
                                            .my(px(6.))
                                            .pl(px(14.))
                                            .pr(px(6.))
                                            .py(px(7.))
                                            .gap(px(8.))
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(theme.foreground.opacity(0.14))
                                            .bg(theme.background.blend(theme.foreground.opacity(0.05)))
                                            .child(div().absolute().left(px(4.)).top(px(7.)).bottom(px(7.)).w(px(3.)).rounded_full().bg(theme.primary))
                                            .child(svg().path("side-icons/message-square.svg").size(px(14.)).flex_none().mt(px(3.)).text_color(theme.muted_foreground)),
                                        false => note.mx_2().my_1().px_3().py_1p5().gap_2().rounded_md().border_l_2().border_color(theme.primary).bg(theme.secondary),
                                    })
                                    .text_sm()
                                    // What became of it under its words, which keep the width.
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .children(author.map(|author| div().text_xs().text_color(theme.muted_foreground).child(author)))
                                            .child(text)
                                            .children(state.map(|(state, color)| div().text_xs().text_color(color).child(state))),
                                    )
                                    .children(proposed.then(|| {
                                        let view = view.clone();
                                        keep_button(("review-note-keep", i), move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                            let _ = view.update(cx, |c, cx| c.keep_note(i, cx));
                                        })
                                    }))
                                    .child(Button::new(("review-note-remove", i)).xsmall().ghost().label(if proposed { "Drop" } else { "×" }).tooltip(if proposed { "Not kept: gone" } else { "Done with it" }).on_click(move |_, _, cx| {
                                        let _ = view.update(cx, |c, cx| {
                                            if i < c.review.len() {
                                                c.review.remove(i);
                                            }
                                            cx.notify();
                                        });
                                    }))
                                    .into_any_element()
                            })
                            .on_add_annotation(move |range, window, cx| {
                                let _ = add_view.update(cx, |c, cx| {
                                    let note = c.note_for(range, cx);
                                    c.ask_comment(note, window, cx);
                                });
                            })
                            .code_font_size(crate::zoom::size(crate::zoom::Kind::Changes, cx))
                            .line_number(true)
                            .render_header_suffix({
                                let (root, task, lines, changes) = (self.root.clone(), self.task.clone(), self.first_lines.clone(), cx.weak_entity());
                                // The review notes on each file: few, counted again as they are drawn.
                                let mut notes: HashMap<String, usize> = HashMap::new();
                                for note in &self.review {
                                    *notes.entry(note.path.clone()).or_default() += 1;
                                }
                                move |file, _, cx| {
                                    let count = notes.get(file.path().as_ref()).copied().unwrap_or(0);
                                    h_flex()
                                        .gap_2()
                                        .when(count > 0, |row| {
                                            row.child(div().text_xs().text_color(cx.theme().muted_foreground).child(match count {
                                                1 => "1 note".to_string(),
                                                _ => format!("{count} notes"),
                                            }))
                                        })
                                        // Branch too: reviewing a branch is where it is wanted most.
                                        .child(viewed_checkbox(&task, &changes, file, cx))
                                        .child(open_file_button(&root, &task, file, &lines))
                                }
                            })
                            .render_header_status({
                                let task = self.task.clone();
                                // A step's files are of then: what git says of them now is not.
                                let now = !self.scope.of_then();
                                move |file, _, cx| {
                                    let task = task.upgrade().filter(|_| now)?;
                                    let untracked = task.read(cx).file_states.get(file.path().as_ref()).is_some_and(|s| s.change == git::Change::Untracked);
                                    untracked.then(|| SharedString::new_static("Untracked"))
                                }
                            })
                            // What can be done with each change alone, on the row of its hunk.
                            .render_hunk_suffix({
                                // A step's changes are of then: none is reverted or staged from here.
                                let then = self.scope.of_then();
                                let (hunks, hunks_of, task, in_index) = (if then { Rc::default() } else { self.hunks.clone() }, if then { Rc::default() } else { self.hunks_of.clone() }, self.task.clone(), self.staged.clone());
                                move |file, original, modified, _, cx| {
                                    let ticked = task.upgrade().is_some_and(|task| task.read(cx).ticked(file.path()));
                                    hunk_actions(file, original, modified, &hunks, &hunks_of, &task, &in_index, ticked, staging)
                                }
                            })
                            .on_line_click({
                                let (root, task) = (self.root.clone(), self.task.clone());
                                move |position, event, window, cx| {
                                    // Ctrl+click opens; a plain click stays in the review.
                                    if !event.modifiers().secondary(cx) {
                                        return;
                                    }
                                    let path = root.join(position.path().as_ref());
                                    let line = position.line().saturating_sub(1) as u32;
                                    let task = task.clone();
                                    // After the click is done with the diff, which
                                    // opening the file may give other files.
                                    window.defer(cx, move |window, cx| {
                                        let _ = task.update(cx, |task, cx| task.open_file(path, line, window, cx));
                                    });
                                }
                            })
                            // Unwrapped split puts the new side past the right edge
                            // when any line is long, so split always wraps.
                            .soft_wrap(mode == DiffMode::Split),
                        cx,
                    ))
                }
            }))
    }
}

/// What a staged change is known by: its file and its lines, hashed. The
/// staged patch is not kept a second time for it.
pub(super) fn staged_key(path: &str, changes: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (path, changes).hash(&mut hasher);
    hasher.finish()
}

/// The first and last line a change covers on the side `line` is on.
/// The lines of a change, on the side it has them.
fn change_range(hunk: &git::Hunk) -> DiffLineRange {
    let (first, last) = change_lines(hunk);
    let side = if hunk.modified { DiffSide::Modified } else { DiffSide::Original };
    DiffLineRange::new(hunk.path.clone(), side, first as usize, last as usize)
}

pub(super) fn change_lines(hunk: &git::Hunk) -> (u32, u32) {
    let sign = if hunk.modified { '+' } else { '-' };
    let count = hunk.changes.lines().filter(|l| l.starts_with(sign)).count().max(1) as u32;
    (hunk.line.saturating_sub(count - 1), hunk.line)
}

/// Revert and Stage for the changes in one hunk of the diff: buttons for
/// the one change it has, menus naming their lines for several.
fn hunk_actions(
    file: &DiffFile,
    original: std::ops::Range<usize>,
    modified: std::ops::Range<usize>,
    hunks: &Rc<Vec<git::Hunk>>,
    hunks_of: &HashMap<String, Vec<usize>>,
    task: &WeakEntity<TaskView>,
    in_index: &Rc<HashSet<u64>>,
    // All of the file goes into the commit, what came after it was staged too.
    ticked: bool,
    staging: bool,
) -> Option<AnyElement> {
    use gpui_kit::component::menu::PopupMenuItem;
    let inside: Vec<usize> = hunks_of
        .get(file.path().as_ref())?
        .iter()
        .copied()
        .filter(|&i| {
            let h = &hunks[i];
            (if h.modified { &modified } else { &original }).contains(&(h.line as usize))
        })
        .collect();
    let &first = inside.first()?;
    let is_staged = |h: &git::Hunk| ticked || in_index.contains(&staged_key(&h.path, &h.changes));
    const REVERT_TIP: &str = "Take this change back; the rest of the file stays (Undo follows)";
    let mut row = h_flex().flex_none().gap_0p5();
    if inside.len() == 1 {
        let hunk = hunks[first].clone();
        let staged = is_staged(&hunk);
        let (revert, stage, staged_hunk) = (task.clone(), task.clone(), hunk.clone());
        row = row.child(Button::new(("hunk-revert", first)).xsmall().ghost().label("↺ Revert").tooltip(REVERT_TIP).on_click(move |_, window, cx| {
            let _ = revert.update(cx, |t, cx| t.revert_hunk(hunk.clone(), window, cx));
        }));
        if staging {
            let (label, tip) = if staged { ("− Unstage", "Take this change out of what is staged") } else { ("+ Stage", "Stage this change alone") };
            row = row.child(Button::new(("hunk-stage", first)).xsmall().ghost().label(label).tooltip(tip).on_click(move |_, window, cx| {
                let _ = stage.update(cx, |t, cx| t.stage_hunk(staged_hunk.clone(), !staged, window, cx));
            }));
        }
        return Some(row.into_any_element());
    }
    let named = |h: &git::Hunk| match change_lines(h) {
        (a, b) if a == b => format!("Line {b}"),
        (a, b) => format!("Lines {a}–{b}"),
    };
    let (revert_hunks, revert_task) = (hunks.clone(), task.clone());
    let revert_inside = inside.clone();
    row = row.child(Button::new(("hunk-revert", first)).xsmall().ghost().label("↺ Revert ▾").tooltip("Take one of the changes here back; the rest of the file stays (Undo follows)").dropdown_menu(
        move |mut menu, _, _| {
            for &i in &revert_inside {
                let (hunk, task) = (revert_hunks[i].clone(), revert_task.clone());
                menu = menu.item(PopupMenuItem::new(named(&hunk)).on_click(move |_, window, cx| {
                    let _ = task.update(cx, |t, cx| t.revert_hunk(hunk.clone(), window, cx));
                }));
            }
            menu
        },
    ));
    if staging {
        let (stage_hunks, stage_task, in_index) = (hunks.clone(), task.clone(), in_index.clone());
        row = row.child(Button::new(("hunk-stage", first)).xsmall().ghost().label("Stage ▾").tooltip("Stage or unstage one of the changes here alone").dropdown_menu(move |mut menu, _, _| {
            for &i in &inside {
                let (hunk, task) = (stage_hunks[i].clone(), stage_task.clone());
                let staged = ticked || in_index.contains(&staged_key(&hunk.path, &hunk.changes));
                let label = format!("{} {}", if staged { "Unstage" } else { "Stage" }, named(&hunk).to_lowercase());
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let _ = task.update(cx, |t, cx| t.stage_hunk(hunk.clone(), !staged, window, cx));
                }));
            }
            menu
        }));
    }
    Some(row.into_any_element())
}

/// A dialog asking for a few lines: `button` (its id and label) gives them
/// to `send`, trimmed and never empty, as Ctrl+Enter does (Cmd+Enter on
/// macOS, and Ctrl+Enter there too); Enter is a new line.
pub(super) fn ask_text<T: 'static>(
    title: String,
    placeholder: &'static str,
    button: (&'static str, &'static str),
    send: impl Fn(&mut T, String, &mut Window, &mut Context<T>) + 'static,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let send = Rc::new(send);
    let input = cx.new(|cx| gpui_kit::component::input::TextareaState::new(window, cx).auto_grow(3, 12).placeholder(placeholder));
    // Runs inside the entity's update, so it cannot go through `add`.
    let on_enter = {
        let send = send.clone();
        move |this: &mut T, input: &Entity<gpui_kit::component::input::TextareaState>, event: &InputEvent, window: &mut Window, cx: &mut Context<T>| {
            let InputEvent::PressEnter { secondary: true, .. } = event else { return };
            let text = input.read(cx).value().trim().to_string();
            if !text.is_empty() {
                send(this, text, window, cx);
                window.close_dialog(cx);
            }
        }
    };
    let listening = Rc::new(cx.subscribe_in(&input, window, on_enter));
    let view = cx.weak_entity();
    let focused = Rc::new(std::cell::Cell::new(false));
    let (button_id, button_label) = button;
    window.open_dialog(cx, move |dialog, _, cx| {
        let (input, view, focused, send) = (input.clone(), view.clone(), focused.clone(), send.clone());
        let _ = &listening;
        let muted = cx.theme().muted_foreground;
        let shown = input.clone();
        let add = move |window: &mut Window, cx: &mut App| {
            let text = input.read(cx).value().trim().to_string();
            if text.is_empty() {
                return;
            }
            let _ = view.update(cx, |this, cx| send(this, text, window, cx));
            window.close_dialog(cx);
        };
        let typed = add.clone();
        dialog
            .title(title.clone())
            .w(px(560.))
            .content(move |content, window, cx| {
                if !focused.replace(true) {
                    let input = shown.clone();
                    window.defer(cx, move |window, cx| input.read(cx).focus_handle(cx).focus(window, cx));
                }
                // macOS: Ctrl+Enter too, which the field leaves alone there.
                let typed = typed.clone();
                content.child(
                    div()
                        .on_key_down(move |event: &KeyDownEvent, window, cx| {
                            if cfg!(target_os = "macos") && event.keystroke.key == "enter" && event.keystroke.modifiers.control {
                                cx.stop_propagation();
                                typed(window, cx);
                            }
                        })
                        .child(gpui_kit::component::input::Textarea::new(&shown)),
                )
            })
            .footer(
                h_flex()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .child(div().text_xs().text_color(muted).child(crate::keys::label("Ctrl+Enter")))
                    .child(Button::new("ask-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new(button_id).primary().label(button_label).on_click(move |_, window, cx| add(window, cx))),
            )
    });
}

/// Who wrote a note, when not you: the task's reviewer, or its agent's
/// review; with how much it matters.
fn note_author(note: &crate::state::ReviewNote) -> Option<String> {
    let who = if !note.reviewer.is_empty() {
        format!("reviewer ({})", note.reviewer)
    } else if note.from_agent {
        "agent".to_string()
    } else {
        return None;
    };
    Some(if note.severity.is_empty() { who } else { format!("{who} · {}", note.severity) })
}

/// Send's words: how many go, or that a reviewer's findings go once kept.
fn send_label(open: usize, all: usize, proposed: bool) -> String {
    match open {
        0 if proposed => "Keep to send".to_string(),
        n if n == all => "Send to agent".to_string(),
        n => format!("Send {n} to agent"),
    }
}

/// Keep on a reviewer's finding: it goes with the next Send then.
fn keep_button(id: (&'static str, usize), on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Button {
    Button::new(id).xsmall().primary().label("Keep").tooltip("Kept: it goes to the agent with the next Send").on_click(on_click)
}

impl ChangesView {
    pub(super) fn keep_note(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(note) = self.review.get_mut(i) {
            note.proposed = false;
        }
        cx.notify();
    }
}

/// What became of a comment sent to the agent, in the theme's colors: the
/// accent when it asks you to look.
fn note_state(note: &crate::state::ReviewNote, cx: &App) -> Option<(&'static str, Hsla)> {
    let (muted, look) = (cx.theme().muted_foreground, cx.theme().primary);
    match (note.sent, note.changed) {
        (0, _) => None,
        (_, None) => Some(("sent", muted)),
        (_, Some(true)) => Some(("changed: look again", look)),
        (_, Some(false)) => Some(("still open: goes with the next Send", muted)),
    }
}

/// Files marked viewed in each scope, and what is folded in Changes.
#[derive(Default)]
pub(super) struct Viewed {
    /// Changed files you marked viewed, with their diff's hash then: a new
    /// change to one unmarks it.
    pub(super) viewed: BTreeMap<String, u64>,
    /// The same of the branch's diff, its hashes those of `branch_keys`.
    pub(super) branch_viewed: BTreeMap<String, u64>,
    /// The same of the diff since the review, for as long as the window is open.
    pub(super) since_viewed: BTreeMap<String, u64>,
    /// The files of the diff folded for being viewed, with the version of
    /// them that was; none for one unfolded when it changed after.
    pub(super) folded_viewed: HashMap<String, Option<u64>>,
    /// Folders folded in the Changes tree, as "staged:dir" / "changes:dir".
    pub(super) folded_changes: HashSet<String>,
    /// Files ticked whole for the next commit: changed after, they are staged again when it is made.
    pub(super) ticked: BTreeSet<String>,
}
