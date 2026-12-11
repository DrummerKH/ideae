//! Changes By commit: the branch's own commits, those since it left its
//! base, one at a time, each against its first parent. Read again when the
//! base or the head moves; the one shown is kept by its hash, so a rebase
//! or a new commit does not put another under the reader's eyes.

use super::*;

/// The commits most read: a branch of more is reviewed whole.
const MOST: usize = 500;

/// Lines of a commit's message shown over its diff before "Show all".
const BODY_LINES: usize = 3;

/// The branch's own commits, oldest first, and what they were read for.
#[derive(Default)]
pub struct BranchCommits {
    /// The base and the head they were read at, and the branch's diff then
    /// (`TaskView::branch_gen`): a base that moved has another.
    key: (String, String, u64),
    /// More than `MOST`: the oldest are not in the list.
    pub cut: bool,
    pub list: Rc<Vec<git::Commit>>,
    /// Files viewed in each commit by its hash: a commit's diff never changes.
    viewed: HashMap<String, BTreeMap<String, u64>>,
    /// Those whose every file is viewed.
    pub done: HashSet<String>,
    /// Whitespace left out when the commit shown was read.
    whitespace: bool,
    /// The message of the commit shown past its subject, by its hash.
    pub body: Option<(String, Rc<Vec<SharedString>>)>,
}

impl TaskView {
    /// The commits since the base, read again when the base or the head is
    /// another than they were read at.
    pub(super) fn sync_commits(&mut self, cx: &mut Context<Self>) {
        // Whitespace left out or put back: the commit shown is read again.
        if self.branch_commits.whitespace != git::ignore_whitespace() && self.commit_shown.ix.is_some() {
            self.commit_shown.ix = None;
            let (scope, ix) = { let c = self.changes.read(cx); (c.scope, c.commit) };
            if scope == DiffScope::Commit {
                self.load_commit(ix, cx);
            }
        }
        let head = self.branch_info.last_hash.clone();
        let base = self.changes.read(cx).base.clone().unwrap_or_default();
        let key = (base.clone(), head, self.branch_gen);
        if key.1.is_empty() || self.branch_commits.key == key {
            return;
        }
        self.branch_commits.key = key.clone();
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_spawn(async move {
                    if base.is_empty() || base.starts_with('-') {
                        return Vec::new();
                    }
                    let query = git::HistoryQuery { rev: format!("{base}..HEAD"), ..Default::default() };
                    let mut list = git::history(&root, MOST, &query);
                    list.reverse();
                    list
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                if t.branch_commits.key != key {
                    return;
                }
                t.set_commits(list, cx);
            });
        })
        .detach();
    }

    fn set_commits(&mut self, list: Vec<git::Commit>, cx: &mut Context<Self>) {
        let own: HashSet<String> = list.iter().map(|c| c.hash.clone()).collect();
        self.branch_commits.viewed.retain(|hash, _| own.contains(hash));
        self.branch_commits.done.retain(|hash| own.contains(hash));
        // Cut, the list does not reach the base: History has no line to draw.
        self.branch_commits.cut = list.len() >= MOST;
        let edge = if self.branch_commits.cut { HashSet::new() } else { own };
        self.history.update(cx, |h, cx| h.set_own(edge, cx));
        // The one shown stays shown where it is now; gone (a rebase), the one at its place.
        let shown = self.commit_shown.tree.clone();
        let at = list.iter().position(|c| c.hash == shown);
        let last = list.len().saturating_sub(1);
        self.branch_commits.list = Rc::new(list);
        let (scope, ix) = self.changes.update(cx, |c, cx| {
            c.commit = at.unwrap_or(c.commit).min(last);
            cx.notify();
            (c.scope, c.commit)
        });
        if scope == DiffScope::Commit {
            self.load_commit(ix, cx);
        }
        cx.notify();
    }

    /// Changes, By commit, at the commit `hash` of the branch's own.
    pub fn review_commit(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.branch_commits.list.iter().position(|c| c.hash.starts_with(hash) || hash.starts_with(c.hash.as_str())) else { return };
        self.show_tab(|k| matches!(k, TabKind::Changes), window, cx);
        self.changes.update(cx, |c, _| c.commit = ix);
        self.turn_changes_to(DiffScope::Commit, cx);
        self.load_commit(ix, cx);
    }

    /// A commit's diff and message read off the UI thread, then shown when
    /// Changes is By commit; read again only when it is another commit.
    pub(super) fn load_commit(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(hash) = self.branch_commits.list.get(ix).map(|c| c.hash.clone()) else {
            if self.commit_shown.ix.is_some() {
                self.commit_shown = steps::StepShown::default();
                self.refresh_scope(DiffScope::Commit, cx);
            }
            return;
        };
        if self.commit_shown.ix == Some(ix) && self.commit_shown.tree == hash {
            return self.refresh_scope(DiffScope::Commit, cx);
        }
        let (root, whitespace) = (self.root.clone(), git::ignore_whitespace());
        cx.spawn(async move |this, cx| {
            let to = hash.clone();
            let (parsed, body) = cx
                .background_spawn(async move {
                    let body: Vec<SharedString> = git::commit_body(&root, &to).lines().map(|l| SharedString::from(l.to_string())).collect();
                    (parse_patch(git::commit_patch(&root, &to), &mut 0, &root), body)
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                // Another commit asked for meanwhile.
                if t.changes.read(cx).commit != ix || t.branch_commits.list.get(ix).is_none_or(|c| c.hash != hash) {
                    return;
                }
                let before = std::mem::take(&mut t.commit_shown);
                // Not one gone with a rebase: its marks would stay for nothing.
                if !before.tree.is_empty() && t.branch_commits.list.iter().any(|c| c.hash == before.tree) {
                    t.branch_commits.viewed.insert(before.tree, before.viewed);
                }
                let viewed = t.branch_commits.viewed.remove(&hash).unwrap_or_default();
                t.folded_viewed.clear();
                t.branch_commits.whitespace = whitespace;
                t.branch_commits.body = Some((hash.clone(), Rc::new(body)));
                t.commit_shown = steps::StepShown::of_parsed(ix, hash, parsed, viewed);
                t.note_commit_viewed();
                t.refresh_scope(DiffScope::Commit, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether every file of the commit shown is viewed, kept by its hash.
    pub(super) fn note_commit_viewed(&mut self) {
        let shown = &self.commit_shown;
        if shown.tree.is_empty() {
            return;
        }
        let all = !shown.keys.is_empty() && shown.keys.iter().all(|(path, hash)| shown.viewed.get(path) == Some(hash));
        if all {
            self.branch_commits.done.insert(shown.tree.clone());
        } else {
            self.branch_commits.done.remove(&shown.tree);
        }
    }
}

impl ChangesView {
    /// Over the diff By commit: which commit it is, of how many, its subject,
    /// who and when, how much of it is viewed, the rest of its message; the
    /// ones before and after a click (or `[`, `]`) away, all of them in ▾.
    pub(super) fn render_commit_head(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let task = self.task.upgrade()?;
        let (list, body, viewed) = {
            let t = task.read(cx);
            let shown = &t.commit_shown;
            let viewed = shown.keys.iter().filter(|(path, hash)| shown.viewed.get(*path) == Some(*hash)).count();
            (t.branch_commits.list.clone(), t.branch_commits.body.clone(), (shown.tree.clone(), viewed, shown.keys.len()))
        };
        let n = list.len();
        let ix = self.commit.min(n.checked_sub(1)?);
        let commit = &list[ix];
        let of = if task.read(cx).branch_commits.cut { format!("the newest {n}") } else { n.to_string() };
        let said = format!("Commit {} of {of}: {}", ix + 1, commit.subject);
        let go = |to: usize| move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| this.go_to_commit(to, cx);
        let pick = self.render_commit_pick(list.clone(), ix, cx).into_any_element();
        let muted = cx.theme().muted_foreground;
        let (shown, seen, files) = viewed;
        let progress = (shown == commit.hash && files > 0).then(|| {
            let all = seen == files;
            div().id("commit-viewed").test_support().flex_none().text_xs().text_color(if all { cx.theme().success } else { muted }).child(if all { "✓ viewed".to_string() } else { format!("{seen}/{files} viewed") })
        });
        let body = body.filter(|(hash, lines)| *hash == commit.hash && lines.iter().any(|l| !l.trim().is_empty())).map(|(_, lines)| {
            let long = lines.len() > BODY_LINES;
            let open = self.commit_body_open.as_ref() == Some(&commit.hash);
            let shown = if long && !open { &lines[..BODY_LINES] } else { &lines[..] };
            v_flex()
                .pl(px(30.))
                .pb_1()
                .text_xs()
                .child(div().text_color(cx.theme().foreground.opacity(0.8)).child(crate::copying::text("commit-head-body", shown.join("\n"))))
                .when(long, |this| {
                    this.child(
                        div()
                            .id("commit-head-body-more")
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(|s| s.text_color(cx.theme().foreground))
                            .child(if open { "Show less".to_string() } else { format!("Show all · {} lines", lines.len()) })
                            .on_click(cx.listener({
                                let hash = commit.hash.clone();
                                move |this, _, _, cx| {
                                    this.commit_body_open = if open { None } else { Some(hash.clone()) };
                                    cx.notify();
                                }
                            })),
                    )
                })
        });
        Some(
            v_flex()
                .id("changes-commit-head")
                .test_support()
                .flex_none()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .child(Button::new("commit-prev").xsmall().ghost().label("◀").disabled(ix == 0).tooltip("The commit before  [").on_click(cx.listener(go(ix.saturating_sub(1)))))
                        .child(div().flex_none().font_family(cx.theme().mono_font_family.clone()).text_color(muted).child(commit.short.clone()))
                        .child(div().flex_1().min_w_0().truncate().font_semibold().child(said))
                        .children(progress)
                        .child(div().flex_none().text_color(muted).child(format!("{} · {}", commit.author, commit.date)))
                        .child(pick)
                        .child(Button::new("commit-next").xsmall().ghost().label("▶").disabled(ix + 1 >= n).tooltip("The commit after  ]").on_click(cx.listener(go((ix + 1).min(n - 1))))),
                )
                .children(body)
                .into_any_element(),
        )
    }

    pub(super) fn go_to_commit(&mut self, to: usize, cx: &mut Context<Self>) {
        self.commit = to;
        let task = self.task.clone();
        cx.defer(move |cx| {
            let _ = task.update(cx, |t, cx| t.load_commit(to, cx));
        });
        cx.notify();
    }

    /// `[` and `]`: the step or the commit before or after, By step or By commit.
    pub(super) fn step_piece(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(task) = self.task.upgrade() else { return };
        let (mut at, n) = match self.scope {
            DiffScope::Commit => (self.commit, task.read(cx).branch_commits.list.len()),
            DiffScope::Step => (self.step, task.read(cx).shown_steps().1.len()),
            _ => return,
        };
        // As the heads show it: a plan that has fewer steps now, at its last.
        at = at.min(n.saturating_sub(1));
        let to = if next { at + 1 } else { at.wrapping_sub(1) };
        if to >= n {
            return;
        }
        match self.scope {
            DiffScope::Commit => self.go_to_commit(to, cx),
            _ => {
                self.step = to;
                let task = self.task.clone();
                cx.defer(move |cx| {
                    let _ = task.update(cx, |t, cx| t.load_step(to, cx));
                });
                cx.notify();
            }
        }
    }

    /// ▾ in the head: every commit of the branch, found by its subject or
    /// hash; those whose every file is viewed say so.
    fn render_commit_pick(&self, list: Rc<Vec<git::Commit>>, current: usize, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::command::{Command, CommandItem};
        let (view, pick, task) = (cx.weak_entity(), self.commit_pick.clone(), self.task.clone());
        let opened = pick.clone();
        gpui_kit::component::popover::Popover::new("pick-commit")
            .track_focus(&pick.read(cx).focus_handle(cx))
            .on_open_change(move |open, window, cx| {
                if *open {
                    opened.update(cx, |p, cx| p.set_query("", window, cx));
                }
            })
            .trigger(Button::new("pick-commit-button").xsmall().ghost().label("▾").tooltip("Every commit of the branch"))
            .content(move |_, _, cx| {
                let popover = cx.entity().downgrade();
                let done = task.upgrade().map(|t| t.read(cx).branch_commits.done.clone()).unwrap_or_default();
                let items = list.iter().enumerate().map(|(k, c)| {
                    let viewed = if done.contains(&c.hash) { "  ✓ viewed" } else { "" };
                    CommandItem::new().label(format!("{}  {}  {}  · {}{viewed}", k + 1, c.short, c.subject, c.date)).checked(k == current)
                });
                let view = view.clone();
                Command::new(&pick).bordered(false).w(px(560.)).max_h(px(420.)).placeholder("Find a commit…").items(items).on_confirm(move |index, window, cx| {
                    if let Some(popover) = popover.upgrade() {
                        popover.update(cx, |p, cx| p.dismiss(window, cx));
                    }
                    let _ = view.update(cx, |c, cx| c.go_to_commit(index.row, cx));
                })
            })
    }

    /// The commit shown By commit, when it is.
    pub(super) fn shown_commit(&self, cx: &App) -> Option<git::Commit> {
        if self.scope != DiffScope::Commit {
            return None;
        }
        let task = self.task.upgrade()?;
        let t = task.read(cx);
        t.branch_commits.list.get(self.commit).filter(|c| c.hash == t.commit_shown.tree).cloned()
    }
}
