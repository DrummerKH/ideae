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

    /// A plan as each agent gives it, in the shapes they send: Claude Code's
    /// plan put up for approval (a hook's input as it came), its steps then
    /// kept with ideae's update_plan tool, each step done kept as a tree and
    /// read By step; OpenCode's todos; and what is not the task's plan left
    /// out: a subagent's list, a question's.
    #[cfg(unix)]
    #[gpui_kit::test]
    fn a_plan_comes_from_every_agent_and_its_steps_are_kept(cx: &mut gpui_kit::TestAppContext) {
        use crate::agent::HookEvent;
        use crate::state::{ProjectState, State};
        use crate::task::TaskView;
        use crate::workspace::Workspace;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions, px, size};
        use serde_json::json;

        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        cx.executor().allow_parking();
        let dir = std::env::temp_dir().join(format!("ideae-plan-from-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |script: &str| assert!(std::process::Command::new("bash").arg("-ec").arg(script).current_dir(&dir).status().unwrap().success(), "{script}");
        sh("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo 'fn main() {}' > main.rs; git add main.rs; git commit -qm base");
        let repo = dir.join("repo").canonicalize().unwrap();
        // SAFETY: set before anything of the app reads them, one window at a time.
        unsafe {
            std::env::set_var("IDEAE_STATE", dir.join("state.json"));
            std::env::set_var("IDEAE_NO_DAEMON", "1");
        }
        let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
        std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
        crate::state::set_settings(crate::state::Settings { notifications: false, pr_status: false, ..Default::default() });
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_cn::init(cx);
            crate::theme::init(cx);
        });
        let (handle, workspace) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx))).expect("a test window")
        });
        cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
        cx.run_until_parked();
        let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
        let wait = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&mut TestAppContext) -> bool| {
            for _ in 0..1000 {
                cx.run_until_parked();
                if done(cx) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("{what}");
        };
        let plan = |cx: &mut TestAppContext| task.read_with(cx, |t, _| t.steps.plan.clone());
        let texts = |cx: &mut TestAppContext| plan(cx).into_iter().map(|(t, _)| t).collect::<Vec<_>>();
        let hear = |cx: &mut TestAppContext, name: &str, payload: serde_json::Value, agent: Option<&str>| {
            let event = HookEvent { task: repo.clone(), agent: agent.map(str::to_string), event: name.into(), plan: ideae_core::hook::plan_of(name, &payload), ..HookEvent::default() };
            cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.on_hook(event, window, cx))).unwrap();
        };
        let update_plan = |cx: &mut TestAppContext, agent: Option<&str>, steps: &[(&str, &str)]| {
            let args = json!({ "plan": steps.iter().map(|(step, status)| json!({ "step": step, "status": status })).collect::<Vec<_>>() });
            let request = crate::mcp::Request { root: repo.clone(), token: String::new(), tool: "update_plan".into(), args, agent: agent.map(str::to_string) };
            let (answer, answered) = async_channel::bounded(1);
            cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.on_mcp(request, answer, window, cx))).unwrap();
            for _ in 0..1000 {
                cx.run_until_parked();
                if let Ok(answer) = answered.try_recv() {
                    return answer;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("update_plan unanswered");
        };

        // Claude Code's plan put up for approval, as its hook gave it (2.1.345): not yet when it is asked (it may be
        // rejected), once it is approved.
        let text = "# Plan: rename main.rs to app.rs, a greeting function, a test\n\n## Context\nOne file, `main.rs` (`fn main() {}`), no Cargo project.\n\n## Steps\n1. Rename `main.rs` to `app.rs` (untracked: a plain `mv`, not `git mv`).\n2. Add `greeting() -> String` to `app.rs`, returning `\"hi\"`. Call it from `main`.\n3. Add a `#[cfg(test)] mod tests` with `assert_eq!(greeting(), \"hi\")`.\n\n## Verification\n`rustc --test app.rs` passes.\n";
        let asked = json!({ "session_id": "9611d9e7", "hook_event_name": "PreToolUse", "permission_mode": "plan", "tool_name": "ExitPlanMode", "tool_input": { "plan": text, "planFilePath": "/home/u/.claude/plans/a-plan.md" } });
        hear(cx, "PreToolUse", asked, None);
        assert!(plan(cx).is_empty(), "asked, not approved yet");
        let approved = json!({ "session_id": "9611d9e7", "hook_event_name": "PostToolUse", "tool_name": "ExitPlanMode", "tool_input": {}, "tool_response": { "plan": text, "isAgent": false, "filePath": "/home/u/.claude/plans/a-plan.md" } });
        hear(cx, "PostToolUse", approved, None);
        assert_eq!(texts(cx), ["Rename main.rs to app.rs (untracked: a plain mv, not git mv).", "Add greeting() -> String to app.rs, returning \"hi\". Call it from main.", "Add a #[cfg(test)] mod tests with assert_eq!(greeting(), \"hi\")."]);
        assert!(plan(cx).iter().all(|(_, s)| s == "pending"));
        wait(cx, "the plan's start taken", &|cx| task.read_with(cx, |t, _| !t.steps.base.is_empty()));
        assert_eq!(task.read_with(cx, |t, _| t.plan_progress()), Some((0, 3)));
        // Its whole text kept in the worktree's results, for the Plan panel to open.
        wait(cx, "the approved plan kept", &|cx| task.read_with(cx, |t, _| !t.steps.file.is_empty()));
        let kept = task.read_with(cx, |t, _| t.steps.file.clone());
        assert!(kept.starts_with(".ideae/out/plan-") && std::fs::read_to_string(repo.join(&kept)).unwrap().contains("## Verification"), "{kept}");

        // A subagent's list (its calls carry agent_id) and a question's plan are not the task's.
        hear(cx, "PreToolUse", json!({ "tool_name": "TodoWrite", "agent_id": "a1b2", "tool_input": { "todos": [{ "content": "Its own part", "status": "in_progress" }] } }), None);
        hear(cx, "PreToolUse", json!({ "tool_name": "TodoWrite", "tool_input": { "todos": [{ "content": "A question's errand", "status": "in_progress" }] } }), Some("q-1"));
        assert!(update_plan(cx, Some("q-1"), &[("A question's errand", "in_progress")]).error);
        // A subagent of Claude Code calls ideae's update_plan too: its hook tells the call is its own.
        let part = json!({ "plan": [{ "step": "Its own part", "status": "in_progress" }] });
        let sub = ideae_core::status::Sub { child: Some("a1b2".into()), kind: Some("Explore".into()), ..Default::default() };
        let event = HookEvent { task: repo.clone(), event: "PreToolUse".into(), call: Some(ideae_core::hook::call_of("mcp__ideae__update_plan", &part)), sub, ..HookEvent::default() };
        cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.on_hook(event, window, cx))).unwrap();
        assert!(update_plan(cx, None, &[("Its own part", "in_progress")]).error, "a subagent's plan");
        assert_eq!(texts(cx).len(), 3, "still the task's plan");

        // Approved, its agent keeps the plan with ideae's tool, in the same words: steps done are kept as they end.
        let (one, two, three) = ("Rename main.rs to app.rs (untracked: a plain mv, not git mv).", "Add greeting() -> String to app.rs, returning \"hi\". Call it from main.", "Add a #[cfg(test)] mod tests with assert_eq!(greeting(), \"hi\").");
        assert!(!update_plan(cx, None, &[(one, "in_progress"), (two, "pending"), (three, "pending")]).error);
        std::fs::rename(repo.join("main.rs"), repo.join("app.rs")).unwrap();
        let told = update_plan(cx, None, &[(one, "completed"), (two, "in_progress"), (three, "pending")]);
        assert_eq!(told.text, "The plan is shown: 1 of 3 steps done.");
        assert_eq!(task.read_with(cx, |t, _| t.steps.done.len()), 1, "answered once the step is taken: the agent's next edits are the next step's");
        std::fs::write(repo.join("app.rs"), "fn greeting() -> String { \"hi\".into() }\nfn main() { println!(\"{}\", greeting()); }\n").unwrap();
        std::fs::write(repo.join("notes.txt"), "kept apart\n").unwrap();
        update_plan(cx, None, &[(one, "completed"), (two, "done"), (three, "in progress")]);
        assert_eq!(task.read_with(cx, |t, _| t.steps.done.len()), 2);
        assert_eq!(task.read_with(cx, |t, _| t.plan_progress()), Some((2, 3)));
        assert_eq!(task.read_with(cx, |t, _| t.steps.done.iter().map(|s| s.text.clone()).collect::<Vec<_>>()), [one, two]);
        // A todo list of its own beside it, in other words: the plan followed goes on, its steps kept.
        hear(cx, "PreToolUse", json!({ "tool_name": "TodoWrite", "tool_input": { "todos": [{ "content": "Write the test", "status": "in_progress" }] } }), None);
        assert_eq!(texts(cx).len(), 3);
        assert_eq!(task.read_with(cx, |t, _| t.steps.done.len()), 2);

        // Each step's own diff, as By step reads it.
        let trees = task.read_with(cx, |t, _| (t.steps.base.clone(), t.steps.done[0].tree.clone(), t.steps.done[1].tree.clone()));
        let diff = |from: &str, to: &str| crate::git::git_status(&repo, &["diff", "--name-status", from, to]).unwrap();
        assert_eq!(diff(&trees.0, &trees.1), "R100\tmain.rs\tapp.rs\n");
        assert_eq!(diff(&trees.1, &trees.2), "M\tapp.rs\nA\tnotes.txt\n");

        // Done, OpenCode's todos, as its plugin tells them (no status of their own): another plan, its steps start again.
        update_plan(cx, None, &[(one, "completed"), (two, "completed"), (three, "completed")]);
        hear(cx, "Plan", json!({ "session_id": "ses_1", "tool_name": "todowrite", "tool_input": { "todos": [{ "content": "Write docs", "status": "in_progress", "priority": "high", "id": "1" }, { "content": "Drop the old flag", "status": "cancelled", "priority": "low", "id": "2" }] } }), None);
        assert_eq!(plan(cx), vec![("Write docs".to_string(), "in_progress".to_string()), ("Drop the old flag".to_string(), "cancelled".to_string())]);
        assert_eq!(task.read_with(cx, |t, _| t.plan_progress()), None, "one step left to do is no progress to tell");
        // The plan before is kept, its steps done still read By step, its approved text still at hand.
        let past = task.read_with(cx, |t, _| t.steps.past.clone());
        assert_eq!(past.len(), 1);
        assert_eq!((past[0].done.len(), past[0].plan.len(), past[0].file.as_str()), (2, 3, kept.as_str()));
        assert!(task.read_with(cx, |t, _| t.steps.done.is_empty() && t.shown_steps().1.is_empty()));
        cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.show_step_of(Some(0), 1, window, cx))).unwrap();
        assert_eq!(task.read_with(cx, |t, _| t.shown_steps().1.iter().map(|s| s.text.clone()).collect::<Vec<_>>()), [one, two]);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("changes-step-head").is_some(), "an earlier plan's step over its diff");
        })
        .unwrap();
        // By step chosen again in Changes' toolbar is the plan now's.
        task.update(cx, |t, cx| t.steps_of_now(cx));
        assert!(task.read_with(cx, |t, _| t.step_plan.is_none() && t.shown_steps().1.is_empty()));

        // OpenCode's list left unfinished, ideae's update_plan in other words is still taken: it is asked for.
        let (docs, tests) = ("Document the greeting", "Test the docs' example");
        let told = update_plan(cx, None, &[(docs, "in_progress"), (tests, "pending")]);
        assert_eq!((told.text.as_str(), texts(cx)), ("The plan is shown: 0 of 2 steps done.", vec![docs.to_string(), tests.to_string()]));
        // Codex's rollout read again brings its last plan again: no news, not even once the plan now is done.
        let codex = vec![("Its own old plan".to_string(), "completed".to_string()), ("Its last step".to_string(), "pending".to_string())];
        task.update(cx, |t, cx| t.plan_changed(codex.clone(), crate::task::steps::PlanFrom::Kept("codex"), cx));
        assert_eq!(texts(cx), [docs, tests], "ideae's plan unfinished goes on");
        std::fs::write(repo.join("README.md"), "greeting\n").unwrap();
        // Two steps done at once, not waited for: kept in their order, however their snapshots go.
        task.update(cx, |t, cx| {
            t.plan_changed(vec![(docs.into(), "completed".into()), (tests.into(), "in_progress".into())], crate::task::steps::PlanFrom::Kept("todo"), cx);
            t.plan_changed(vec![(docs.into(), "completed".into()), (tests.into(), "completed".into())], crate::task::steps::PlanFrom::Kept("todo"), cx);
        });
        wait(cx, "the steps' snapshots taken", &|cx| task.read_with(cx, |t, _| t.steps_taking.is_none()));
        task.update(cx, |t, cx| t.plan_changed(codex.clone(), crate::task::steps::PlanFrom::Kept("codex"), cx));
        assert_eq!(texts(cx), [docs, tests], "the same plan of Codex's, read again");
        assert_eq!(task.read_with(cx, |t, _| t.steps.done.iter().map(|s| s.text.clone()).collect::<Vec<_>>()), [docs]);

        // An approved plan's text written after another plan came: it goes with its own plan, among those before.
        task.update(cx, |t, cx| {
            t.keep_approved_plan("# The docs' plan".into(), cx);
            t.plan_changed(vec![("Ship it".into(), "in_progress".into()), ("Tell them".into(), "pending".into())], crate::task::steps::PlanFrom::Kept("ideae"), cx);
        });
        wait(cx, "the text kept with its plan", &|cx| task.read_with(cx, |t, _| t.steps.past.last().is_some_and(|p| !p.file.is_empty())));
        assert!(task.read_with(cx, |t, _| t.steps.file.is_empty()), "not the new plan's");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
