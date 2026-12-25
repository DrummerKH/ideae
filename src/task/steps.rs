//! The plan an agent keeps (ideae's update_plan tool, the plan Claude Code
//! puts up for approval and its TodoWrite, Codex's update_plan, OpenCode's
//! todos, a chat agent's plan), its task's own agent's alone, followed:
//! each step it marks done has the worktree taken as a git tree then (on
//! the task's machine), so the work reads step by step (Changes → By step,
//! the Plan panel), and becomes commits of its own at your word.
//! Nothing goes into the branch's history by itself. A reviewer of the
//! task's own may read each step, each turn or the branch before a push
//! (reviewer.rs, workspace/steps_ui.rs).

use super::*;
use crate::state::{PastPlan, StepDone, Steps};

/// Plans of before kept with a task: their trees stay till it goes.
const PAST_KEPT: usize = 10;
use std::path::Path;

/// Worktrees where you saved a file since their last step: that step is
/// yours too.
static SAVED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// You saved a file in the worktree at `root`.
pub fn user_saved(root: &Path) {
    let mut saved = SAVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !saved.iter().any(|r| r == root) {
        saved.push(root.to_path_buf());
    }
}

fn take_user_saved(root: &Path) -> bool {
    let mut saved = SAVED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let was = saved.iter().any(|r| r == root);
    saved.retain(|r| r != root);
    was
}


/// The worktree before step `ix` of `done`: the step before's, or the plan's start.
fn before(base: &str, done: &[StepDone], ix: usize) -> Option<String> {
    let from = if ix == 0 { base.to_string() } else { done.get(ix - 1)?.tree.clone() };
    (!from.is_empty()).then_some(from)
}

/// What a plan came with: approved (Claude Code's plan mode), which the
/// list its agent then keeps takes over; or a list it keeps (a todo list,
/// ideae's update_plan, Codex's, a chat's), the one followed while it has
/// steps to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlanFrom {
    Approved,
    Kept(&'static str),
}

impl PlanFrom {
    fn key(self) -> &'static str {
        match self {
            PlanFrom::Approved => "approved",
            PlanFrom::Kept(name) => name,
        }
    }
}

/// The steps of `now` done since `before`: completed now and not then.
pub fn newly_done(before: &[(String, String)], now: &[(String, String)]) -> Vec<String> {
    now.iter()
        .filter(|(text, status)| status == "completed" && !before.iter().any(|(t, s)| t == text && s == "completed"))
        .map(|(text, _)| text.clone())
        .collect()
}

/// The name the snapshots of a branch's steps are kept under: forgotten
/// with its task, and once they are commits.
pub fn thread(branch: &str) -> String {
    format!("steps-{}", branch.replace('/', "-"))
}

/// One snapshot at a time in this process: two of one worktree would
/// record each other's state.
static TAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The worktree now as a tree, kept from git's cleanup until its task goes.
/// Not for the UI thread.
/// A remote task's is taken there, by the ideae-server put there.
pub(super) fn snapshot(root: &Path, branch: &str) -> Option<String> {
    // There each run is a process of its own, with an index of its own: none waits for a slow link.
    if crate::hosts::is_remote(root) {
        return snapshot_there(root, &thread(branch));
    }
    let _one = TAKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::acp::checkpoint::take(root, &thread(branch))
}

#[cfg(unix)]
fn snapshot_there(root: &Path, thread: &str) -> Option<String> {
    let (exe, _) = crate::daemon::client::for_path(root)?.there()?;
    let out = crate::hostfs::run(root, &exe.display().to_string(), &["--checkpoint", thread], &[], None).ok().filter(|o| o.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|t| !t.is_empty())
}

#[cfg(not(unix))]
fn snapshot_there(_: &Path, _: &str) -> Option<String> {
    None
}

/// Files the steps' commits would add that HEAD has not: files the agent
/// made, and what lay untracked in the worktree. Not for the UI thread.
pub fn new_files(root: &Path, steps: &Steps) -> Vec<String> {
    let Some(last) = steps.done.last() else { return Vec::new() };
    git::git_ok(root, &["diff", "--name-only", "--diff-filter=A", "HEAD", &last.tree]).map(|o| o.lines().map(str::to_string).collect()).unwrap_or_default()
}

/// Whether two plans are one going on: a step of the one is in the other.
fn same_plan(before: &[(String, String)], now: &[(String, String)]) -> bool {
    before.is_empty() || now.iter().any(|(t, _)| before.iter().any(|(b, _)| b == t))
}

/// Commits of the steps done, on the branch as it was when the plan began:
/// what was there before it first, if anything, then a commit a step (one
/// that changed nothing left out); what came after the last step stays
/// uncommitted. Not for the UI thread.
pub fn commit_steps(root: &Path, steps: &Steps) -> Result<usize, String> {
    let head = git::git_ok(root, &["rev-parse", "HEAD"])?.trim().to_string();
    if head != steps.head {
        return Err("The branch has moved since the plan began (a commit, a pull): its steps no longer stand on it. Commit as usual.".into());
    }
    let head_tree = git::git_ok(root, &["rev-parse", "HEAD^{tree}"])?.trim().to_string();
    let mut parent = head;
    let mut tree = head_tree;
    let mut made = 0;
    let commit = |tree: &str, parent: &str, message: &str| -> Result<String, String> { git::git_ok(root, &["commit-tree", tree, "-p", parent, "-m", message]).map(|c| c.trim().to_string()) };
    if !steps.base.is_empty() && steps.base != tree {
        parent = commit(&steps.base, &parent, "Before the plan")?;
        tree = steps.base.clone();
        made += 1;
    }
    for step in &steps.done {
        if step.tree == tree {
            continue;
        }
        parent = commit(&step.tree, &parent, &step.text)?;
        tree = step.tree.clone();
        made += 1;
    }
    if made == 0 {
        return Ok(0);
    }
    // The branch on the last of them, the index with it; the files stay as they are.
    git::git_ok(root, &["reset", "-q", &parent])?;
    Ok(made)
}

impl TaskView {
    /// The plan its agent gave, now: a step marked done has the worktree
    /// taken; the first plan has it taken as it was before.
    pub fn plan_changed(&mut self, plan: Vec<(String, String)>, from: PlanFrom, cx: &mut Context<Self>) {
        self.follow_plan(plan, from, None, cx);
    }

    /// The same, `kept` dropped once what it took is taken: an agent that
    /// waits for it goes on only then, so its next step's edits are not
    /// taken for this one's.
    pub fn follow_plan(&mut self, plan: Vec<(String, String)>, from: PlanFrom, kept: Option<async_channel::Sender<()>>, cx: &mut Context<Self>) {
        // What this source said last time, said again (a transcript read again): no news, even once another plan came since.
        let said = {
            use std::hash::{Hash, Hasher};
            let mut h = std::hash::DefaultHasher::new();
            plan.hash(&mut h);
            h.finish()
        };
        if self.steps.heard.insert(from.key().to_string(), said) == Some(said) {
            return;
        }
        if plan == self.steps.plan {
            self.steps.source = from.key().to_string();
            return;
        }
        // Another list of its agent's (a todo list beside update_plan), in other words: the one followed goes
        // on, or its steps done would be dropped at each turn of the two. A plan approved, or given by ideae's
        // update_plan on purpose, is always taken.
        let followed = self.steps.source.as_str();
        let unfinished = self.steps.plan.iter().any(|(_, s)| s != "completed" && s != "cancelled");
        let asked = matches!(from, PlanFrom::Approved | PlanFrom::Kept("ideae"));
        if !asked && !followed.is_empty() && followed != "approved" && followed != from.key() && unfinished && !same_plan(&self.steps.plan, &plan) {
            return;
        }
        // Another plan altogether: its steps start a list of their own, the one before kept.
        if !same_plan(&self.steps.plan, &plan) && !self.steps.base.is_empty() {
            self.steps_over(false);
            self.steps_changed(cx);
        }
        self.steps.source = from.key().to_string();
        let done = newly_done(&self.steps.plan, &plan);
        self.steps.plan = plan;
        cx.notify();
        if done.is_empty() && !self.steps.base.is_empty() && self.steps_view.steps_taking.is_none() {
            return;
        }
        let (root, branch, era) = (self.root.clone(), self.steps_branch(), self.steps_view.steps_era);
        let before = self.steps_view.steps_taking.take();
        let taking = cx.spawn(async move |this, cx| {
            let _kept = kept;
            // One after another, applied in the order they were asked: a step's tree never lands before the one before.
            if let Some(before) = before {
                before.await;
            }
            if this.read_with(cx, |t, _| t.steps_view.steps_era != era || (done.is_empty() && !t.steps.base.is_empty())).unwrap_or(true) {
                return;
            }
            let taken = cx
                .background_spawn(async move {
                    let rev = |what: &str| git::git_ok(&root, &["rev-parse", what]).ok().map(|h| h.trim().to_string()).unwrap_or_default();
                    let head = (rev("HEAD"), rev("HEAD^{tree}"));
                    (snapshot(&root, &branch), head, take_user_saved(&root))
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                let (Some(tree), (head, head_tree), mixed) = taken else { return };
                if t.steps_view.steps_era != era {
                    return;
                }
                let first = t.steps.base.is_empty();
                let was_head = t.steps.head.clone();
                // Committed or pulled meanwhile: the steps before stand on a branch that is no more; these start again from here.
                let moved = !first && head != was_head;
                if moved {
                    t.steps_over(true);
                    t.steps_changed(cx);
                }
                if first || moved {
                    t.steps.head = head;
                    // A step done in the very turn the plan came: what was before it is the last commit.
                    t.steps.base = if done.is_empty() { tree.clone() } else { head_tree };
                    if done.is_empty() {
                        return cx.notify();
                    }
                }
                let last = t.steps.done.last().map_or(t.steps.base.as_str(), |s| s.tree.as_str());
                // A step that changed nothing (reading, a question answered) is no step of the diff.
                if last == tree {
                    return;
                }
                let from = last.to_string();
                t.steps.done.push(StepDone { text: done.join("; "), tree: tree.clone(), at: crate::state::now(), mixed });
                let first = t.steps.done.len() - 1;
                if t.review_when() == super::reviewer::ReviewWhen::Step {
                    t.ask_review(super::reviewer::Read::Steps { from, to: tree, texts: vec![done.join("; ")], first }, false, cx);
                }
                t.steps_changed(cx);
            });
        });
        let taking = futures::FutureExt::shared(taking);
        self.steps_view.steps_taking = Some(taking.clone());
        // Done, it is no longer waited for.
        cx.spawn(async move |this, cx| {
            taking.clone().await;
            let _ = this.update(cx, |t, _| {
                if t.steps_view.steps_taking.as_ref().is_some_and(|now| now.ptr_eq(&taking)) {
                    t.steps_view.steps_taking = None;
                }
            });
        })
        .detach();
    }

    /// How far its plan is, for its row: steps done of all (those dropped
    /// left out); none with no plan of two steps or more, or all of it done.
    pub fn plan_progress(&self) -> Option<(usize, usize)> {
        let (done, all) = progress(&self.steps.plan);
        (all >= 2 && done < all).then_some((done, all))
    }

    /// An approved plan's whole text kept in the worktree's `.ideae/out/`
    /// (there for a remote task), for the Plan panel to open: what the
    /// steps' lines leave out (its context, risks, how it is checked).
    pub fn keep_approved_plan(&mut self, text: String, cx: &mut Context<Self>) {
        let rel = format!("{}/plan-{}.md", ideae_core::out::OUT, crate::state::now());
        let (root, file) = (self.root.clone(), self.root.join(&rel));
        let steps: Vec<String> = self.steps.plan.iter().map(|(t, _)| t.clone()).collect();
        cx.spawn(async move |this, cx| {
            let written = cx
                .background_spawn(async move {
                    if !crate::hosts::is_remote(&root) {
                        ideae_core::out::ensure_excluded(&root);
                    }
                    file.parent().map_or(Ok(()), crate::hostfs::create_dir_all).and_then(|_| crate::hostfs::write(&file, text.as_bytes())).is_ok()
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                // Its plan's, wherever it is now: another may have come while it was written.
                let of = |plan: &[(String, String)]| plan.len() == steps.len() && plan.iter().zip(&steps).all(|((a, _), b)| a == b);
                if !written {
                } else if of(&t.steps.plan) {
                    t.steps.file = rel;
                } else if let Some(past) = t.steps.past.iter_mut().rev().find(|p| p.file.is_empty() && of(&p.plan)) {
                    past.file = rel;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The steps start over, the plan they were of kept among those before
    /// (its steps done still read By step); `keep_plan`: the same plan goes
    /// on (its branch moved under it).
    fn steps_over(&mut self, keep_plan: bool) {
        self.steps_view.steps_era += 1;
        let was = std::mem::take(&mut self.steps);
        let mut past = was.past;
        if !was.done.is_empty() || (!keep_plan && !was.plan.is_empty()) {
            past.push(PastPlan { plan: was.plan.clone(), base: was.base, done: was.done, file: was.file.clone(), ended: crate::state::now() });
            if past.len() > PAST_KEPT {
                past.remove(0);
                self.steps_view.step_plan = self.steps_view.step_plan.and_then(|p| p.checked_sub(1));
            }
        }
        self.steps = Steps { reviewed: was.reviewed, past, heard: was.heard, ..Steps::default() };
        if keep_plan {
            (self.steps.plan, self.steps.source, self.steps.file) = (was.plan, was.source, was.file);
        }
    }

    /// By step chosen in Changes' toolbar: the plan now's steps, not an
    /// earlier plan's read last.
    pub(crate) fn steps_of_now(&mut self, cx: &mut Context<Self>) {
        if self.steps_view.step_plan.take().is_some() {
            self.steps_changed(cx);
        }
    }

    /// The steps By step reads: an earlier plan's, or those of the plan now.
    pub(crate) fn shown_steps(&self) -> (&str, &[StepDone]) {
        match self.steps_view.step_plan.and_then(|p| self.steps.past.get(p)) {
            Some(past) => (&past.base, &past.done),
            None => (&self.steps.base, &self.steps.done),
        }
    }

    /// Its steps, those done left out when the branch has moved since the
    /// plan began (committed, pulled): they stand on nothing that goes out.
    pub fn steps_standing(&self) -> Steps {
        let mut steps = self.steps.clone();
        let head = &self.branch_info.last_hash;
        if head.is_empty() || !steps.head.starts_with(head.as_str()) {
            steps.done.clear();
        }
        steps
    }

    /// Steps done came or went: Changes counts them on By step, and shows
    /// the one it is at as it is now (none, after a new plan).
    fn steps_changed(&mut self, cx: &mut Context<Self>) {
        // An earlier plan read By step stays as it is.
        if self.steps_view.step_plan.is_some() {
            return cx.notify();
        }
        let last = self.steps.done.len().saturating_sub(1);
        let (scope, step) = self.changes.update(cx, |c, cx| {
            c.step = c.step.min(last);
            cx.notify();
            (c.scope, c.step)
        });
        if scope == DiffScope::Step {
            self.load_step(step, cx);
        }
        cx.notify();
    }

    /// The name its steps' snapshots are kept under: its branch's.
    pub(super) fn steps_branch(&self) -> String {
        if self.branch_info.head.is_empty() { "task".to_string() } else { self.branch_info.head.clone() }
    }

    /// The worktree before a step done: the step before's, or the plan's start.
    fn before_step(&self, ix: usize) -> Option<String> {
        before(&self.steps.base, &self.steps.done, ix)
    }

    /// Changes, By step, at a step done of the plan now.
    pub fn show_step(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.show_step_of(None, ix, window, cx);
    }

    /// Changes, By step, at a step done of the plan `plan` of before, or
    /// of the plan now.
    pub fn show_step_of(&mut self, plan: Option<usize>, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.steps_view.step_plan = plan.filter(|p| *p < self.steps.past.len());
        if ix >= self.shown_steps().1.len() {
            return;
        }
        self.show_tab(|k| matches!(k, TabKind::Changes), window, cx);
        self.changes.update(cx, |c, _| c.step = ix);
        self.turn_changes_to(DiffScope::Step, cx);
        self.load_step(ix, cx);
    }

    /// A step's diff read off the UI thread, then shown when Changes is By
    /// step; read again only when it is another step or another tree.
    pub(super) fn load_step(&mut self, ix: usize, cx: &mut Context<Self>) {
        let (base, done) = self.shown_steps();
        let (Some(step), Some(from)) = (done.get(ix), before(base, done, ix)) else {
            // No such step (a new plan, its steps committed): nothing to show.
            if self.steps_view.step_shown.ix.is_some() {
                self.steps_view.step_shown = StepShown::default();
                self.refresh_scope(DiffScope::Step, cx);
            }
            return;
        };
        if self.steps_view.step_shown.ix == Some(ix) && self.steps_view.step_shown.tree == step.tree {
            return self.refresh_scope(DiffScope::Step, cx);
        }
        let (root, to) = (self.root.clone(), step.tree.clone());
        cx.spawn(async move |this, cx| {
            let tree = to.clone();
            let parsed = cx.background_spawn(async move { parse_patch(git::git_ok(&root, &["diff", &from, &to]).unwrap_or_default(), &mut 0, &root) }).await;
            let _ = this.update(cx, |t, cx| {
                // Another step asked for meanwhile.
                if t.changes.read(cx).step != ix {
                    return;
                }
                let viewed = std::mem::take(&mut t.steps_view.step_shown.viewed);
                t.steps_view.step_shown = StepShown::of_parsed(ix, tree, parsed, viewed);
                // A file viewed in a step stays viewed there while its diff is the same.
                let keys = t.steps_view.step_shown.diff.keys.clone();
                t.steps_view.step_shown.viewed.retain(|path, hash| keys.get(path) == Some(hash));
                t.refresh_scope(DiffScope::Step, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The steps done made commits of their own, at your word: the files
    /// they would add told first.
    pub fn commit_steps_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.tick_runs {
            return self.after_ticks(Self::commit_steps_now);
        }
        if self.job.busy.is_some() || self.steps.done.is_empty() {
            return;
        }
        let (root, steps) = (self.root.clone(), self.steps.clone());
        cx.spawn_in(window, async move |this, cx| {
            let added = cx.background_spawn(async move { new_files(&root, &steps) }).await;
            let _ = this.update_in(cx, |t, window, cx| {
                let n = t.steps.done.len();
                let view = cx.weak_entity();
                window.open_dialog(cx, move |dialog, _, _| {
                    let (added, view) = (added.clone(), view.clone());
                    let listed: String = added.iter().take(30).map(|f| format!("  {f}\n")).collect::<String>() + &if added.len() > 30 { format!("  and {} more\n", added.len() - 30) } else { String::new() };
                    let text = if added.is_empty() {
                        format!("{n} step{} as commits of their own on the branch as it was when the plan began. What came after the last step stays uncommitted.", if n == 1 { "" } else { "s" })
                    } else {
                        format!("{n} step{} as commits of their own. They add these files, untracked ones that lay in the worktree too:\n{listed}What came after the last step stays uncommitted.", if n == 1 { "" } else { "s" })
                    };
                    dialog
                        .title("Commit by step")
                        .w(px(560.))
                        .content(move |content, _, _| content.child(div().text_sm().whitespace_normal().child(text.clone())))
                        .footer(h_flex().justify_end().child(Button::new("commit-steps").primary().label("Commit").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = view.update(cx, |t, cx| t.commit_steps_confirmed(window, cx));
                        })))
                });
            });
        })
        .detach();
    }

    fn commit_steps_confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (root, steps) = (self.root.clone(), self.steps.clone());
        let branch = if self.branch_info.head.is_empty() { "task".to_string() } else { self.branch_info.head.clone() };
        cx.spawn_in(window, async move |this, cx| {
            let made = cx
                .background_spawn(async move {
                    let made = commit_steps(&root, &steps);
                    if made.is_ok() {
                        crate::acp::forget_checkpoints(&root, &thread(&branch));
                    }
                    made
                })
                .await;
            let _ = this.update_in(cx, |t, window, cx| {
                match made {
                    Ok(0) => window.push_notification(Notification::info("No step changed anything to commit."), cx),
                    Ok(n) => {
                        window.push_notification(Notification::success(format!("{n} commit{} made, one a step; what came after the last step is not committed.", if n == 1 { "" } else { "s" })), cx);
                        // Committed: the steps are history now (kept among the plans before), a new plan starts from here.
                        t.steps_over(false);
                        t.steps_changed(cx);
                    }
                    Err(e) => window.push_notification(Notification::error(e).title("Not committed by step"), cx),
                }
                let _ = t.refresh_tx.try_send(());
                cx.notify();
            });
        })
        .detach();
    }

    /// Over the agent's tab, while a plan has steps or a review goes on:
    /// where it is, its steps done (each a diff, By step), what the
    /// reviewer says.
    pub(super) fn render_plan_bar(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.tabs.get(ix)?.agent? == Who::Main).then_some(())?;
        let plan = &self.steps.plan;
        let review = self.review_state();
        if plan.is_empty() && self.steps.done.is_empty() && review.is_none() {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        let steps: Vec<(usize, StepDone)> = self.steps.done.iter().cloned().enumerate().collect();
        let view = cx.weak_entity();
        let menu = {
            let (steps, view) = (steps.clone(), view.clone());
            move |menu: gpui_kit::component::menu::PopupMenu, _: &mut Window, _: &mut Context<gpui_kit::component::menu::PopupMenu>| {
                let mut menu = menu.scrollable(true).max_h(px(360.));
                for (ix, step) in &steps {
                    let (view, ix) = (view.clone(), *ix);
                    let label = format!("{}. {}{}", ix + 1, step.text, if step.mixed { " (your edits too)" } else { "" });
                    menu = menu.item(gpui_kit::component::menu::PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |t, cx| t.show_step(ix, window, cx));
                    }));
                }
                let commit = view.clone();
                menu.separator().item(gpui_kit::component::menu::PopupMenuItem::new("Commit by step").on_click(move |_, window, cx| {
                    let _ = commit.update(cx, |t, cx| t.commit_steps_now(window, cx));
                }))
            }
        };
        use gpui_kit::component::menu::DropdownMenu as _;
        let open = self.steps_view.plan_open;
        let toggle = cx.listener(|t, _: &ClickEvent, _, cx| {
            t.steps_view.plan_open = !t.steps_view.plan_open;
            cx.notify();
        });
        let line = h_flex()
            .gap_2()
            .when(plan.is_empty(), |bar| bar.child(div().flex_1()))
            .when(!plan.is_empty(), |bar| bar.child(plan_line(plan, open, toggle, cx)))
            .when_some(review, |bar, (said, asks)| {
                bar.child(
                    div()
                        .id("plan-bar-review")
                        .flex_none()
                        .cursor_pointer()
                        .text_color(if asks { crate::theme::signals(cx).accent } else { muted })
                        .child(said)
                        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("The reviews in the Plan panel").build(window, cx))
                        .on_click(cx.listener(|t, _, _, cx| {
                            t.side_over = true;
                            t.open_panel(RightPane::Plan, cx);
                        })),
                )
            })
            .when(!steps.is_empty(), |bar| {
                let n = steps.len();
                bar.child(
                    Button::new("plan-steps")
                        .xsmall()
                        .ghost()
                        .label(format!("{n} step{} done ▾", if n == 1 { "" } else { "s" }))
                        .tooltip("Each step's diff in Changes, By step, as the worktree was when its agent marked it done; or the steps made commits of their own")
                        .dropdown_menu(menu),
                )
            });
        Some(plan_frame(line, plan, open, cx))
    }

    /// The Plan panel's title has Commit by step while there are steps done.
    pub(super) fn plan_panel_tools(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.steps.done.is_empty() {
            return Vec::new();
        }
        vec![Button::new("plan-commit-steps")
            .xsmall()
            .ghost()
            .label("Commit by step")
            .tooltip("The steps done as commits of their own, at your word")
            .on_click(cx.listener(|t, _, window, cx| t.commit_steps_now(window, cx)))
            .into_any_element()]
    }

    /// The Plan panel: the whole plan as its agent keeps it, the steps done
    /// (each to its diff, each to review), and the reviews: what each read,
    /// its verdict, summary and the order to read the files in, and what all
    /// of them cost.
    /// `scroll` its own where it is shown: the Plan panel's, or Structure's over an agent's tab.
    pub(super) fn render_plan_panel(&self, scroll: &ScrollHandle, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let head = |text: String| div().px_3().pt_3().pb_1().text_xs().text_color(muted).child(text);
        let mut panel = v_flex().id("plan-panel").size_full().overflow_y_scroll().track_scroll(scroll).text_sm().pb_3();
        let plan = &self.steps.plan;
        if plan.is_empty() && self.steps.done.is_empty() && self.steps.past.is_empty() && self.reviews.done.is_empty() && !self.reviewing() {
            let when = match self.review_when() {
                super::reviewer::ReviewWhen::Off => "Reviews are off for this project (Project settings → Review steps).",
                super::reviewer::ReviewWhen::Step => "A reviewer reads each step done.",
                super::reviewer::ReviewWhen::Turn => "A reviewer reads what each turn changed.",
                super::reviewer::ReviewWhen::Push => "A reviewer reads the branch before a push.",
            };
            return panel
                .child(
                    v_flex().gap_2().px_3().py_3().child(div().font_semibold().child("No plan yet")).child(div().text_xs().text_color(muted).whitespace_normal().child(
                        "The plan its agent keeps shows here as it writes it: kept with ideae's update_plan, approved in Claude Code's plan mode, \
                         Codex's, OpenCode's todos, a chat agent's. Each step it marks done has the worktree kept as it was then: its diff is in \
                         Changes, By step.",
                    )).child(div().text_xs().text_color(muted).whitespace_normal().child(when)),
                )
                .into_any_element();
        }
        if !plan.is_empty() {
            let (done, all) = progress(plan);
            panel = panel.child(head(format!("PLAN · {done}/{all}")));
            if !self.steps.file.is_empty() {
                let file = self.root.join(&self.steps.file);
                panel = panel.child(
                    div()
                        .id("plan-approved")
                        .px_3()
                        .pb_1()
                        .text_xs()
                        .text_color(crate::theme::signals(cx).accent)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child("The plan as approved, whole")
                        .on_click(cx.listener(move |t, _, window, cx| t.open_file(file.clone(), 0, window, cx))),
                );
            }
            panel = panel.children(plan_steps(plan, cx).into_iter().map(|step| step.px_3()));
        }
        if !self.steps.done.is_empty() {
            panel = panel.child(head(format!("STEPS DONE · {}", self.steps.done.len())));
            let reviewing = self.reviewing();
            panel = panel.children(self.steps.done.iter().enumerate().map(|(ix, step)| {
                let review = self.before_step(ix).map(|from| super::reviewer::Read::Steps { from, to: step.tree.clone(), texts: vec![step.text.clone()], first: ix });
                h_flex()
                    .id(("plan-step", ix))
                    .px_3()
                    .py(px(2.))
                    .gap_2()
                    .cursor_pointer()
                    .hover(|row| row.bg(cx.theme().list_hover))
                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Its diff in Changes, By step").build(window, cx))
                    .on_click(cx.listener(move |t, _, window, cx| t.show_step(ix, window, cx)))
                    .child(div().flex_none().text_color(muted).child(format!("{}.", ix + 1)))
                    .child(div().flex_1().min_w_0().whitespace_normal().child(step.text.clone()))
                    .when(step.mixed, |row| row.child(div().flex_none().text_xs().text_color(muted).child("your edits too")))
                    .when_some(review, |row, read| {
                        row.child(
                            Button::new(("plan-step-review", ix))
                                .xsmall()
                                .ghost()
                                .label("Review")
                                .disabled(reviewing)
                                .tooltip("A reviewer of its own reads this step now: an agent run")
                                .on_click(cx.listener(move |t, _, _, cx| {
                                    cx.stop_propagation();
                                    t.ask_review(read.clone(), true, cx);
                                })),
                        )
                    })
            }));
        }
        if !self.steps.past.is_empty() {
            panel = panel.child(head(format!("EARLIER PLANS · {}", self.steps.past.len())));
            for (p, past) in self.steps.past.iter().enumerate().rev() {
                let open = self.steps_view.past_open == Some(p);
                let finished = past.plan.iter().filter(|(_, s)| s == "completed").count();
                let name = past.plan.first().map_or_else(|| past.done.first().map(|s| s.text.clone()).unwrap_or_default(), |(t, _)| t.clone());
                panel = panel.child(
                    h_flex()
                        .id(("plan-past", p))
                        .px_3()
                        .py(px(2.))
                        .gap_2()
                        .items_start()
                        .cursor_pointer()
                        .hover(|row| row.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |t, _, _, cx| {
                            t.steps_view.past_open = if t.steps_view.past_open == Some(p) { None } else { Some(p) };
                            cx.notify();
                        }))
                        .child(div().flex_none().w(px(12.)).text_color(muted).child(if open { "▾" } else { "▸" }))
                        .child(div().flex_1().min_w_0().whitespace_normal().child(name))
                        .child(div().flex_none().text_xs().text_color(muted).child(format!("{finished}/{} · {}", past.plan.len(), crate::sidebar::ago(past.ended)))),
                );
                if !open {
                    continue;
                }
                if !past.file.is_empty() {
                    let file = self.root.join(&past.file);
                    panel = panel.child(
                        div()
                            .id(("plan-past-approved", p))
                            .pl(px(36.))
                            .text_xs()
                            .text_color(crate::theme::signals(cx).accent)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .child("The plan as approved, whole")
                            .on_click(cx.listener(move |t, _, window, cx| t.open_file(file.clone(), 0, window, cx))),
                    );
                }
                panel = panel.children(past.done.iter().enumerate().map(|(ix, step)| {
                    h_flex()
                        .id(SharedString::from(format!("plan-past-{p}-step-{ix}")))
                        .pl(px(36.))
                        .pr_3()
                        .py(px(2.))
                        .gap_2()
                        .cursor_pointer()
                        .hover(|row| row.bg(cx.theme().list_hover))
                        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Its diff in Changes, By step").build(window, cx))
                        .on_click(cx.listener(move |t, _, window, cx| t.show_step_of(Some(p), ix, window, cx)))
                        .child(div().flex_none().text_color(muted).child(format!("{}.", ix + 1)))
                        .child(div().flex_1().min_w_0().whitespace_normal().child(step.text.clone()))
                }));
                if past.done.is_empty() {
                    panel = panel.child(div().pl(px(36.)).text_xs().text_color(muted).child("No step of it was done."));
                }
            }
        }
        let state = self.review_state().filter(|_| self.reviewing());
        if !self.reviews.done.is_empty() || state.is_some() {
            panel = panel.child(head(match self.reviews_told() {
                Some(told) => told.to_uppercase(),
                None => "REVIEWS".into(),
            }));
            if let Some((said, _)) = state {
                panel = panel.child(div().px_3().py(px(2.)).text_color(crate::theme::signals(cx).accent).child(said));
            }
            panel = panel.children(self.reviews.done.iter().enumerate().rev().map(|(i, r)| {
                let verdict = match r.verdict.as_str() {
                    "approve" => ("approved".to_string(), crate::theme::signals(cx).good),
                    "" => ("no verdict".to_string(), muted),
                    _ => (format!("changes asked · {} finding{}", r.findings, if r.findings == 1 { "" } else { "s" }), crate::theme::signals(cx).accent),
                };
                let order = r.reading_order.clone();
                v_flex()
                    .id(("plan-review", i))
                    .px_3()
                    .py_1()
                    .gap(px(2.))
                    .child(div().min_w_0().whitespace_normal().child(r.what.clone()))
                    .child(
                        h_flex()
                            .id(("plan-review-at", i))
                            .gap_2()
                            .text_xs()
                            .child(div().text_color(verdict.1).child(verdict.0))
                            .child(div().text_color(muted).child(crate::sidebar::ago(r.at)))
                            .tooltip({
                                let at = crate::local_time::full(r.at);
                                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(at.clone()).build(window, cx)
                            }),
                    )
                    .when(!r.summary.is_empty(), |row| row.child(div().text_xs().whitespace_normal().text_color(muted).child(r.summary.clone())))
                    .when(!order.is_empty(), |row| {
                        row.child(div().text_xs().text_color(muted).child("Read in this order:")).children(order.into_iter().enumerate().map(|(j, path)| {
                            let file = self.root.join(&path);
                            div()
                                .id(SharedString::from(format!("plan-review-{i}-file-{j}")))
                                .pl_2()
                                .text_xs()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .cursor_pointer()
                                .hover(|row| row.text_color(crate::theme::signals(cx).accent))
                                .child(format!("{}. {path}", j + 1))
                                .on_click(cx.listener(move |t, _, window, cx| t.open_file(file.clone(), 0, window, cx)))
                        }))
                    })
            }));
        }
        panel.into_any_element()
    }
}

/// Steps done of a plan's, those dropped left out.
fn progress(plan: &[(String, String)]) -> (usize, usize) {
    let kept = plan.iter().filter(|(_, s)| s != "cancelled");
    kept.fold((0, 0), |(done, all), (_, s)| (done + usize::from(s == "completed"), all + 1))
}

/// The step in hand, else the next to do.
fn step_in_hand(plan: &[(String, String)]) -> Option<&str> {
    let of = |is: fn(&str) -> bool| plan.iter().find(|(_, s)| is(s)).map(|(t, _)| t.as_str());
    of(|s| s == "in_progress").or_else(|| of(|s| s != "completed" && s != "cancelled"))
}

/// A plan in a line, the same for every agent: how far it is and its step in hand; a click has all of it under the line.
fn plan_line(plan: &[(String, String)], open: bool, toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &App) -> impl IntoElement {
    let (done, all) = progress(plan);
    h_flex()
        .id("plan-line")
        .flex_1()
        .min_w_0()
        .gap_2()
        .cursor_pointer()
        .on_click(toggle)
        .child(div().flex_none().text_color(cx.theme().muted_foreground).child(format!("{} Plan {done}/{all}", if open { "▾" } else { "▸" })))
        .child(div().flex_1().min_w_0().truncate().child(step_in_hand(plan).unwrap_or("all done").to_string()))
        .when(!open, |line| {
            let text = plan.iter().map(|(t, s)| format!("{} {t}", step_mark(s))).collect::<Vec<_>>().join("\n");
            line.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx))
        })
        .test_support()
}

/// What `line` stands in over an agent's words, with the plan's steps under it while it is `open`.
fn plan_frame(line: Div, plan: &[(String, String)], open: bool, cx: &App) -> AnyElement {
    v_flex()
        .id("plan-bar")
        .flex_none()
        .px_3()
        .py_1()
        .text_xs()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(line)
        .when(open && !plan.is_empty(), |bar| {
            bar.child(v_flex().id("plan-bar-steps").test_support().pt_1().max_h(px(240.)).overflow_y_scroll().children(plan_steps(plan, cx)))
        })
        .into_any_element()
}

/// A plan over a chat that is not the task's own agent's (a question's, a subagent's): its own errand, not followed by the task.
pub(super) fn plan_aside(plan: &[(String, String)], open: bool, toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    plan_frame(h_flex().child(plan_line(plan, open, toggle, cx)), plan, open, cx)
}

/// A plan's steps, a line each: its mark, in the color of its status.
pub(super) fn plan_steps(plan: &[(String, String)], cx: &App) -> Vec<Stateful<Div>> {
    let steps = plan.iter().enumerate().map(|(i, (text, status))| {
        let color = match status.as_str() {
            "completed" | "cancelled" => cx.theme().muted_foreground,
            "in_progress" => crate::theme::signals(cx).accent,
            _ => cx.theme().foreground,
        };
        h_flex()
            .id(("plan-item", i))
            .py(px(2.))
            .gap_2()
            .items_start()
            .child(div().flex_none().w(px(12.)).text_color(color).child(step_mark(status)))
            .child(div().flex_1().min_w_0().whitespace_normal().text_color(color).child(text.clone()))
    });
    steps.collect()
}

/// A step's mark, by its status.
fn step_mark(status: &str) -> &'static str {
    match status {
        "completed" => "✓",
        "in_progress" => "▸",
        "cancelled" => "✗",
        _ => "·",
    }
}

/// The step Changes shows By step, and its diff as Changes shows a scope's.
#[derive(Default)]
pub struct StepShown {
    pub ix: Option<usize>,
    /// The worktree at it: another tree under the same number is another step.
    pub tree: String,
    pub(super) diff: super::refresh::ScopeDiff,
    /// Files marked viewed in it.
    pub viewed: BTreeMap<String, u64>,
}

impl StepShown {
    /// What `ix` shows of its patch, the files viewed in it kept.
    pub(super) fn of_parsed(ix: usize, tree: String, parsed: Option<ParsedPatch>, viewed: BTreeMap<String, u64>) -> Self {
        match parsed {
            Some(p) => StepShown { ix: Some(ix), tree, diff: super::refresh::ScopeDiff::of(p.files, p.first_lines, p.hashes, p.hunks), viewed },
            None => StepShown { ix: Some(ix), tree, viewed, ..Default::default() },
        }
    }
}

impl ChangesView {
    /// Over the diff By step: which step it is, of how many, with its text;
    /// the steps before and after a click away.
    pub(super) fn render_step_head(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let task = self.task.upgrade()?;
        let task = task.read(cx);
        let steps = task.shown_steps().1;
        let n = steps.len();
        let ix = self.step.min(n.checked_sub(1)?);
        let step = &steps[ix];
        let earlier = if task.steps_view.step_plan.is_some() { "An earlier plan · " } else { "" };
        let said = format!("{earlier}Step {} of {n}: {}{}", ix + 1, step.text, if step.mixed { " (your edits too)" } else { "" });
        let go = |to: usize| {
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.step = to;
                let task = this.task.clone();
                cx.defer(move |cx| {
                    let _ = task.update(cx, |t, cx| t.load_step(to, cx));
                });
                cx.notify();
            }
        };
        Some(
            h_flex()
                .id("changes-step-head")
                .test_support()
                .flex_none()
                .gap_2()
                .px_3()
                .py_1()
                .items_center()
                .border_b_1()
                .border_color(cx.theme().border)
                .text_sm()
                .child(Button::new("step-prev").xsmall().ghost().label("◀").disabled(ix == 0).tooltip("The step before").on_click(cx.listener(go(ix.saturating_sub(1)))))
                .child(div().flex_1().min_w_0().truncate().font_semibold().child(said))
                .child(Button::new("step-next").xsmall().ghost().label("▶").disabled(ix + 1 >= n).tooltip("The step after").on_click(cx.listener(go((ix + 1).min(n - 1)))))
                .into_any_element(),
        )
    }
}

/// Steps and commits as Changes shows them: the one shown, the plan's step, the past open.
#[derive(Default)]
pub(crate) struct StepsView {
    /// The step Changes shows By step, its diff (steps.rs).
    pub(super) step_shown: steps::StepShown,
    /// Which plan By step reads: an earlier one (its place in `steps.past`), or the plan now.
    pub(crate) step_plan: Option<usize>,
    /// The plan unfolded in the line over its agent.
    pub(super) plan_open: bool,
    /// The earlier plan unfolded in the Plan panel.
    pub(super) past_open: Option<usize>,
    /// The last snapshot of a step asked for: the next waits for it, so
    /// steps are kept in the order they were done (a remote one's are slow).
    pub(crate) steps_taking: Option<futures::future::Shared<Task<()>>>,
    /// How many times the steps started over: a snapshot asked before is not the new plan's.
    pub(super) steps_era: u64,
    /// The branch's own commits, and the one Changes shows By commit (by_commit.rs).
    pub(super) branch_commits: by_commit::BranchCommits,
    /// Counts the branch's diffs read: one moved base and another see it change.
    pub(super) branch_gen: u64,
    pub(super) commit_shown: steps::StepShown,
}

#[cfg(test)]
mod tests {
    use super::{commit_steps, newly_done, progress, step_in_hand};
    use ideae_core::plan::of_json as plan_of;
    use crate::state::{StepDone, Steps};

    #[test]
    fn a_step_dropped_is_neither_done_nor_in_hand() {
        let plan = |steps: &[(&str, &str)]| steps.iter().map(|(t, s)| (t.to_string(), s.to_string())).collect::<Vec<_>>();
        let going = plan(&[("a", "completed"), ("b", "cancelled"), ("c", "pending"), ("d", "in_progress")]);
        assert_eq!((progress(&going), step_in_hand(&going)), ((1, 3), Some("d")));
        assert_eq!(step_in_hand(&going[..3]), Some("c"), "the next to do, not the one dropped");
        assert_eq!((progress(&going[..2]), step_in_hand(&going[..2])), ((1, 1), None));
    }

    #[test]
    fn a_step_done_is_one_completed_since() {
        let plan = plan_of(r#"{"todos":[{"content":"Read the schema","status":"completed"},{"content":"Add the migration","status":"in_progress"},{"content":"Test it"}]}"#).unwrap();
        let later = vec![("Read the schema".into(), "completed".into()), ("Add the migration".into(), "completed".into()), ("Test it".into(), "completed".into())];
        assert_eq!(newly_done(&plan, &later), vec!["Add the migration".to_string(), "Test it".into()]);
    }

    /// Two steps, then more work: a commit a step on the branch as it was,
    /// what came after left uncommitted; a branch moved meanwhile is refused.
    #[test]
    fn steps_become_commits_of_their_own() {
        let dir = crate::testing::fresh("steps");
        let git = |args: &[&str]| crate::git::git_ok(&dir, args).unwrap().trim().to_string();
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@t"]);
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "start"]);
        let head = git(&["rev-parse", "HEAD"]);
        let tree = |name: &str| crate::acp::checkpoint::take(&dir, name).unwrap();
        let base = tree("t");
        std::fs::write(dir.join("a.txt"), "a\nb\n").unwrap();
        let one = tree("t");
        std::fs::write(dir.join("new.txt"), "n\n").unwrap();
        let two = tree("t");
        std::fs::write(dir.join("a.txt"), "a\nb\nc\n").unwrap();
        let step = |text: &str, tree: &str| StepDone { text: text.into(), tree: tree.into(), ..Default::default() };
        let steps = Steps { base, head: head.clone(), done: vec![step("Add b", &one), step("Add new", &two)], ..Default::default() };
        assert_eq!(commit_steps(&dir, &steps).unwrap(), 2);
        assert_eq!(git(&["log", "--format=%s", "-3"]), "Add new\nAdd b\nstart");
        assert_eq!(git(&["status", "--porcelain"]), "M a.txt", "after the last step: not committed");
        assert!(commit_steps(&dir, &steps).unwrap_err().contains("moved"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
