//! The task's reviewer asked (task/reviewer.rs): a question in the task,
//! beside its agent, of the project's reviewer agent or the task's own. A
//! review before a push reads what goes out, step by step where the agent
//! kept a plan (task/steps.rs); one of a step or a turn is told its diff.

use super::*;
use crate::state::Steps;

/// What the reviewer before a push is told.
pub(super) fn review_prompt(steps: &Steps, base: &str, check: &str) -> String {
    let base = if base.trim().is_empty() { "the remote's default branch".to_string() } else { format!("`{}`", base.trim()) };
    let mut told = format!(
        "[Sent by ideae, not typed: a review before this branch is pushed.]\n\
         You are an independent, read-only reviewer: you did not write this branch, and what its author says of it is no evidence. \
         Leave the repository as it is: change no file, commit nothing, push nothing.\n\n\
         What goes out: the commits not on the remote yet (`git log -p @{{upstream}}..HEAD`; with no upstream, those since {base}) \
         and what is not committed (`git diff HEAD`)."
    );
    let mut from = steps.base.clone();
    if !steps.done.is_empty() && !from.is_empty() {
        told.push_str("\n\nIts agent kept a plan; each step done, with the worktree as it was then:");
        for (ix, step) in steps.done.iter().enumerate() {
            told.push_str(&format!("\n{}. {} (`git diff {} {}`){}", ix + 1, step.text, short(&from), short(&step.tree), if step.mixed { ", with edits of the user's" } else { "" }));
            from = step.tree.clone();
        }
        told.push_str("\nFor each step: does it do what it says, does it go beyond it.");
    }
    told.push_str(&format!("\n\n{check}"));
    told.push_str(crate::task::reviewer::REVIEW_END);
    told
}

fn short(tree: &str) -> &str {
    tree.get(..12).unwrap_or(tree)
}

impl Workspace {
    /// The task's Push held: its reviewer asked, in view.
    pub(super) fn review_before_push(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(root) else { return };
        let Some(view) = self.projects[pi].tasks[ti].view.clone() else { return };
        let (steps, check) = view.read_with(cx, |t, _| (t.steps_standing(), t.check_told()));
        let prompt = review_prompt(&steps, &self.projects[pi].values().base, &check);
        self.start_reviewer(root, prompt, "Review before push".to_string(), false, window, cx);
    }

    /// A reviewer asked in the task at `root`, of the project's reviewer
    /// agent (its layers) or the task's own; `quiet`, the window stays on
    /// what you look at. The automatic review of before is closed once the
    /// new one is asked: they would pile up under the task.
    pub(super) fn start_reviewer(&mut self, root: &Path, prompt: String, title: String, quiet: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, _)) = self.find(root) else { return };
        let reviewer = self.projects[pi].values().reviewer.trim().to_string();
        let profile = if reviewer.is_empty() { self.find(root).and_then(|(pi, ti)| self.projects[pi].tasks[ti].sessions.last()).map(|s| s.profile.clone()).unwrap_or_default() } else { reviewer };
        let then: questions::AskedThen = Box::new(move |this: &mut Workspace, path: &Path, asked: Option<u32>, window: &mut Window, cx: &mut Context<Workspace>| {
            let Some(view) = this.find(path).and_then(|(pi, ti)| this.projects[pi].tasks[ti].view.clone()) else { return };
            let before = view.update(cx, |t, cx| t.reviewer_asked(asked, cx));
            if let Some(before) = before.filter(|before| Some(*before) != asked) {
                this.close_question(path, before, window, cx);
            }
            this.save_later(cx);
        });
        self.ask_in_task(root, prompt, title, profile, quiet, Some(then), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::review_prompt;
    use crate::state::{StepDone, Steps};

    #[test]
    fn a_reviewer_is_told_each_step_and_to_change_nothing() {
        let steps = Steps { base: "aaaaaaaaaaaaaaaa".into(), done: vec![StepDone { text: "Add the migration".into(), tree: "bbbbbbbbbbbbbbbb".into(), ..Default::default() }], ..Default::default() };
        let told = review_prompt(&steps, "develop", "No check is set up for this project.");
        assert!(told.contains("1. Add the migration (`git diff aaaaaaaaaaaa bbbbbbbbbbbb`)"), "{told}");
        assert!(told.contains("change no file") && told.contains("report_findings") && told.contains("`develop`") && told.contains("verdict"));
        assert!(told.contains("No check is set up"));
        assert!(!review_prompt(&Steps::default(), "", "").contains("kept a plan"), "no plan: the branch alone");
    }
}
