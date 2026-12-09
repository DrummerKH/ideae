//! A prompt you sent to a task's agent, heard by its hook or its chat: what
//! you wrote again across the project's tasks is offered over the agent's
//! tab to keep as a rule (task/repeats.rs). What ideae put in its input (a
//! new task's prompt, a ticket's, a review asked) is not counted.

use std::path::Path;

use gpui_kit::*;

use super::Workspace;

impl Workspace {
    /// `text` sent to the main agent of the task at `task`: its own part
    /// looked for in the project's earlier prompts, off the UI thread.
    pub(super) fn prompt_sent(&mut self, task: &Path, text: &str, cx: &mut Context<Self>) {
        if !crate::state::with_settings(|s| s.offer_rules) {
            return;
        }
        let Some((pi, ti)) = self.find(task) else { return };
        let Some(view) = self.projects[pi].tasks[ti].view.clone() else { return };
        let Some(own) = view.update(cx, |t, _| t.own_part(text)) else { return };
        let project = self.projects[pi].path.display().to_string();
        let root = task.to_path_buf();
        cx.spawn(async move |_, cx| {
            let (key, words) = (project.clone(), own.clone());
            let repeat = cx
                .background_spawn(async move {
                    // What the task's rules say already is not offered.
                    let rules: String = ["CLAUDE.md", "AGENTS.md"].iter().filter_map(|f| crate::hostfs::read_to_string(&root.join(f)).ok()).collect::<Vec<_>>().join("\n");
                    crate::prompts::Store::here().heard(&key, &root.display().to_string(), &words, crate::prompts::today(), &rules)
                })
                .await;
            if let Some(repeat) = repeat {
                let offer = crate::task::Offer { text: own, tasks: repeat.tasks, since: repeat.since, project };
                let _ = view.update(cx, |t, cx| t.offer_rule(offer, cx));
            }
        })
        .detach();
    }
}
