//! The plan an agent keeps (Claude Code's TodoWrite, a chat agent's plan),
//! followed: each step it marks done has the worktree taken as a git tree
//! then, so the work reads step by step (a diff of each), and becomes
//! commits of its own at your word. Nothing goes into the branch's history
//! by itself. Before a push, a reviewer of its own may read the branch
//! (workspace/steps_ui.rs).

use super::*;
use crate::state::{StepDone, Steps};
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

/// A plan as its agent gives it: each step's text and status, from the
/// input of Claude Code's TodoWrite (`todos`: content, status) or a list of
/// the same; none when it is no plan.
pub fn plan_of(json: &str) -> Option<Vec<(String, String)>> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let items = v.get("todos").unwrap_or(&v).as_array()?;
    let plan: Vec<(String, String)> = items
        .iter()
        .filter_map(|i| {
            let text = i.get("content").or_else(|| i.get("text")).or_else(|| i.get("subject")).and_then(|t| t.as_str())?.trim();
            let status = i.get("status").and_then(|s| s.as_str()).unwrap_or("pending");
            (!text.is_empty()).then(|| (text.to_string(), status.to_string()))
        })
        .collect();
    (!plan.is_empty()).then_some(plan)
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
fn snapshot(root: &Path, branch: &str) -> Option<String> {
    let _one = TAKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    crate::acp::checkpoint::take(root, &thread(branch))
}

/// Files the steps' commits would add that HEAD has not: files the agent
/// made, and what lay untracked in the worktree. Not for the UI thread.
pub fn new_files(root: &Path, steps: &Steps) -> Vec<String> {
    let Some(last) = steps.done.last() else { return Vec::new() };
    git::git_status(root, &["diff", "--name-only", "--diff-filter=A", "HEAD", &last.tree]).map(|o| o.lines().map(str::to_string).collect()).unwrap_or_default()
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
    let head = git::git_status(root, &["rev-parse", "HEAD"])?.trim().to_string();
    if head != steps.head {
        return Err("The branch has moved since the plan began (a commit, a pull): its steps no longer stand on it. Commit as usual.".into());
    }
    let head_tree = git::git_status(root, &["rev-parse", "HEAD^{tree}"])?.trim().to_string();
    let mut parent = head;
    let mut tree = head_tree;
    let mut made = 0;
    let commit = |tree: &str, parent: &str, message: &str| -> Result<String, String> { git::git_status(root, &["commit-tree", tree, "-p", parent, "-m", message]).map(|c| c.trim().to_string()) };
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
    git::git_status(root, &["reset", "-q", &parent])?;
    Ok(made)
}

impl TaskView {
    /// The plan its agent gave, now: a step marked done has the worktree
    /// taken; the first plan has it taken as it was before.
    pub fn plan_changed(&mut self, plan: Vec<(String, String)>, cx: &mut Context<Self>) {
        if plan == self.steps.plan {
            return;
        }
        // Another plan altogether: its steps start a list of their own.
        if !same_plan(&self.steps.plan, &plan) && !self.steps.base.is_empty() {
            self.steps = Steps { reviewed: std::mem::take(&mut self.steps.reviewed), ..Steps::default() };
        }
        let done = newly_done(&self.steps.plan, &plan);
        let first = self.steps.base.is_empty();
        let was_head = self.steps.head.clone();
        self.steps.plan = plan;
        cx.notify();
        if crate::hosts::is_remote(&self.root) || (done.is_empty() && !first) {
            return;
        }
        let (root, branch) = (self.root.clone(), self.branch_info.head.clone());
        let branch = if branch.is_empty() { "task".to_string() } else { branch };
        cx.spawn(async move |this, cx| {
            let taken = cx
                .background_spawn(async move {
                    let rev = |what: &str| git::git_status(&root, &["rev-parse", what]).ok().map(|h| h.trim().to_string()).unwrap_or_default();
                    let head = (rev("HEAD"), rev("HEAD^{tree}"));
                    (snapshot(&root, &branch), head, take_user_saved(&root))
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                let (Some(tree), (head, head_tree), mixed) = taken else { return };
                // Committed or pulled meanwhile: the steps before stand on a branch that is no more; these start again from here.
                let moved = !first && head != was_head;
                if moved {
                    t.steps = Steps { plan: std::mem::take(&mut t.steps.plan), reviewed: std::mem::take(&mut t.steps.reviewed), ..Steps::default() };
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
                t.steps.done.push(StepDone { text: done.join("; "), tree, at: crate::state::now(), mixed });
                cx.notify();
            });
        })
        .detach();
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

    /// The diff of a step done: from the one before it (or the plan's
    /// start) to it.
    pub fn show_step(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = self.steps.done.get(ix).cloned() else { return };
        let from = if ix == 0 { self.steps.base.clone() } else { self.steps.done[ix - 1].tree.clone() };
        if from.is_empty() {
            return;
        }
        let root = self.root.clone();
        let what = format!("Step {}: {}", ix + 1, step.text);
        let told = what.clone();
        let source: DiffSource = std::sync::Arc::new(move || (told.clone(), git::git_status(&root, &["diff", &from, &step.tree]).unwrap_or_default()));
        let label: String = format!("Step {}", ix + 1);
        self.show_diff_tab(label, source, window, cx);
    }

    /// The steps done made commits of their own, at your word: the files
    /// they would add told first.
    pub fn commit_steps_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.steps.done.is_empty() {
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
                        // Committed: the steps are history now, a new plan starts from here.
                        t.steps = Steps { reviewed: std::mem::take(&mut t.steps.reviewed), ..Steps::default() };
                    }
                    Err(e) => window.push_notification(Notification::error(e).title("Not committed by step"), cx),
                }
                let _ = t.refresh_tx.try_send(());
                cx.notify();
            });
        })
        .detach();
    }

    /// Over the agent's tab, while a plan has steps not done: where it is,
    /// and its steps done, each a diff.
    pub(super) fn render_plan_bar(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.tabs.get(ix)?.agent? == Who::Main).then_some(())?;
        let plan = &self.steps.plan;
        if plan.is_empty() && self.steps.done.is_empty() {
            return None;
        }
        let total = plan.len();
        let done = plan.iter().filter(|(_, s)| s == "completed").count();
        // A chat agent's plan is drawn in its chat already: here only its steps done.
        let chat = self.agent_chat(Who::Main).is_some();
        let current = plan.iter().find(|(_, s)| s == "in_progress").or_else(|| plan.iter().find(|(_, s)| s != "completed")).map(|(t, _)| t.clone());
        if chat && self.steps.done.is_empty() {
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
        Some(
            h_flex()
                .id("plan-bar")
                .flex_none()
                .gap_2()
                .px_3()
                .py_1()
                .text_xs()
                .border_b_1()
                .border_color(cx.theme().border)
                .when(!chat && total > 0, |bar| {
                    bar.child(div().flex_none().text_color(muted).child(format!("Plan {done}/{total}")))
                        .child(div().flex_1().min_w_0().truncate().child(current.clone().unwrap_or_else(|| "all done".into())))
                        .tooltip({
                            let lines: Vec<String> = plan.iter().map(|(t, s)| format!("{} {t}", match s.as_str() { "completed" => "✓", "in_progress" => "▸", _ => "·" })).collect();
                            let text = lines.join("\n");
                            move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
                        })
                })
                .when(chat || total == 0, |bar| bar.child(div().flex_1()))
                .when(!steps.is_empty(), |bar| {
                    let n = steps.len();
                    bar.child(
                        Button::new("plan-steps")
                            .xsmall()
                            .ghost()
                            .label(format!("{n} step{} done ▾", if n == 1 { "" } else { "s" }))
                            .tooltip("Each step's diff, as the worktree was when its agent marked it done; or the steps made commits of their own")
                            .dropdown_menu(menu),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{commit_steps, newly_done, plan_of};
    use crate::state::{StepDone, Steps};

    #[test]
    fn a_plan_is_read_as_its_agent_writes_it() {
        let todo = r#"{"todos":[{"content":"Read the schema","status":"completed","activeForm":"Reading"},{"content":"Add the migration","status":"in_progress"},{"content":"  ","status":"pending"},{"content":"Test it"}]}"#;
        let plan = plan_of(todo).unwrap();
        assert_eq!(plan, vec![("Read the schema".into(), "completed".into()), ("Add the migration".into(), "in_progress".into()), ("Test it".into(), "pending".into())]);
        assert_eq!(plan_of(r#"[{"text":"One","status":"completed"}]"#).unwrap().len(), 1, "a chat agent's list");
        assert_eq!(plan_of("{}"), None);
        assert_eq!(plan_of("not json"), None);
        let later = vec![("Read the schema".into(), "completed".into()), ("Add the migration".into(), "completed".into()), ("Test it".into(), "completed".into())];
        assert_eq!(newly_done(&plan, &later), vec!["Add the migration".to_string(), "Test it".into()]);
    }

    /// Two steps, then more work: a commit a step on the branch as it was,
    /// what came after left uncommitted; a branch moved meanwhile is refused.
    #[test]
    fn steps_become_commits_of_their_own() {
        let dir = std::env::temp_dir().join(format!("ideae-steps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| crate::git::git_status(&dir, args).unwrap().trim().to_string();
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
