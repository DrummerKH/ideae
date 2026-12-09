//! A review before a push: a reviewer of the task's own, beside its agent,
//! reads what goes out, step by step where the agent kept a plan
//! (task/steps.rs), and puts what holds on its lines in Changes.

use super::*;
use crate::state::Steps;

/// What the reviewer is told.
pub(super) fn review_prompt(steps: &Steps, base: &str) -> String {
    let base = if base.trim().is_empty() { "the remote's default branch".to_string() } else { format!("`{}`", base.trim()) };
    let mut told = format!(
        "[Sent by ideae, not typed: a review before this branch is pushed.]\n\
         You are an independent reviewer: you did not write this branch, and what its author says of it is no evidence. \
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
    told.push_str(
        "\n\nThen what breaks: a bug, a case not handled, a risk, a test missing for what changed. Try each finding before you keep it \
         (the code around it, a quick test where there is one). Put those that hold on their lines with report_findings (ideae's tool), \
         each with its severity (blocker, major, minor, nit) and a concrete case where it fails. End with one line: ready to push, or what must change first.",
    );
    told
}

fn short(tree: &str) -> &str {
    tree.get(..12).unwrap_or(tree)
}

impl Workspace {
    /// The task's Push held: its reviewer asked, beside its agent.
    pub(super) fn review_before_push(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(root) else { return };
        let Some(view) = self.projects[pi].tasks[ti].view.clone() else { return };
        let steps = view.read(cx).steps_standing();
        let prompt = review_prompt(&steps, &self.projects[pi].values().base);
        self.ask_in_task(root, prompt, "Review before push".to_string(), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::review_prompt;
    use crate::state::{StepDone, Steps};

    #[test]
    fn a_reviewer_is_told_each_step_and_to_change_nothing() {
        let steps = Steps { base: "aaaaaaaaaaaaaaaa".into(), done: vec![StepDone { text: "Add the migration".into(), tree: "bbbbbbbbbbbbbbbb".into(), ..Default::default() }], ..Default::default() };
        let told = review_prompt(&steps, "develop");
        assert!(told.contains("1. Add the migration (`git diff aaaaaaaaaaaa bbbbbbbbbbbb`)"), "{told}");
        assert!(told.contains("change no file") && told.contains("report_findings") && told.contains("`develop`"));
        assert!(!review_prompt(&Steps::default(), "").contains("kept a plan"), "no plan: the branch alone");
    }
}
