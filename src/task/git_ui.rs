use super::*;

#[derive(Clone, Copy, PartialEq)]
pub enum GitCommand {
    Commit,
    WriteMessage,
    Stash,
    Push,
    PullRequest,
    Fetch,
    Pull,
    Rebase,
    /// The stash put away last comes back, and is dropped.
    Unstash,
}

impl GitCommand {
    pub const ALL: [GitCommand; 9] = [Self::Commit, Self::WriteMessage, Self::Stash, Self::Push, Self::PullRequest, Self::Fetch, Self::Pull, Self::Rebase, Self::Unstash];
}

/// A row of the Changes panel. They are all as high as one another, so
/// that only those in view are laid out.
pub(super) enum ChangeRow {
    Head { staged: bool, title: String },
    /// The heading of a section's files of a kind put apart (tests', translations'): how many.
    Apart { kind: Kind, count: usize, tick: Tick },
    Nothing,
    /// `group`: the kind of the heading it is under, Code above them all.
    Dir { path: String, label: String, depth: usize, in_staged: bool, folded: bool, group: Kind, tick: Tick },
    File { ix: usize, depth: usize, in_staged: bool },
    StashHead,
    Stash(usize),
}

/// A file's row with its buttons is 26.5 high.
pub(super) const CHANGE_ROW: f32 = 27.;

/// The ways to ignore `path`: in `.gitignore`, which the team shares, or
/// only in this clone (`info/exclude`).
pub(super) fn ignore_submenu(view: WeakEntity<TaskView>, path: String, folder: bool) -> impl Fn(gpui_kit::component::menu::PopupMenu, &mut Window, &mut Context<gpui_kit::component::menu::PopupMenu>) -> gpui_kit::component::menu::PopupMenu + 'static {
    use gpui_kit::component::menu::PopupMenuItem;
    move |mut menu, _, _| {
        let patterns = git::ignore_patterns(&path, folder);
        let places = [
            (git::IgnoreIn::Shared, "In .gitignore, for everyone"),
            (git::IgnoreIn::Local, "Just for me, in this repository"),
            (git::IgnoreIn::Everywhere, "In all my repositories"),
        ];
        for (ix, (place, heading)) in places.into_iter().enumerate() {
            if ix > 0 {
                menu = menu.separator();
            }
            menu = menu.label(heading);
            // A path of one repository means nothing in the others.
            for (label, pattern, _) in patterns.iter().filter(|(_, _, this_only)| !(*this_only && place == git::IgnoreIn::Everywhere)) {
                let (view, pattern) = (view.clone(), pattern.clone());
                menu = menu.item(PopupMenuItem::new(label.clone()).on_click(move |_, window, cx| {
                    let pattern = pattern.clone();
                    let _ = view.update(cx, |t, cx| t.run_action("Ignore", move |root| git::ignore(&root, &pattern, place), After::Nothing, window, cx));
                }));
            }
        }
        menu
    }
}

/// What a git action does once it went well, besides telling its result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum After {
    Nothing,
    /// Opens the address it printed (a pull request's).
    OpenLink,
    /// The commit box made empty again, amend off.
    ResetCommitBox,
    /// The message of a commit taken back, put in the box to make it again.
    MessageBack,
    /// A worktree came, or this one is on another branch: the tasks' list follows.
    Worktrees,
}

/// Whether a file, or all of a folder, goes into the commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tick {
    No,
    Partly,
    Whole,
}

impl Tick {
    /// Of several files together.
    pub(super) fn with(self, other: Self) -> Self {
        if self == other { self } else { Self::Partly }
    }
}

/// The boxes are a column of their own at the panel's edge, whatever the depth: the tree is this much to the right.
const TICKS: f32 = 20.;

/// A box to tick, as high as its row: what is around it is it too.
pub(super) fn tick_box(id: ElementId, tick: Tick, tip: String, disabled: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let filled = tick != Tick::No;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(disabled, |cell| cell.opacity(0.5))
        .child(
            div()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .border_1()
                .border_color(if filled { theme.primary } else { theme.muted_foreground })
                .when(filled, |b| {
                    let mark = if tick == Tick::Whole { "side-icons/check.svg" } else { "side-icons/minus.svg" };
                    b.bg(theme.primary).child(svg().path(mark).size(px(11.)).text_color(theme.primary_foreground))
                }),
        )
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
}

impl TaskView {
    /// The Changes panel has what is staged and what is not as two lists, rather than one with a box before each
    /// file. A chat's too: nothing of it is committed.
    pub(super) fn two_lists(&self) -> bool {
        self.chat || crate::state::with_settings(|s| s.changes_staged_lists)
    }

    /// The box of every file, in the panel's title.
    pub(super) fn render_tick_all(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.diffs.files.is_empty() {
            return None;
        }
        let tick = self.diffs.files.iter().filter(|f| !self.in_conflict(&f.path)).map(|f| self.tick_of(&f.path)).reduce(Tick::with).unwrap_or(Tick::No);
        let tip = if tick == Tick::Whole { "Leave every file out of the commit" } else { "Take every file into the commit" };
        let all = tick_box("tick-all".into(), tick, tip.to_string(), self.job.busy.is_some(), cx).w(px(12. + TICKS)).h_full().on_click(cx.listener(move |this, _, window, cx| {
            this.tick_all_of(|_| true, tick != Tick::Whole, window, cx)
        }));
        Some(all.test_support().into_any_element())
    }

    /// Ticked whole, and so committed as it is by then, whatever of it is staged.
    pub(super) fn ticked(&self, path: &str) -> bool {
        !self.two_lists() && self.seen.ticked.contains(path)
    }

    fn ticked_paths(&self) -> Vec<String> {
        if self.two_lists() { Vec::new() } else { self.seen.ticked.iter().cloned().collect() }
    }

    pub(super) fn tick_of(&self, path: &str) -> Tick {
        let state = self.state_of(path);
        // The name it had, whose deletion goes with it: not when that is staged nowhere and is no change.
        let before = self.diffs.renamed.get(path).filter(|was| self.file_states.contains_key(was.as_str()) || self.job.ticking.contains_key(was.as_str())).map(|was| self.state_of(was));
        match state {
            _ if self.in_conflict(path) => Tick::No,
            git::FileState { staged: false, .. } => Tick::No,
            _ if self.ticked(path) => Tick::Whole,
            git::FileState { unstaged: true, .. } => Tick::Partly,
            _ if before.is_some_and(|before| before.unstaged) => Tick::Partly,
            _ => Tick::Whole,
        }
    }

    /// Both sides changed it: git has it as staged and not, and staging it says it is resolved. That is for its own
    /// box alone, not for one of many files.
    fn in_conflict(&self, path: &str) -> bool {
        !self.job.ticking.contains_key(path) && self.file_states.get(path).is_some_and(|state| state.change == git::Change::Conflict)
    }

    /// The box of a folder, a heading or the panel.
    fn tick_all_of(&mut self, under: impl Fn(&ChangedFile) -> bool, stage: bool, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.diffs.files.iter().filter(|f| under(f) && !self.in_conflict(&f.path)).map(|f| f.path.to_string()).collect();
        self.tick(paths, stage, window, cx)
    }

    /// Does it once git has the boxes ticked: both write its index. One thing waits, as one runs at a time.
    pub(super) fn after_ticks(&mut self, act: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        self.job.after_ticks.get_or_insert(Box::new(act));
    }

    /// Ticks files or takes their ticks away: shown at once, git told after, one time after another, so several
    /// can be ticked in a row.
    pub(super) fn tick(&mut self, paths: Vec<String>, stage: bool, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() || self.job.busy.is_some() {
            return;
        }
        self.save_all_now(cx);
        let before: Vec<String> = paths.iter().filter_map(|path| self.diffs.renamed.get(path).cloned()).collect();
        let paths = [paths, before].concat();
        for path in &paths {
            if stage {
                self.seen.ticked.insert(path.clone());
            } else {
                self.seen.ticked.remove(path);
            }
            self.job.ticking.insert(path.clone(), stage);
        }
        self.job.ticks += 1;
        self.job.to_tick.push_back((paths, stage));
        cx.emit(TaskEvent::Changed);
        cx.notify();
        if std::mem::replace(&mut self.job.tick_runs, true) {
            return;
        }
        let root = self.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(Some((paths, stage))) = this.update(cx, |this, _| this.job.to_tick.pop_front()) {
                let (root, told) = (root.clone(), paths.clone());
                let result = cx.background_spawn(crate::procs::on_thread(move || if stage { git::stage_rest(&root, &paths) } else { git::unstage(&root, &paths) })).await;
                let _ = this.update(cx, |this, cx| {
                    if let Err(error) = result {
                        for path in &told {
                            this.job.ticking.remove(path);
                            this.seen.ticked.remove(path);
                        }
                        this.job.after_ticks = None;
                        this.job.action = Some((false, format!("{}: {error}", if stage { "Stage" } else { "Unstage" })));
                        cx.notify();
                    }
                });
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.job.tick_runs = false;
                this.job.ticks += 1;
                let _ = this.refresh_tx.try_send(());
                if let Some(act) = this.job.after_ticks.take() {
                    act(this, window, cx);
                }
            });
        })
        .detach();
    }

    /// Git was read after the last tick: what it says is what is shown, and a file staged no more (committed, or
    /// taken out by someone else) is not ticked.
    pub(super) fn ticks_read(&mut self, cx: &mut Context<Self>) {
        if !self.job.ticking.is_empty() {
            self.job.ticking.clear();
            cx.notify();
        }
        if self.two_lists() {
            self.seen.ticked.clear();
        }
        let states = &self.file_states;
        self.seen.ticked.retain(|path| states.get(path).is_some_and(|state| state.staged));
    }

    /// The files that go in part, over the message: with a click they go whole.
    fn render_partly(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.two_lists() {
            return None;
        }
        let count = self.diffs.files.iter().filter(|f| self.tick_of(&f.path) == Tick::Partly).count();
        (count > 0).then(|| {
            h_flex()
                .gap_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(div().flex_1().min_w_0().child(if count == 1 { "1 file goes in part".to_string() } else { format!("{count} files go in part") }))
                .child(Button::new("tick-whole").xsmall().outline().label("Take whole").disabled(self.job.busy.is_some()).tooltip("Commit all that changed in them, not only what is staged").on_click(cx.listener(|this, _, window, cx| {
                    let paths = this.diffs.files.iter().filter(|f| this.tick_of(&f.path) == Tick::Partly).map(|f| f.path.to_string()).collect();
                    this.tick(paths, true, window, cx)
                })))
        })
    }

    pub(super) fn staged_paths(&self) -> Vec<String> {
        self.diffs.files.iter().filter(|f| self.state_of(&f.path).staged).map(|f| f.path.to_string()).collect()
    }

    pub(super) fn state_of(&self, path: &str) -> git::FileState {
        let state = self.file_states.get(path).copied().unwrap_or(git::FileState { staged: false, unstaged: true, ..Default::default() });
        match self.job.ticking.get(path) {
            Some(&stage) => git::FileState { staged: stage, unstaged: !stage, ..state },
            None => state,
        }
    }

    pub(super) fn render_commit_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let staged = self.staged_paths().len();
        let b = &self.branch_info;
        let busy = self.job.busy.is_some();
        let amend = self.job.amend.is_some();
        let (push_label, push_tip) = if !b.has_origin {
            ("Push".to_string(), "No remote named origin")
        } else if b.upstream.is_none() {
            ("Publish".to_string(), "Push the branch to origin and track it")
        } else if b.ahead > 0 {
            (format!("Push ↑{}", b.ahead), "Push the commits to the upstream")
        } else {
            ("Push".to_string(), "Nothing to push")
        };
        // Status above the message box: the box is pinned to the bottom, so
        // nothing below it moves when a status shows up.
        v_flex()
            .flex_none()
            .gap_1p5()
            .p_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .children(self.diffs.conflict_marked.iter().map(|(path, line)| {
                let (open, line) = (self.root.join(path), line.saturating_sub(1));
                div()
                    .id(SharedString::from(format!("marked-{path}")))
                    .text_xs()
                    .text_color(crate::theme::signals(cx).bad)
                    .cursor_pointer()
                    .child(format!("⚠ conflict left in {path}:{}", line + 1))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_file(open.clone(), line, window, cx)))
            }))
            .children(self.render_partly(cx))
            .when_some(self.job.busy, |this, label| {
                this.child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!("{label}…")))
            })
            .when_some(self.job.action.clone().filter(|_| !busy), |this, (ok, message)| {
                this.child(
                    h_flex()
                        .gap_1()
                        .items_start()
                        // All of it: what git says first is seldom why.
                        .child(div().flex_1().min_w_0().child(crate::copying::message("git-action-message", message.trim().to_string(), if ok { crate::theme::signals(cx).good } else { crate::theme::signals(cx).bad }, cx)))
                        .when(self.job.discard_undo.is_some(), |row| {
                            row.child(
                                Button::new("undo-discard")
                                    .xsmall()
                                    .outline()
                                    .label("Undo")
                                    .on_click(cx.listener(|this, _, window, cx| this.undo_discard(window, cx))),
                            )
                        })
                        .child(
                            Button::new("dismiss-action")
                                .xsmall()
                                .ghost()
                                .label("×")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.job.action = None;
                                    this.job.discard_undo = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                h_flex()
                    .gap_1()
                    .items_start()
                    // Write is over the box's corner while the pointer is on the box: one thing less beside it.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .relative()
                            .group("commit-box")
                            .child(gpui_kit::component::input::Textarea::new(&self.commit_input).small())
                            .child(
                                div().absolute().top_0p5().right_0p5().invisible().group_hover("commit-box", |d| d.visible()).child(
                                    Button::new("suggest-message")
                                        .xsmall()
                                        .ghost()
                                        .child(svg().path("side-icons/wand-sparkles.svg").size(px(14.)).text_color(cx.theme().muted_foreground))
                                        .disabled(!self.git_can(GitCommand::WriteMessage))
                                        .tooltip(if staged > 0 {
                                            "Write: the agent for quick questions writes the commit message for the staged changes, into the box"
                                        } else {
                                            "Write: the agent for quick questions writes the commit message for all the changes, into the box"
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| this.suggest_message(window, cx))),
                                ),
                            ),
                    )
                    .when(self.can_amend(), |row| {
                        let view = cx.weak_entity();
                        row.child(
                            gpui_kit::component::checkbox::Checkbox::new("amend")
                                .small()
                                .label("Amend")
                                .checked(amend)
                                .disabled(busy)
                                .tooltip("Fold this commit into the last one, which is not pushed yet")
                                .on_click(move |_, window, cx| {
                                    let _ = view.update(cx, |this, cx| this.toggle_amend(window, cx));
                                }),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("commit")
                            .small()
                            .outline()
                            .disabled(!self.git_can(GitCommand::Commit))
                            .label(match (amend, staged) {
                                (true, _) => "Amend".to_string(),
                                (false, 0) => "Commit all".to_string(),
                                (false, staged) => format!("Commit {staged}"),
                            })
                            .when(amend, |button| {
                                button.tooltip(if staged > 0 {
                                    "Replace the last commit: its changes, the staged ones and the message in the box"
                                } else {
                                    "Replace the last commit: its changes, all the changes here and the message in the box"
                                })
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx))),
                    )
                    .child(
                        Button::new("stash")
                            .small()
                            .ghost()
                            .disabled(!self.git_can(GitCommand::Stash))
                            .label("Stash")
                            .tooltip("Put everything not committed away, to bring back later; the message box names it")
                            .on_click(cx.listener(|this, _, window, cx| this.git_command(GitCommand::Stash, window, cx))),
                    )
                    .child(
                        Button::new("push")
                            .small()
                            .ghost()
                            .disabled(!self.git_can(GitCommand::Push))
                            .label(push_label)
                            .tooltip(push_tip)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.git_command(GitCommand::Push, window, cx);
                                crate::learn::used("push", window, cx);
                            })),
                    )
                    .child(
                        Button::new("pr")
                            .small()
                            .ghost()
                            .disabled(!self.git_can(GitCommand::PullRequest))
                            .label("PR")
                            .tooltip(if b.has_origin {
                                "Open this branch's pull request, creating it if needed"
                            } else {
                                "No remote named origin"
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.git_command(GitCommand::PullRequest, window, cx))),
                    ),
            )
    }

    pub(super) fn render_change_lists(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let staged: Vec<usize> = (0..self.diffs.files.len()).filter(|&i| self.state_of(&self.diffs.files[i].path).staged).collect();
        let unstaged: Vec<usize> = (0..self.diffs.files.len()).filter(|&i| self.state_of(&self.diffs.files[i].path).unstaged).collect();
        let section = |id: &'static str, title: String, all_label: &'static str, stage: bool, cx: &mut Context<Self>| {
            h_flex()
                .justify_between()
                .px_3()
                .pt_2()
                .pb_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(title)
                .child(
                    Button::new(id)
                        .xsmall()
                        .ghost()
                        .label(all_label)
                        .on_click(cx.listener(move |this, _, window, cx| this.stage_all(stage, window, cx))),
                )
        };
        let rows = Rc::new(self.change_rows(&staged, &unstaged));
        let rows_len = rows.len();
        // Only the rows in view are laid out: an agent can leave hundreds of files changed.
        let item = cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
            range
                .map(|at| {
                    let row = match &rows[at] {
                        ChangeRow::Head { staged: true, title } => section("unstage-all", title.clone(), "Unstage all", false, cx).into_any_element(),
                        ChangeRow::Head { staged: false, title } => section("stage-all", title.clone(), "Stage all", true, cx).into_any_element(),
                        ChangeRow::Apart { kind, count, tick } => {
                            let (kind, tick, ticks) = (*kind, *tick, !this.two_lists());
                            div()
                                .id(("apart", at))
                                .relative()
                                .px_3()
                                .pb_1()
                                .when(ticks, |row| {
                                    row.pl(px(12. + TICKS)).child(this.tick_cell(format!("tick-apart-{kind:?}").into(), tick, "all under this heading", cx).on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.tick_all_of(|f| group_of(f.kind) == kind, tick != Tick::Whole, window, cx)
                                    })).test_support())
                                })
                                .hover(|s| s.bg(cx.theme().accent))
                                .child(apart_heading(kind, *count, cx.theme().muted_foreground))
                                .on_click(move |_, _, cx| {
                                    toggle_apart_folded(kind);
                                    cx.refresh_windows();
                                })
                                .into_any_element()
                        }
                        ChangeRow::Nothing => div().px_3().text_sm().text_color(cx.theme().muted_foreground).child("No uncommitted changes").into_any_element(),
                        ChangeRow::StashHead => div().px_3().text_xs().text_color(cx.theme().muted_foreground).child(format!("STASHES ({})", this.job.stashes.len())).into_any_element(),
                        ChangeRow::File { ix, depth, in_staged } if *ix < this.diffs.files.len() => this.render_change_row(*ix, *depth, *in_staged, cx),
                        ChangeRow::Dir { path, label, depth, in_staged, folded, group, tick } => this.render_change_dir(path, label, *depth, *in_staged, *folded, *group, *tick, cx),
                        ChangeRow::Stash(i) if *i < this.job.stashes.len() => this.render_stash_row(*i, cx),
                        _ => div().into_any_element(),
                    };
                    // As high as one another: the list places them by that.
                    div().h(px(CHANGE_ROW)).w_full().flex().flex_col().justify_end().overflow_hidden().child(row)
                })
                .collect::<Vec<_>>()
        });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .when(self.light.is_some(), |this| this.opacity(0.5))
            .child(uniform_list("changed-files-list", rows_len, item).size_full().track_scroll(&self.changes_scroll))
            .child(gpui_kit::component::scroll::Scrollbar::vertical(&self.changes_scroll))
    }

    /// Stages every change, or takes every one out of the index.
    pub(super) fn stage_all(&mut self, stage: bool, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<String> = self
            .diffs.files
            .iter()
            .filter(|f| {
                let state = self.state_of(&f.path);
                if stage { state.unstaged } else { state.staged }
            })
            .map(|f| f.path.to_string())
            .collect();
        self.stage_paths(paths, stage, window, cx)
    }

    /// The rows of the Changes panel, top to bottom.
    fn change_rows(&self, staged: &[usize], unstaged: &[usize]) -> Vec<ChangeRow> {
        let mut rows = Vec::new();
        let one = !self.two_lists();
        if one {
            let all: Vec<usize> = (0..self.diffs.files.len()).collect();
            self.change_tree_rows(&mut rows, &all, false);
        }
        // The two are told apart when there are both: one alone is what the panel's title says.
        let both = !staged.is_empty() && !unstaged.is_empty();
        if !staged.is_empty() && !one {
            if both {
                rows.push(ChangeRow::Head { staged: true, title: format!("STAGED ({})", staged.len()) });
            }
            self.change_tree_rows(&mut rows, staged, true);
        }
        if self.diffs.files.is_empty() {
            rows.push(ChangeRow::Nothing);
        } else if !unstaged.is_empty() && !one {
            if both {
                rows.push(ChangeRow::Head { staged: false, title: format!("NOT STAGED ({})", unstaged.len()) });
            }
            self.change_tree_rows(&mut rows, unstaged, false);
        }
        if !self.job.stashes.is_empty() {
            rows.push(ChangeRow::StashHead);
            rows.extend((0..self.job.stashes.len()).map(ChangeRow::Stash));
        }
        rows
    }

    fn render_stash_row(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let stash = &self.job.stashes[i];
        let muted = cx.theme().muted_foreground;
        {
                let group = SharedString::from(format!("stash-{i}"));
                let act = |id: &'static str, label: &'static str, tip: &'static str, stash: git::Stash, cx: &mut Context<Self>| {
                    Button::new((id, i)).xsmall().ghost().label(label).tooltip(tip).on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        let stash = stash.clone();
                        match id {
                            "stash-apply" => this.run_action("Stash", move |root| git::stash_apply(&root, &stash, false), After::Nothing, window, cx),
                            "stash-pop" => this.run_action("Stash", move |root| git::stash_apply(&root, &stash, true), After::Nothing, window, cx),
                            _ => this.drop_stash_dialog(stash, window, cx),
                        }
                    }))
                };
                let name = stash.name.clone();
                let what = stash.what.to_string();
                (
                    h_flex()
                        .id(group.clone())
                        .group(group.clone())
                        .relative()
                        .px_3()
                        .py_0p5()
                        .gap_2()
                        .text_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().accent))
                        .child(div().flex_1().min_w_0().truncate().child(stash.what.clone()))
                        .child(div().flex_none().text_xs().text_color(muted).child(stash.when.clone()))
                        // Over the row's end while the pointer is on it: the name keeps its room.
                        .child(
                            h_flex()
                                .absolute()
                                .right_1()
                                .top_0()
                                .bottom_0()
                                .bg(cx.theme().accent)
                                .opacity(0.)
                                .group_hover(group, |s| s.opacity(1.))
                                .child(act("stash-apply", "Apply", "Bring it back and keep it in the list", stash.clone(), cx))
                                .child(act("stash-pop", "Pop", "Bring it back and take it off the list", stash.clone(), cx))
                                .child(act("stash-drop", "Drop", "Throw it away", stash.clone(), cx)),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| this.show_stash(name.clone(), window, cx)))
                        .context_menu(move |menu, _, _| menu.item(crate::copying::item("Copy message", what.clone())))
                )
                .into_any_element()
        }
    }

    /// What a stash holds, as a diff in a tab.
    pub(super) fn show_stash(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let what = self.job.stashes.iter().find(|s| s.name == name).map(|s| s.what.clone()).unwrap_or_default();
        let (label, title) = (name.clone(), format!("{name} · {what}"));
        let source: DiffSource = std::sync::Arc::new(move || (title.clone(), git::stash_patch(&root, &name)));
        self.show_diff_tab(label, source, window, cx);
    }

    pub(super) fn drop_stash_dialog(&mut self, stash: git::Stash, window: &mut Window, cx: &mut Context<Self>) {
        let (name, what) = (stash.name.clone(), stash.what.clone());
        let this = cx.weak_entity();
        let ask = crate::dialogs::Ask::new(format!("Drop {name}?"), "Drop", crate::dialogs::Danger::GoneForGood).told(format!("{what}\n\nWhat it holds is gone for good."));
        crate::dialogs::confirm(window, cx, this, ask, move |this, window, cx| {
            let stash = stash.clone();
            this.run_action("Stash", move |root| git::stash_drop(&root, &stash), After::Nothing, window, cx);
        });
    }

    /// The files of a section as rows of a folder tree, what is under a folded folder left out.
    fn change_tree_rows(&self, rows: &mut Vec<ChangeRow>, files: &[usize], in_staged: bool) {
        let section = if in_staged { "staged" } else { "changes" };
        let paths: Vec<Shown> = files.iter().map(|&ix| (ix, self.diffs.files[ix].path.as_ref(), self.diffs.files[ix].kind)).collect();
        let mut hidden_under: Option<String> = None;
        // Under a folded heading, every row to the next heading is left out.
        let (mut under_folded, mut group) = (false, Kind::Code);
        // The rows the next file is under, the folded ones too: their boxes tell of all their files. A heading is
        // under none, and "" is before any path.
        let mut over: Vec<(String, usize)> = Vec::new();
        let mut told: HashSet<usize> = HashSet::new();
        for node in changes_shown(&paths) {
            let path = match &node {
                ChangeNode::Dir { path, .. } => path.as_str(),
                ChangeNode::File { ix, .. } => self.diffs.files[*ix].path.as_ref(),
                ChangeNode::Apart { kind, count } => {
                    (under_folded, group, hidden_under) = (apart_folded(*kind), *kind, None);
                    over = vec![(String::new(), rows.len())];
                    rows.push(ChangeRow::Apart { kind: *kind, count: *count, tick: Tick::No });
                    continue;
                }
            };
            over.retain(|(prefix, _)| path.starts_with(prefix.as_str()));
            if matches!(node, ChangeNode::File { .. }) && !self.in_conflict(path) {
                let of = self.tick_of(path);
                for &(_, row) in &over {
                    if let ChangeRow::Dir { tick, .. } | ChangeRow::Apart { tick, .. } = &mut rows[row] {
                        *tick = if told.insert(row) { of } else { tick.with(of) };
                    }
                }
            }
            if under_folded {
                continue;
            }
            if let Some(prefix) = &hidden_under {
                if path.starts_with(prefix.as_str()) {
                    continue;
                }
                hidden_under = None;
            }
            match node {
                ChangeNode::File { ix, depth } => rows.push(ChangeRow::File { ix, depth, in_staged }),
                ChangeNode::Apart { .. } => {}
                ChangeNode::Dir { path, label, depth } => {
                    let folded = self.seen.folded_changes.contains(&format!("{section}:{}", folded_key(group, &path)));
                    if folded {
                        hidden_under = Some(format!("{path}/"));
                    }
                    over.push((format!("{path}/"), rows.len()));
                    rows.push(ChangeRow::Dir { path, label, depth, in_staged, folded, group, tick: Tick::No });
                }
            }
        }
    }

    /// The box of a row of the changed files, at the panel's edge.
    fn tick_cell(&self, id: SharedString, tick: Tick, what: &str, cx: &App) -> Stateful<Div> {
        let tip = if tick == Tick::Whole { format!("Leave {what} out of the commit") } else { format!("Take {what} into the commit") };
        tick_box(id.into(), tick, tip, self.job.busy.is_some(), cx).absolute().left_0().top_0().bottom_0().w(px(12. + TICKS))
    }

    fn render_change_dir(&self, path: &str, label: &str, depth: usize, in_staged: bool, folded: bool, group: Kind, tick: Tick, cx: &mut Context<Self>) -> AnyElement {
        let ticks = !self.two_lists();
        let shift = if ticks { TICKS } else { 0. };
        let section = if in_staged { "staged" } else { "changes" };
        let (key, label) = (format!("{section}:{}", folded_key(group, path)), label.to_string());
        {
            {
                    let under = format!("{path}/");
                    let hover = SharedString::from(format!("change-dir-{key}"));
                    (
                        h_flex()
                            .id(SharedString::from(format!("dir-{key}")))
                            .group(hover.clone())
                            .relative()
                            .children(tree_guides(depth, 16. + shift, 14., px(0.), px(0.), cx))
                            .pl(px(12. + shift + 14. * depth as f32))
                            .when(ticks, |row| {
                                let under = under.clone();
                                row.child(self.tick_cell(format!("tick-dir-{key}").into(), tick, "all in the folder", cx).on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.tick_all_of(|f| f.path.starts_with(under.as_str()) && group_of(f.kind) == group, tick != Tick::Whole, window, cx)
                                })).test_support())
                            })
                            .pr_3()
                            .py_0p5()
                            .gap_1()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().accent))
                            .child(div().w(px(12.)).text_xs().child(if folded { "▸" } else { "▾" }))
                            .child(div().flex_1().min_w_0().truncate().child(label))
                            .when(!ticks, |row| row.child(
                                // As a file's: the same sign at the same place.
                                div().flex_none().self_stretch().mr(px(-6.)).opacity(0.).group_hover(hover, |s| s.opacity(1.)).child(
                                    stage_sign(SharedString::from(format!("dir-stage-{key}")).into(), in_staged, if in_staged { "Unstage the folder" } else { "Stage the folder" }, cx)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            // Looked up on the click, not for every folder on every frame.
                                            let dir_files = this
                                                .diffs.files
                                                .iter()
                                                .filter(|f| f.path.starts_with(under.as_str()) && group_of(f.kind) == group && {
                                                    let state = this.state_of(&f.path);
                                                    if in_staged { state.staged } else { state.unstaged }
                                                })
                                                .map(|f| f.path.to_string())
                                                .collect();
                                            this.stage_paths(dir_files, !in_staged, window, cx)
                                        })),
                                ),
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.seen.folded_changes.remove(&key) {
                                    this.seen.folded_changes.insert(key.clone());
                                }
                                cx.notify();
                            }))
                    )
                    .into_any_element()
            }
        }
    }

    /// A file marked viewed folds to its header, once: unfolded by hand it
    /// stays so. Changed after (and so no longer viewed), it unfolds again.
    pub(super) fn fold_viewed(&mut self, diff: &Entity<DiffState>, cx: &mut Context<Self>) {
        let scope = self.changes.read(cx).scope;
        let paths: Vec<SharedString> = diff.read(cx).files().iter().map(|file| file.path().clone()).collect();
        let mut fold = Vec::new();
        let mut marked = std::collections::HashSet::new();
        for path in paths {
            let viewed = self.scope_hash(scope, &path).filter(|hash| self.marks(scope).get(path.as_ref()) == Some(hash));
            if viewed.is_some() {
                marked.insert(path.clone());
            }
            let done = self.seen.folded_viewed.get(path.as_ref()).copied();
            match (viewed, done) {
                (Some(hash), Some(Some(folded))) if hash == folded => {}
                (Some(hash), _) => {
                    fold.push((path.clone(), true));
                    self.seen.folded_viewed.insert(path.to_string(), Some(hash));
                }
                (None, Some(Some(_))) => {
                    fold.push((path.clone(), false));
                    self.seen.folded_viewed.insert(path.to_string(), None);
                }
                _ => {}
            }
        }
        diff.update(cx, |state, cx| {
            for (path, folded) in fold {
                state.set_file_collapsed(&path, folded, cx);
            }
            // Viewed files' marks on its scrollbar.
            state.set_marked_files(marked, cx);
        });
    }

    pub(super) fn is_viewed(&self, ix: usize) -> bool {
        let file = &self.diffs.files[ix];
        self.seen.viewed.get(file.path.as_ref()) == Some(&file.hash)
    }

    /// The hash of a file's diff in `scope`: a mark holds while it is the same.
    fn scope_hash(&self, scope: DiffScope, path: &str) -> Option<u64> {
        match scope {
            // Its marks are kept by the file's own hash, saved with the session.
            DiffScope::Uncommitted => self.diffs.files.iter().find(|f| f.path.as_ref() == path).map(|f| f.hash),
            _ => self.scope(scope).keys.get(path).copied(),
        }
    }

    fn marks(&self, scope: DiffScope) -> &BTreeMap<String, u64> {
        match scope {
            DiffScope::Uncommitted => &self.seen.viewed,
            DiffScope::Branch => &self.seen.branch_viewed,
            DiffScope::Step => &self.steps_view.step_shown.viewed,
            DiffScope::Commit => &self.steps_view.commit_shown.viewed,
            DiffScope::Since => &self.seen.since_viewed,
        }
    }

    fn marks_mut(&mut self, scope: DiffScope) -> &mut BTreeMap<String, u64> {
        match scope {
            DiffScope::Uncommitted => &mut self.seen.viewed,
            DiffScope::Branch => &mut self.seen.branch_viewed,
            DiffScope::Step => &mut self.steps_view.step_shown.viewed,
            DiffScope::Commit => &mut self.steps_view.commit_shown.viewed,
            DiffScope::Since => &mut self.seen.since_viewed,
        }
    }

    /// Viewed in `scope`'s diff, as it is now.
    pub(super) fn viewed_in(&self, scope: DiffScope, path: &str) -> bool {
        self.scope_hash(scope, path).is_some_and(|hash| self.marks(scope).get(path) == Some(&hash))
    }

    pub(super) fn toggle_viewed(&mut self, path: &str, cx: &mut Context<Self>) {
        self.toggle_viewed_in(DiffScope::Uncommitted, path, cx);
    }

    /// Viewed or not any more in `scope`'s diff.
    pub(super) fn toggle_viewed_in(&mut self, scope: DiffScope, path: &str, cx: &mut Context<Self>) {
        let Some(hash) = self.scope_hash(scope, path) else { return };
        let marks = self.marks_mut(scope);
        if marks.get(path) == Some(&hash) {
            marks.remove(path);
        } else {
            marks.insert(path.to_string(), hash);
        }
        self.viewed_changed(cx);
    }

    /// Every file of `scope`'s diff viewed, as it is now, or none of them.
    pub(super) fn set_all_viewed(&mut self, scope: DiffScope, viewed: bool, cx: &mut Context<Self>) {
        let paths: Vec<String> = self.changes.read(cx).diff.read(cx).files().iter().map(|file| file.path().to_string()).collect();
        for path in paths {
            let Some(hash) = self.scope_hash(scope, &path) else { continue };
            let marks = self.marks_mut(scope);
            if viewed {
                marks.insert(path, hash);
            } else {
                marks.remove(&path);
            }
        }
        self.viewed_changed(cx);
    }

    /// Viewed files folded or unfolded, the change kept.
    fn viewed_changed(&mut self, cx: &mut Context<Self>) {
        self.note_commit_viewed();
        let diff = self.changes.read(cx).diff.clone();
        self.fold_viewed(&diff, cx);
        self.changes.update(cx, |_, cx| cx.notify());
        cx.emit(TaskEvent::Changed);
        cx.notify();
    }

    pub(super) fn render_change_row(&self, ix: usize, depth: usize, in_staged: bool, cx: &mut Context<Self>) -> AnyElement {
        let file = &self.diffs.files[ix];
        let path = file.path.clone();
        let stage_path = file.path.to_string();
        let open_path = self.root.join(file.path.as_ref());
        let open_line = file.first_line.saturating_sub(1);
        let deleted = matches!(file.status, DiffFileStatus::Deleted);
        // The tree shows the folders.
        let name = file.path.rsplit_once('/').map_or(file.path.to_string(), |(_, name)| name.to_string());
        let untracked = self.file_states.get(file.path.as_ref()).is_some_and(|state| state.change == git::Change::Untracked);
        // Said by its name's color, in words under the pointer; a conflict, to be resolved, has a mark too.
        let status_tip = match file.status {
            _ if untracked => "Untracked (not added)",
            DiffFileStatus::Added => "Added",
            DiffFileStatus::Deleted => "Deleted",
            DiffFileStatus::Renamed => "Renamed",
            _ => "Modified",
        };
        // Colored as in the Files tree, and gray when gone.
        let mark = match (file.status, self.file_states.get(file.path.as_ref()).map(|state| state.change)) {
            (DiffFileStatus::Deleted, _) => Mark::Deleted,
            (_, Some(change)) => change.into(),
            (DiffFileStatus::Added, None) => Mark::Added,
            (DiffFileStatus::Conflicted, None) => Mark::Conflict,
            _ => Mark::Modified,
        };
        let conflict = matches!(mark, Mark::Conflict);
        let status_tip = if conflict { "Conflict: both sides changed it, to be resolved" } else { status_tip };
        let ticks = !self.two_lists();
        let shift = if ticks { TICKS } else { 0. };
        let tick = self.tick_of(&file.path);
        let partly = self.diffs.partly.get(file.path.as_ref());
        let tick_tip = match (tick, partly) {
            _ if self.in_conflict(&file.path) => "In conflict. Click once it is resolved: git is told so, and it goes into the commit".to_string(),
            (Tick::Partly, Some(git::Partly { staged, unstaged })) => {
                format!("Goes in part: +{} −{} into the commit, +{} −{} left out. Click to take it whole", staged.added, staged.removed, unstaged.added, unstaged.removed)
            }
            (Tick::Partly, None) => "Goes in part. Click to take it whole".to_string(),
            (Tick::Whole, _) => "Goes into the commit, as it is when it is made. Click to leave it out".to_string(),
            (Tick::No, _) => "Click for it to go into the commit".to_string(),
        };
        let partly = partly.filter(|_| !ticks);
        let lines = match partly {
            Some(partly) if in_staged => partly.staged,
            Some(partly) => partly.unstaged,
            None => git::Lines { added: file.additions, removed: file.deletions },
        };
        let status_tip = match partly {
            Some(_) if in_staged => format!("{status_tip}, staged in part: changed again since, the rest is under Not staged"),
            Some(_) => format!("{status_tip}, staged in part: this is what came since, the rest is under Staged"),
            None => status_tip.to_string(),
        };
        let id = if in_staged { ix * 2 + 1 } else { ix * 2 };
        let keyboard = self.side_has_focus.get() && self.keyed == RightPane::Changes && ix == self.side_selected;
        let viewed = self.is_viewed(ix);
        let menu_path = file.path.to_string();
        let view = cx.weak_entity();
        h_flex()
            .id(("file", id))
            .test_support()
            // Always the room of the mark, so the row does not move when it shows.
            .border_l_2()
            .border_color(if keyboard { cx.theme().primary } else { gpui_kit::transparent_black() })
            .group("change-row")
            .relative()
            // Its mark's border is before the lines' place.
            .children(tree_guides(depth, 14. + shift, 14., px(0.), px(0.), cx))
            .pl(px(10. + shift + 14. * depth as f32))
            .when(ticks, |row| {
                let path = file.path.to_string();
                row.child(tick_box(("tick", ix).into(), tick, tick_tip, self.job.busy.is_some(), cx).absolute().left_0().top_0().bottom_0().w(px(8. + TICKS)).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.tick(vec![path.clone()], tick != Tick::Whole, window, cx)
                })).test_support())
            })
            .pr_3()
            .py_0p5()
            .gap_2()
            .text_sm()
            .cursor_pointer()
            .hover(|s| s.bg(cx.theme().accent))
            // Where a folder has its arrow.
            .child(
                div()
                    .w(px(12.))
                    .flex_none()
                    .when(conflict, |column| {
                        column.child(svg().path("side-icons/triangle-alert.svg").size(px(13.)).text_color(Mark::Conflict.color(cx)))
                    }),
            )
            .child(
                h_flex()
                    .id(("file-status", id))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(status_tip.clone()).build(window, cx))
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .child(div().min_w_0().flex_shrink_0().max_w_full().truncate().when(viewed, |d| d.text_color(cx.theme().muted_foreground)).child(marked_label(name.into(), Some(mark), viewed, cx)))
                    .children(kind_mark(file.kind, cx.theme().muted_foreground))
                    .when(partly.is_some(), |row| row.child(div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child("◐")))
                    // As a list, a file has its folder after its name: there is no tree to tell it.
                    .when_some(folder_shown(&file.path), |row, folder| row.child(div().flex_1().min_w_0().truncate().text_xs().text_color(cx.theme().muted_foreground).child(folder))),
            )
            .children(self.agent_mark(&file.path, cx))
            .when(viewed && !ticks, |row| row.child(div().text_xs().text_color(crate::theme::signals(cx).good).child("✓")))
            // A check beside a box to tick would be one more of the same.
            .when(viewed && ticks, |row| row.child(svg().path("side-icons/eye.svg").size(px(12.)).flex_none().text_color(crate::theme::signals(cx).good)))
            // Its counts, and in their place while the pointer or the keyboard is on the row, Stage: no room kept for
            // it, nothing drawn over the other. Viewed is marked in the diff, and from the row's menu.
            .child(
                h_flex()
                    .relative()
                    .flex_none()
                    .self_stretch()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .map(|counts| if ticks { counts } else if keyboard { counts.invisible() } else { counts.group_hover("change-row", |s| s.invisible()) })
                            .child(div().text_xs().text_color(crate::theme::signals(cx).good).child(format!("+{}", lines.added)))
                            .child(div().text_xs().text_color(crate::theme::signals(cx).bad).child(format!("-{}", lines.removed))),
                    )
                    .when(!ticks, |end| end.child(
                        h_flex()
                            .absolute()
                            .right(px(-6.))
                            .top_0()
                            .bottom_0()
                            .when(!keyboard, |actions| actions.invisible().group_hover("change-row", |s| s.visible()))
                            .child(
                                stage_sign(("stage", id).into(), in_staged, if in_staged { "Unstage the file" } else { "Stage the file" }, cx).on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.stage_paths(vec![stage_path.clone()], !in_staged, window, cx)
                                })),
                            ),
                    )),
            )
            .on_drag(DraggedFiles::new(vec![open_path.clone()], !deleted, self.root.clone()), |dragged, _, _, cx| {
                start_drag(Drag::Files);
                cx.new(|_| dragged.clone())
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.side_selected = ix;
                this.keyed = RightPane::Changes;
                this.show_changed_file(path.clone(), window, cx);
            }))
            .context_menu(move |menu, window, cx| {
                use gpui_kit::component::menu::PopupMenuItem;
                let icon = crate::sidebar::menu_icon;
                let (open_view, open_path) = (view.clone(), open_path.clone());
                let (stage_view, stage_path) = (view.clone(), menu_path.clone());
                let (viewed_view, viewed_path) = (view.clone(), menu_path.clone());
                let (discard_view, discard_path) = (view.clone(), menu_path.clone());
                let (absolute, relative) = (open_path.clone(), menu_path.clone());
                let system_path = open_path.clone();
                let places = super::file_tree::PlaceItems { show_in_files: !deleted, reveal: !deleted, terminal: !deleted };
                let (compare_view, compare_path) = (view.clone(), menu_path.clone());
                let out = if ticks { tick == Tick::Whole } else { in_staged };
                let label = match (ticks, out) {
                    (true, true) => "Leave out of the commit",
                    (true, false) if tick == Tick::Partly => "Take whole into the commit",
                    (true, false) => "Take into the commit",
                    (false, true) => "Unstage",
                    (false, false) => "Stage",
                };
                let menu = menu.item(PopupMenuItem::new(label).icon(icon(if out { "minus" } else { "plus" })).on_click(move |_, window, cx| {
                    let path = stage_path.clone();
                    stage_view.update(cx, |this, cx| if ticks { this.tick(vec![path], !out, window, cx) } else { this.stage_paths(vec![path], !out, window, cx) }).ok();
                }))
                .item(PopupMenuItem::new(if viewed { "Mark not viewed" } else { "Mark viewed" }).icon(icon("eye")).on_click(move |_, _, cx| {
                    viewed_view.update(cx, |this, cx| this.toggle_viewed(&viewed_path, cx)).ok();
                }))
                .when(!deleted, |menu| {
                    menu.item(PopupMenuItem::new("Open").on_click(move |_, window, cx| {
                        let path = open_path.clone();
                        open_view.update(cx, |this, cx| this.open_file(path, open_line, window, cx)).ok();
                    }))
                    .item(PopupMenuItem::new("Open in the system app").icon(icon("external-link")).on_click(move |_, _, cx| cx.open_with_system(&system_path)))
                })
                .separator();
                super::file_tree::place_items(menu, view.clone(), absolute, relative, false, places)
                .when(!deleted || untracked, |menu| menu.separator())
                .when(!deleted, |menu| {
                    menu.item(PopupMenuItem::new("Compare with…").icon(icon("git-compare")).on_click(move |_, window, cx| {
                        let path = compare_path.clone();
                        let _ = compare_view.update(cx, |task, cx| task.compare_with_dialog(Some(path), window, cx));
                    }))
                })
                .when(untracked, |menu| menu.submenu("Add to .gitignore", window, cx, ignore_submenu(view.clone(), menu_path.clone(), false)))
                .when(!in_staged, |menu| {
                    menu.separator().item(PopupMenuItem::new("Discard changes").icon(icon("trash")).on_click(move |_, window, cx| {
                        let path = discard_path.clone();
                        discard_view.update(cx, |this, cx| this.confirm_discard(path, window, cx)).ok();
                    }))
                })
            })
            .into_any_element()
    }

    /// Takes one change of a file back; what the file was is kept for Undo
    /// until the next git action, as when the whole file is discarded.
    pub(super) fn revert_hunk(&mut self, hunk: git::Hunk, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.tick_runs {
            return self.after_ticks(move |this, window, cx| this.revert_hunk(hunk, window, cx));
        }
        if self.job.busy.is_some() {
            return;
        }
        let kept: Arc<std::sync::Mutex<Option<git::FileSnapshot>>> = Arc::default();
        let slot = kept.clone();
        self.run_action(
            "Revert",
            move |root| {
                *slot.lock().unwrap() = Some(git::snapshot(&root, &hunk.path));
                git::apply_hunk(&root, &hunk.patch(), true, false).map(|_| format!("Took a change of {} back", hunk.path))
            },
            After::Nothing,
            window,
            cx,
        );
        self.job.discard_undo = Some(kept);
    }

    pub(super) fn stage_hunk(&mut self, hunk: git::Hunk, stage: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Out of a file ticked whole: first all of it is staged, what came since too, then this is taken out.
        if self.job.tick_runs {
            return self.after_ticks(move |this, window, cx| this.stage_hunk(hunk, stage, window, cx));
        }
        let ticked = self.ticked(&hunk.path);
        if !stage && self.job.busy.is_none() {
            self.seen.ticked.remove(&hunk.path);
        }
        self.run_action(
            if stage { "Stage" } else { "Unstage" },
            move |root| {
                if ticked {
                    git::stage_ticked(&root, std::slice::from_ref(&hunk.path))?;
                }
                let done = if stage { "Staged" } else { "Unstaged" };
                git::stage_change(&root, &hunk, stage).map(|_| format!("{done} a change of {}", hunk.path))
            },
            After::Nothing,
            window,
            cx,
        );
    }

    /// Discards at once; what was there is kept for Undo until the next
    /// git action.
    pub(super) fn confirm_discard(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.tick_runs {
            return self.after_ticks(move |this, window, cx| this.confirm_discard(path, window, cx));
        }
        if self.job.busy.is_some() {
            return;
        }
        let kept: Arc<std::sync::Mutex<Option<git::FileSnapshot>>> = Arc::default();
        let slot = kept.clone();
        self.run_action(
            "Discard",
            move |root| {
                *slot.lock().unwrap() = Some(git::snapshot(&root, &path));
                git::discard(&root, &path).map(|_| format!("Discarded {path}"))
            },
            After::Nothing,
            window,
            cx,
        );
        self.job.discard_undo = Some(kept);
    }

    pub(super) fn undo_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.tick_runs {
            return self.after_ticks(Self::undo_discard);
        }
        if self.job.busy.is_some() {
            return;
        }
        let Some(snapshot) = self.job.discard_undo.take().and_then(|kept| kept.lock().unwrap().take()) else { return };
        self.run_action("Undo", move |root| git::restore(&root, &snapshot), After::Nothing, window, cx);
    }

    pub(super) fn stage_paths(&mut self, paths: Vec<String>, stage: bool, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if !stage {
            paths.iter().for_each(|path| _ = self.seen.ticked.remove(path));
        }
        let label = if stage { "Stage" } else { "Unstage" };
        self.run_action(
            label,
            move |root| if stage { git::stage(&root, &paths) } else { git::unstage(&root, &paths) },
            After::Nothing,
            window,
            cx,
        );
    }

    /// Write: Claude writes the message for what would be committed.
    pub(super) fn suggest_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.tick_runs {
            return self.after_ticks(Self::suggest_message);
        }
        if self.job.busy.is_some() {
            return;
        }
        self.save_all_now(cx);
        self.job.busy = Some("Writing the message");
        self.job.action = None;
        cx.notify();
        let root = self.root.clone();
        let staged_only = !self.staged_paths().is_empty();
        let ticked = self.ticked_paths();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(crate::procs::on_thread(move || { git::stage_ticked(&root, &ticked).and_then(|_| crate::agents::commit_message::suggest(&root, staged_only)) })).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.job.busy = None;
                match result {
                    Ok(message) => {
                        let message = match &this.commit_key {
                            Some(key) if !message.contains(key.as_str()) => format!("{key} {message}"),
                            _ => message,
                        };
                        this.commit_input.update(cx, |i, cx| i.set_value(message, window, cx))
                    }
                    Err(e) => this.job.action = Some((false, format!("Message: {e}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The last commit is here alone: amending it rewrites nothing anyone has.
    pub(super) fn can_amend(&self) -> bool {
        !self.branch_info.head_pushed && !self.branch_info.last_hash.is_empty()
    }

    /// Amend on puts the last commit's message in an empty box; off, takes
    /// it out again if it is still as put.
    pub(super) fn toggle_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(filled) = self.job.amend.take() {
            if !filled.is_empty() && self.commit_input.read(cx).value().trim() == filled.trim() {
                let start = self.commit_start();
                self.commit_input.update(cx, |input, cx| input.set_value(start, window, cx));
            }
            return cx.notify();
        }
        self.job.amend = Some(String::new());
        cx.notify();
        if !self.commit_box_blank(cx) {
            return;
        }
        let root = self.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            let message = cx.background_spawn(async move { git::last_message(&root) }).await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                if this.job.amend.as_ref().is_some_and(String::is_empty) && this.commit_box_blank(cx) {
                    this.commit_input.update(cx, |input, cx| input.set_value(message.clone(), window, cx));
                    this.job.amend = Some(message);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// One of the commit box's or the branch line's actions, from a button
    /// or the menu bar; where it has nothing to do, it says so.
    pub fn git_command(&mut self, what: GitCommand, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(why) = self.git_blocked(what) {
            self.job.action = Some((false, why));
            return cx.notify();
        }
        let b = &self.branch_info;
        let upstream = b.upstream.is_some();
        let base = b.base.clone().filter(|_| b.behind_base > 0);
        match what {
            // As JetBrains' Commit…: to the message, to look before committing.
            GitCommand::Commit => {
                let input = self.commit_input.clone();
                window.defer(cx, move |window, cx| input.read(cx).focus_handle(cx).focus(window, cx));
            }
            GitCommand::WriteMessage => self.suggest_message(window, cx),
            GitCommand::Stash => {
                let message = self.commit_input.read(cx).value().trim().to_string();
                self.run_action("Stash", move |root| git::stash(&root, &message), After::Nothing, window, cx)
            }
            GitCommand::Push => self.push(window, cx),
            GitCommand::PullRequest => self.make_request(upstream, window, cx),
            GitCommand::Fetch => self.run_action("Fetch", |root| git::fetch(&root), After::Nothing, window, cx),
            GitCommand::Pull => {
                // Known to conflict: not tried, the agent is asked to merge it.
                let files = self.branch_info.pull_conflicts.clone();
                if !files.is_empty() {
                    let list = files.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n");
                    let upstream = self.branch_info.upstream.clone().unwrap_or_else(|| "the upstream".into());
                    let told = self.ask_about_conflict(
                        format!("Take in {upstream} (fetch, then rebase or merge as this branch does). With the work here, committed or not, it conflicts in:\n{list}\n\nResolve the conflicts keeping what both sides meant, and check that it builds and the tests pass."),
                        window,
                        cx,
                    );
                    self.job.action = Some((false, format!("Pull: {} file(s) would conflict, nothing changed{told}", files.len())));
                    return cx.notify();
                }
                self.run_action("Pull", |root| git::pull_safe(&root), After::Nothing, window, cx)
            }
            GitCommand::Unstash => {
                if let Some(stash) = self.own_stash().cloned() {
                    self.run_action("Unstash", move |root| git::stash_apply(&root, &stash, true), After::Nothing, window, cx)
                }
            }
            GitCommand::Rebase => {
                if let Some(base) = base {
                    self.rebase_onto_base(base, window, cx)
                }
            }
        }
    }

    /// Why it cannot be done now: what greys its button and its menu item.
    pub fn git_blocked(&self, what: GitCommand) -> Option<String> {
        match self.job.busy {
            Some(busy) => Some(format!("{busy} is still running")),
            None => self.git_nothing(what).map(String::from),
        }
    }

    /// For the buttons and the menu bar: nothing is written.
    pub fn git_can(&self, what: GitCommand) -> bool {
        !self.chat && self.job.busy.is_none() && self.git_nothing(what).is_none()
    }

    /// The newest stash made on this task's branch: the list is the whole
    /// repository's, every worktree adds to it.
    fn own_stash(&self) -> Option<&git::Stash> {
        let head = &self.branch_info.head;
        self.job.stashes.iter().find(|s| {
            let on = s.what.strip_prefix("WIP on ").or_else(|| s.what.strip_prefix("On "));
            on.and_then(|rest| rest.split_once(':')).is_some_and(|(branch, _)| branch == head)
        })
    }

    fn git_nothing(&self, what: GitCommand) -> Option<&'static str> {
        let b = &self.branch_info;
        let why = match what {
            // Amend changes the last commit's message alone, as the commit box's button does.
            GitCommand::Commit if self.diffs.files.is_empty() && self.job.amend.is_none() => "Nothing has changed",
            GitCommand::WriteMessage | GitCommand::Stash if self.diffs.files.is_empty() => "Nothing has changed",
            GitCommand::Push | GitCommand::PullRequest if !b.has_origin => "No remote named origin",
            GitCommand::Push if b.upstream.is_some() && b.ahead == 0 => "Nothing to push",
            GitCommand::Pull if b.upstream.is_none() => "The branch has no upstream",
            GitCommand::Unstash if self.own_stash().is_none() => "Nothing is stashed on this branch",
            GitCommand::Rebase if b.base.is_none() || b.behind_base == 0 => "The branch is not behind its base",
            _ => return None,
        };
        Some(why)
    }

    pub(super) fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.tick_runs {
            return self.after_ticks(Self::commit);
        }
        let message = self.commit_input.read(cx).value().trim().to_string();
        if self.commit_box_blank(cx) {
            self.job.action = Some((false, "Write a commit message first".into()));
            let input = self.commit_input.clone();
            window.defer(cx, move |window, cx| input.read(cx).focus_handle(cx).focus(window, cx));
            cx.notify();
            return;
        }
        if !self.diffs.conflict_marked.is_empty() && !std::mem::replace(&mut self.diffs.markers_accepted, true) {
            self.job.action = Some((false, "Conflict markers are left in the files above. Commit again to commit them as they are.".into()));
            cx.notify();
            return;
        }
        let amend = self.job.amend.is_some() && self.can_amend();
        let (ticked, all) = (self.ticked_paths(), self.staged_paths().is_empty());
        self.run_action(if amend { "Amend" } else { "Commit" }, move |root| git::stage_ticked(&root, &ticked).and_then(|_| git::commit(&root, &message, amend, all)), After::ResetCommitBox, window, cx);
    }

    /// Pushes; turned down for commits the remote has, asks whether to
    /// pull them first or overwrite them. In a review, asks first: the
    /// branch is a colleague's.
    pub(super) fn push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.tick_runs {
            return self.after_ticks(Self::push);
        }
        if self.job.busy.is_some() {
            return;
        }
        if self.review {
            return self.confirm_review_push(Rc::new(Self::push_now), window, cx);
        }
        // Read by a reviewer of its own first, once for what it is now (task/reviewer.rs).
        let head = self.branch_info.last_hash.clone();
        if self.review_when() == super::reviewer::ReviewWhen::Push && !head.is_empty() && self.steps.reviewed != head {
            self.steps.reviewed = head;
            self.ask_review(super::reviewer::Read::Push, false, cx);
            window.push_notification(Notification::info("A reviewer of its own reads the branch before it goes out: its findings come into Changes, on their lines. Push again to push it as it is.").title("Not pushed yet"), cx);
            return cx.notify();
        }
        self.push_now(window, cx);
    }

    /// Asks before a push from a review, then does `then`: it puts commits
    /// on a colleague's branch.
    pub(super) fn confirm_review_push(&mut self, then: Rc<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>, window: &mut Window, cx: &mut Context<Self>) {
        let (this, branch) = (cx.weak_entity(), self.branch.clone());
        window.open_dialog(cx, move |dialog, _, _| {
            let (this, then) = (this.clone(), then.clone());
            dialog
                .title("Push to the branch under review?")
                .w(px(480.))
                .child(div().text_sm().child(format!("This task reviews {branch}, a colleague's: a push puts commits on their branch.")))
                .footer(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .justify_end()
                        .child(Button::new("review-push-cancel").small().ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("review-push").small().primary().label("Push anyway").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = this.update(cx, |task, cx| then(task, window, cx));
                        })),
                )
        });
    }

    fn push_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.tick_runs {
            return self.after_ticks(Self::push_now);
        }
        let Some(root) = self.begin_git_job("Push", false, cx) else { return };
        let upstream = self.branch_info.upstream.is_some();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(crate::procs::on_thread(move || git::push_or_tell(&root, upstream))).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(out) => this.job.action = Some((true, out.lines().next().filter(|l| !l.is_empty()).unwrap_or("Push: done").to_string())),
                    Err(Ok(diverged)) => {
                        this.job.action = Some((false, format!("Push: {} has commits this branch has not", diverged.target.tracking())));
                        this.diverged_dialog(diverged, window, cx);
                    }
                    Err(Err(error)) => this.job.action = Some((false, format!("Push: {error}"))),
                }
                this.end_git_job(cx);
            });
        })
        .detach();
    }

    /// Origin's new commits of the branch under review brought in, and the
    /// agent asked to review what they change.
    pub(super) fn review_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.tick_runs {
            return self.after_ticks(Self::review_again);
        }
        if self.job.busy.is_some() {
            return;
        }
        // Its review goes to the agent: with none running it would be
        // lost, and the commits brought in with nothing said of them.
        if self.agent_of(Who::Main).is_none_or(|a| a.launch.is_none()) {
            self.job.action = Some((false, "Review again: start the agent first".into()));
            cx.notify();
            return;
        }
        let Some(root) = self.begin_git_job("Review again", true, cx) else { return };
        let base = self.branch_info.base.clone();
        cx.spawn_in(window, async move |this, cx| {
            let brought = cx
                .background_spawn(crate::procs::on_thread(move || {
                    let (old, new) = git::follow_upstream(&root)?;
                    // Its base as origin has it now: what the branch took in from it is not what came since.
                    if let Some(base) = base.filter(|_| old != new) {
                        let _ = git::fetch_named_base(&root, &base);
                    }
                    // Never marked read: read to where it was, so Since review shows what came.
                    let has_mark = old != new && git::mark_reviewed(&root, &old, true).is_ok();
                    Ok::<_, String>((old, new, has_mark))
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match brought {
                    Ok((old, new, has_mark)) if old != new => {
                        let mut told = format!("The branch has new commits since the last review ({old}..{new}): review what they change, `git diff {old}..{new}`, as before: each finding tried before you keep it, those that hold put on their lines with report_findings. Do not push.");
                        // Your findings not yet posted or dropped: whether the new commits deal with them, not found again.
                        let open: Vec<String> = this
                            .changes
                            .read(cx)
                            .review
                            .iter()
                            .filter(|n| n.from_agent)
                            .take(20)
                            .map(|n| format!("- {}: {}", n.location, n.text.lines().next().unwrap_or_default()))
                            .collect();
                        if !open.is_empty() {
                            told.push_str(&format!(
                                "\n\nYour findings from before, still in Changes:\n{}\nSay for each whether the new commits deal with it; report only what is new, not these again.",
                                open.join("\n")
                            ));
                        }
                        let told = this.hand_to_agent(told, window, cx);
                        this.job.action = Some((true, format!("Review again: {old}..{new}, {}", told.said())));
                        // Yours to read too: Changes turns to what came since, once it is read.
                        this.diffs.since_asked = true;
                        this.diffs.turn_to_since = has_mark;
                    }
                    Ok(_) => this.job.action = Some((true, "Review again: nothing new".into())),
                    Err(e) => this.job.action = Some((false, format!("Review again: {e}"))),
                }
                this.end_git_job(cx);
            });
        })
        .detach();
    }

    /// The review read to HEAD: Since review shows what comes after it.
    pub(super) fn mark_reviewed(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        // The commit the diffs on screen were read at: one an agent made since is not read yet.
        let at = Some(self.branch_info.last_hash.clone()).filter(|hash| !hash.is_empty()).unwrap_or_else(|| "HEAD".into());
        cx.spawn(async move |this, cx| {
            let marked = cx.background_spawn(crate::procs::on_thread(move || git::mark_reviewed(&root, &at, false))).await;
            let _ = this.update(cx, |this, cx| {
                this.job.action = Some(match marked {
                    Ok(()) => (true, "Marked reviewed: Since review shows what comes after this".into()),
                    Err(e) => (false, format!("Mark reviewed: {e}")),
                });
                this.diffs.since_asked = true;
                let _ = this.refresh_tx.try_send(());
                cx.notify();
            });
        })
        .detach();
    }

    /// A push turned down: pull and push again, or, for a branch of one's
    /// own, overwrite what the remote has.
    fn diverged_dialog(&mut self, diverged: git::Diverged, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let pull = {
            let this = this.clone();
            move |window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |task, cx| {
                    let upstream = task.branch_info.upstream.is_some();
                    let asked = "Pull the remote branch into this one with a rebase (`git pull --rebase`), then push.".to_string();
                    task.run_or_ask_agent("Pull and push", move |root| git::pull_and_push(&root, upstream), asked, window, cx)
                });
            }
        };
        let theirs = diverged.theirs.len();
        let tracking = diverged.target.tracking();
        let said = format!(
            "{tracking} has {theirs} commit{} this branch has not: someone pushed to it, or this branch was rebased since it was pushed.",
            if theirs == 1 { "" } else { "s" }
        );
        window.open_dialog(cx, move |dialog, _, cx| {
            let (pull, ok_pull, this, diverged) = (pull.clone(), pull.clone(), this.clone(), diverged.clone());
            let muted = cx.theme().muted_foreground;
            let listed: Vec<String> = diverged.theirs.iter().take(6).cloned().chain((diverged.theirs.len() > 6).then(|| format!("and {} more", diverged.theirs.len() - 6))).collect();
            let keep = diverged.keep.clone();
            let footer = h_flex()
                .w_full()
                .gap_2()
                .justify_end()
                .when(keep.is_none(), |row| {
                    let (this, diverged) = (this.clone(), diverged.clone());
                    row.child(Button::new("push-overwrite").small().ghost().label("Overwrite…").tooltip("Replace the remote branch with this one").on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        let diverged = diverged.clone();
                        let _ = this.update(cx, |task, cx| task.overwrite_dialog(diverged, window, cx));
                    }))
                })
                .child(Button::new("push-cancel").small().ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                .child(Button::new("push-pull").small().primary().label("Pull and push").on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    pull(window, cx);
                }));
            dialog
                .title("Push turned down")
                .w(px(520.))
                .content({
                    let said = said.clone();
                    move |content, _, _| {
                        content
                            .child(div().text_sm().child(said.clone()))
                            .child(v_flex().pt_2().gap_0p5().text_xs().text_color(muted).children(listed.iter().map(|line| div().truncate().child(line.clone()))))
                            .child(div().pt_2().text_xs().text_color(muted).child(match &keep {
                                Some(why) => format!("Pull and push rebases this branch's commits onto them. It is not overwritten: {why}."),
                                None => "Pull and push rebases this branch's commits onto them; a conflict stops it and changes nothing.".to_string(),
                            }))
                    }
                })
                .on_ok(move |_, window, cx| {
                    ok_pull(window, cx);
                    true
                })
                .footer(footer)
        });
    }

    /// Asked once more, naming what goes.
    fn overwrite_dialog(&mut self, diverged: git::Diverged, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let tracking = diverged.target.tracking();
        let theirs = diverged.theirs.len();
        let listed = diverged.theirs.iter().take(6).cloned().collect::<Vec<_>>().join("\n");
        let told = format!(
            "{} on {tracking} that {} not here will be lost:\n{listed}\n\nIf the remote branch moves again before this push, nothing is overwritten.",
            if theirs == 1 { "The commit".to_string() } else { format!("The {theirs} commits") },
            if theirs == 1 { "is" } else { "are" }
        );
        crate::dialogs::confirm(window, cx, this, crate::dialogs::Ask::new(format!("Overwrite {tracking}?"), "Overwrite", crate::dialogs::Danger::GoneForGood).told(told), move |task, window, cx| {
            let diverged = diverged.clone();
            task.run_action("Overwrite", move |root| git::push_overwrite(&root, &diverged), After::Nothing, window, cx);
        });
    }

    /// The last commit is taken back, after asking. One that is nowhere but
    /// here is undone: its changes staged again, its message back in the
    /// box. One that is pushed stays in the history and is reverted by a
    /// commit of its opposite: taking it out would be a push that overwrites.
    pub(super) fn take_back_last_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (hash, subject, pushed) = (self.branch_info.last_hash.clone(), self.branch_info.last_subject.clone(), self.branch_info.head_pushed);
        if hash.is_empty() {
            return;
        }
        let this = cx.weak_entity();
        let (title, told, ok) = if pushed {
            ("Revert the last commit?", "It is pushed, so it stays in the history: a new commit undoes what it changed. On a conflict nothing changes and the agent is asked.", "Revert")
        } else {
            ("Undo the last commit?", "It is not pushed, so it is taken out: its changes are staged again and its message is back in the box. No file changes.", "Undo commit")
        };
        // Which commit, in a line: a subject can be a paragraph, and read as the dialog's own words.
        let named = ideae_core::text::ellipsized(&subject, 90);
        let told = format!("{told}\n\nThe commit: {hash} · {named}");
        crate::dialogs::confirm(window, cx, this, crate::dialogs::Ask::new(title, ok, crate::dialogs::Danger::No).told(told), move |this, window, cx| {
            let hash = hash.clone();
            if pushed {
                this.commit_action(1, hash, window, cx)
            } else {
                this.run_action("Undo commit", move |root| git::undo_commit(&root, &hash), After::MessageBack, window, cx)
            }
        });
    }

    /// Runs a git/gh job off the UI thread, shows its outcome under the
    /// buttons, and refreshes. A successful commit clears the message.
    /// What History does with a commit: 0 takes it into this branch, 1
    /// commits its opposite, 2 starts a task from it. A conflict changes
    /// nothing and goes to the agent as a request.
    pub fn commit_action(&mut self, what: u8, hash: String, window: &mut Window, cx: &mut Context<Self>) {
        let short = hash.get(..8).unwrap_or(&hash).to_string();
        match what {
            2 => {
                let copy_env = crate::state::settings().copy_env;
                self.run_action("Open", move |root| git::commit_worktree(&root, &hash, copy_env).map(|dir| format!("Opened in {}", dir.display())), After::Worktrees, window, cx)
            }
            revert => {
                let revert = revert == 1;
                let (label, asked) = if revert { ("Revert", format!("Revert commit {short} (`git revert --no-edit {short}`).")) } else { ("Cherry-pick", format!("Cherry-pick commit {short} into this branch (`git cherry-pick {short}`).")) };
                self.run_or_ask_agent(label, move |root| git::replay_commit(&root, &hash, revert), asked, window, cx)
            }
        }
    }

    /// Runs a git job that can meet a conflict. On one, what it did is
    /// undone and the agent's prompt gets the request to do it and resolve
    /// the conflicts: `asked` says what, the files that conflict are added.
    pub(super) fn run_or_ask_agent(
        &mut self,
        label: &'static str,
        job: impl FnOnce(PathBuf) -> Result<String, git::RebaseError> + Send + 'static,
        asked: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.job.tick_runs {
            return self.after_ticks(move |this, window, cx| this.run_or_ask_agent(label, job, asked, window, cx));
        }
        let Some(root) = self.begin_git_job(label, true, cx) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(crate::procs::on_thread(move || job(root))).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.job.action = Some(match result {
                    Ok(out) => (true, out),
                    Err(git::RebaseError::Failed(e)) => (false, format!("{label}: {e}")),
                    Err(git::RebaseError::Conflicts(files)) => {
                        let list = files.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n");
                        let told = this.ask_about_conflict(
                            format!("{asked} It conflicts in:\n{list}\n\nResolve the conflicts keeping what both sides meant, check that it builds and the tests pass, then finish it."),
                            window,
                            cx,
                        );
                        (false, format!("{label}: {} conflicting file(s), nothing changed{told}", files.len()))
                    }
                });
                this.end_git_job(cx);
            });
        })
        .detach();
    }

    /// Hands a conflict to the agent as a request in its prompt, when that
    /// is wanted (Settings). What to add to what the user is told.
    pub(super) fn ask_about_conflict(&mut self, request: String, window: &mut Window, cx: &mut Context<Self>) -> &'static str {
        if !crate::state::with_settings(|s| s.conflicts_to_agent) {
            return "";
        }
        match self.hand_to_agent(request, window, cx) {
            Told::Now => "; the agent is asked to resolve it",
            Told::Later => "; the agent is asked to resolve it when it is ready",
            Told::Not => "; the agent is not running to resolve it",
        }
    }

    /// Rebase onto the base; conflicts go to the agent as a request.
    pub(super) fn rebase_onto_base(&mut self, base: String, window: &mut Window, cx: &mut Context<Self>) {
        let asked = format!("Rebase this branch onto {base} (`git fetch` first).");
        self.run_or_ask_agent("Rebase", move |root| git::rebase_onto(&root, &base), asked, window, cx);
    }

    pub(super) fn run_action(
        &mut self,
        label: &'static str,
        job: impl FnOnce(PathBuf) -> Result<String, String> + Send + 'static,
        after: After,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.job.tick_runs {
            return self.after_ticks(move |this, window, cx| this.run_action(label, job, after, window, cx));
        }
        let Some(root) = self.begin_git_job(label, true, cx) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(crate::procs::on_thread(move || { job(root) })).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(out) => {
                        match after {
                            After::Nothing => {}
                            After::OpenLink => this.open_link(&out, window, cx),
                            After::ResetCommitBox => {
                                let start = this.commit_start();
                                this.commit_input.update(cx, |input, cx| input.set_value(start, window, cx));
                                this.job.amend = None;
                            }
                            // The message of the commit taken back, to make it again: unless another is being written.
                            After::MessageBack => {
                                if let Some((_, message)) = out.split_once('\n')
                                    && this.commit_box_blank(cx)
                                {
                                    let message = message.to_string();
                                    this.commit_input.update(cx, |input, cx| input.set_value(message, window, cx));
                                }
                            }
                            // A worktree came, or the one here is on another branch: the list of tasks follows now.
                            After::Worktrees => cx.emit(TaskEvent::Worktrees),
                        }
                        let summary = out.lines().next().unwrap_or_default().to_string();
                        this.job.action = Some((true, if summary.is_empty() { format!("{label}: done") } else { summary }));
                    }
                    Err(error) => this.job.action = Some((false, format!("{label}: {error}"))),
                }
                this.end_git_job(cx);
            });
        })
        .detach();
    }

    /// The start of a git job that changes the working tree or the branch:
    /// none while another runs (`None`), files on disk first when `save`
    /// (a save still on its way would be left out of a commit, or come back
    /// after a discard), the last result gone, and a discard's Undo too:
    /// what it kept may no longer be what the tree had.
    fn begin_git_job(&mut self, label: &'static str, save: bool, cx: &mut Context<Self>) -> Option<PathBuf> {
        if self.job.busy.is_some() {
            return None;
        }
        if save {
            self.save_all_now(cx);
        }
        self.job.busy = Some(label);
        self.job.action = None;
        self.job.discard_undo = None;
        cx.notify();
        Some(self.root.clone())
    }

    /// Its end, its result told in `action`: the panels read the tree again.
    fn end_git_job(&mut self, cx: &mut Context<Self>) {
        self.job.busy = None;
        let _ = self.refresh_tx.try_send(());
        cx.notify();
    }
}

/// A terminal's title without the marks a program turns before it while it
/// works (Claude Code's ✳ ✢ ✶, a braille spinner): symbols beyond ASCII, so
/// that a path's `~` or a `[1]` stays.
pub(super) fn title_text(title: &str) -> &str {
    title.trim_start_matches(|c: char| c.is_whitespace() || (!c.is_ascii() && !c.is_alphanumeric()))
}

/// A terminal title for a tab: shells report their working directory, of
/// which the last component says enough.
pub(super) fn short_title(title: &str) -> String {
    let title = title.trim();
    let tail = if title.contains('/') {
        title.trim_end_matches('/').rsplit('/').next().unwrap_or(title)
    } else {
        title
    };
    ideae_core::text::ellipsized(tail, 24).into_owned()
}

/// Stage or Unstage of a row of the changed files: a sign to hit, not a letter of the row's size.
fn stage_sign(id: ElementId, in_staged: bool, tooltip: &'static str, cx: &App) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(26.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .text_size(px(18.))
        .line_height(px(18.))
        .font_semibold()
        .text_color(cx.theme().foreground)
        .cursor_pointer()
        .hover(|sign| sign.bg(cx.theme().secondary))
        .child(if in_staged { "−" } else { "+" })
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tooltip).build(window, cx))
}

/// The git action under way and what it said, the commit box's amend, the stashes.
#[derive(Default)]
pub(super) struct Job {
    /// Work put away in the repository, the latest first.
    pub(super) stashes: Vec<git::Stash>,
    /// The next commit replaces the last one, which is not pushed; with the
    /// message put in the box for it, if one was.
    pub(super) amend: Option<String>,
    /// The git/gh action running, and the outcome of the last one.
    pub(super) busy: Option<&'static str>,
    /// Boxes ticked (or not any more) that git has yet to be told of, in their order, and whether it is being told.
    pub(super) to_tick: std::collections::VecDeque<(Vec<String>, bool)>,
    pub(super) tick_runs: bool,
    /// Those not read back from git yet: shown as they were ticked.
    pub(super) ticking: HashMap<String, bool>,
    /// Moves with every tick and when git has them all: what was read of git before is not the word on them.
    pub(super) ticks: u64,
    /// What was asked for meanwhile, done then.
    pub(super) after_ticks: Option<Box<dyn FnOnce(&mut TaskView, &mut Window, &mut Context<TaskView>)>>,
    /// The file the last Discard threw away, for Undo.
    /// It is taken where the discard runs, off the UI thread.
    pub(super) discard_undo: Option<Arc<std::sync::Mutex<Option<git::FileSnapshot>>>>,
    pub(super) action: Option<(bool, String)>,
    /// The last result told by a notification, for when the Changes panel,
    /// which shows it, is not in view: a Fetch from the branch bar is not
    /// to go unanswered.
    pub(super) told_action: Option<(bool, String)>,
}
