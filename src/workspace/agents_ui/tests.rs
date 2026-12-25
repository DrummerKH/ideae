#[cfg_attr(not(unix), allow(unused_imports))]
use super::Workspace;
#[cfg_attr(not(unix), allow(unused_imports))]
use crate::state::{ProjectState, State};
#[test]
fn the_next_agent_is_told_where_the_work_stands() {
    let text = super::handoff("Fix login", "Fix the login form: it drops the password.", "Claude Code", Some("Fixed the form; tests still fail."), Some("abc123"));
    for part in ["another agent (Claude Code)", "git diff abc123", "The task: Fix login", "<task>\nFix the login form", "<previous>\nFixed the form; tests still fail.\n</previous>"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    let bare = super::handoff("Fix login", "Fix login", "Codex", None, None);
    assert!(!bare.contains("<task>") && !bare.contains("<previous>") && bare.contains("git diff the branch's base"), "{bare}");
}

/// Two variants of a task with two agents, on a real repository with
/// real terminals: A runs a stand-in for Claude Code (it writes down
/// how it was started), B any other program (a stand-in that writes
/// for a while, rings the bell and reads what it is given). A starts
/// under a session id the app chose and resumes it; B's status is
/// guessed from its terminal; A is then carried on by B's agent, told
/// where the work stands.
///
/// `cargo test -- --ignored two_agents` after changing agents.
#[cfg(unix)]
#[gpui_kit::test]
#[ignore]
fn two_agents_in_two_variants_and_one_carried_on(cx: &mut gpui_kit::TestAppContext) {
    use crate::agent::{AgentStatus, HookEvent};
    use crate::agents::{Kind, Profile};
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-agents-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    crate::testing::new_repo(&dir, "echo one > f.txt; git add f.txt; git commit -qm base");
    let repo = dir.join("repo").canonicalize().unwrap();
    let script = |name: &str, body: &str| {
        let path = dir.join("bin").join(name);
        crate::testing::script(&path, format!("#!/bin/sh\n{body}\n"));
        path
    };
    // Claude Code's stand-in: how it was started, then it waits.
    let claude = script("claude", "echo \"$@\" > \"$PWD/.claude-args\"\nexec sleep 60");
    // Another agent: its account, then a few lines of work, the bell, and what it is told.
    // It writes till the test lets it finish (a file), then rings: done at the bell, not after a quiet while.
    let finish = dir.join("finish");
    let other = script("other", &format!("echo \"$OTHER_ACCOUNT\" > \"$PWD/.other-env\"\nwhile [ ! -f '{}' ]; do echo working; sleep 0.2; done\nprintf 'done\\a\\n'\nexec cat > \"$PWD/.other-told\"", finish.display()));

    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let mut settings = crate::state::Settings { notifications: false, pr_status: false, sleep_terminal_agents: true, ..Default::default() };
    settings.agents = vec![
        Profile { command: claude.display().to_string(), ..Profile::claude_code() },
        Profile { id: "other".into(), name: "Other".into(), kind: Kind::Generic, command: other.display().to_string(), env: [("OTHER_ACCOUNT".to_string(), "second".to_string())].into(), ..Default::default() },
    ];
    crate::state::set_settings(settings);
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), None, None, window, cx)))
    });
    let step = |cx: &mut gpui_kit::TestAppContext, act: &mut dyn FnMut(&mut Workspace, &mut gpui_kit::Window, &mut gpui_kit::Context<Workspace>)| {
        cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| act(w, window, cx))).unwrap();
        cx.run_until_parked();
    };
    let wait = |cx: &mut gpui_kit::TestAppContext, what: &str, done: &mut dyn FnMut(&mut gpui_kit::TestAppContext) -> bool| {
        for _ in 0..1500 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            // The app's timers keep the time the test does.
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
        }
        panic!("waited in vain for {what}");
    };

    step(cx, &mut |w, window, cx| w.create_task(0, "Fix login".into(), "Make the file.".into(), vec![String::new(), String::new()], vec!["claude".into(), "other".into()], window, cx));
    let paths: Vec<std::path::PathBuf> = workspace.update(cx, |w, _| w.projects[0].work().iter().map(|t| t.path.clone()).collect());
    assert_eq!(paths.len(), 2);
    let (a, b) = (paths[0].clone(), paths[1].clone());
    wait(cx, "both agents to start", &mut |_| a.join(".claude-args").is_file() && b.join(".other-env").is_file());

    // A: Claude Code under the id the app chose, unasked as variants are, with the hooks.
    let args = std::fs::read_to_string(a.join(".claude-args")).unwrap();
    let id = workspace.update(cx, |w, _| {
        let t = &w.projects[0].work()[0];
        assert_eq!((t.agent.as_str(), t.sessions.len()), ("claude", 1));
        t.sessions[0].id.clone().expect("an id chosen")
    });
    assert!(args.contains(&format!("--session-id {id}")) && args.contains("--permission-mode auto") && args.contains("--settings"), "{args}");
    // B: the other program, with its profile's environment.
    assert_eq!(std::fs::read_to_string(b.join(".other-env")).unwrap().trim(), "second");
    workspace.update(cx, |w, _| {
        let t = &w.projects[0].work()[1];
        assert_eq!((t.sessions[0].profile.as_str(), t.sessions[0].id.as_deref()), ("other", None));
    });

    // Claude Code says it runs another session (a /clear): a restart resumes that one.
    step(cx, &mut |w, window, cx| {
        let event = HookEvent { task: a.clone(), agent: None, event: "SessionStart".into(), message: None, kind: None, file: None, said: None, replayed: None, session: Some("after-clear".into()), guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
        w.on_hook(event, window, cx);
    });
    workspace.update(cx, |w, cx| {
        let t = &w.projects[0].work()[0];
        assert_eq!(t.sessions.iter().map(|s| s.id.clone().unwrap_or_default()).collect::<Vec<_>>(), [id.clone(), "after-clear".to_string()], "the session before the clear stays in the history");
        let again = t.live.view.as_ref().unwrap().read(cx).agent.launch.as_ref().unwrap().again().command();
        assert!(again.contains("--resume after-clear"), "{again}");
        assert_eq!(w.snapshot(cx).projects[0].tasks.iter().find(|t| !t.main).unwrap().sessions.last().and_then(|s| s.id.as_deref()), Some("after-clear"), "kept in the state");
    });

    // The end of the session before is none of this one's; a turn's end in it says the agent went back to it.
    workspace.update(cx, |w, _| {
        let of_before = |event: &str| HookEvent { task: a.clone(), agent: None, event: event.into(), message: None, kind: None, file: None, said: None, replayed: None, session: Some(id.clone()), guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
        assert!(w.of_a_session_before(&of_before("SessionEnd")) && !w.of_a_session_before(&of_before("Stop")));
    });

    // A's turn over, out of sight: its agent is stopped, its tab says so,
    // and coming into view it resumes the same session.
    let view_a = workspace.update(cx, |w, _| w.projects[0].work()[0].live.view.clone().unwrap());
    let hear = |cx: &mut gpui_kit::TestAppContext, event: &str, call: Option<&str>| {
        let event = HookEvent { task: a.clone(), agent: None, event: event.into(), message: None, kind: None, file: None, said: None, replayed: None, session: None, guessed: false, sub: Default::default(), worktree: None, call: call.map(str::to_string), plan: None };
        step(cx, &mut |w, window, cx| w.on_hook(event.clone(), window, cx));
    };
    let asleep = |cx: &mut gpui_kit::TestAppContext, view: &gpui_kit::Entity<crate::task::TaskView>| view.read_with(cx, |t, _| t.agent_slept() && t.agent_tabs().contains(&(crate::task::Who::Main, true)));
    let started_again = std::fs::metadata(a.join(".claude-args")).unwrap().modified().unwrap();
    hear(cx, "UserPromptSubmit", None);
    wait(cx, "A's agent in the foreground", &mut |cx| {
        // After the variant's prompt is typed in, as the agent would say.
        hear(cx, "Stop", None);
        cx.update_window(handle.into(), |_, window, cx| view_a.update(cx, |t, cx| {
            t.set_visible(false, window, cx);
            t.put_agent_to_sleep(cx);
        }))
        .unwrap();
        asleep(cx, &view_a)
    });
    // As after a restart: its view gone, what was saved of it left; shown, it wakes by itself.
    let saved = workspace.update(cx, |w, cx| w.snapshot(cx).projects[0].tasks.iter().find(|t| t.path == a).unwrap().session.clone());
    assert!(saved.tabs.iter().any(|tab| tab.kind == "slept-agent"), "saved as asleep, not paused");
    // Left on a file: shown on it, it sleeps on; its tab brought to the front, it wakes.
    std::fs::write(a.join("notes.txt"), "notes\n").unwrap();
    let mut saved = saved.clone();
    saved.tabs.push(crate::state::TabSession { kind: "file".into(), path: Some("notes.txt".into()), ..Default::default() });
    saved.left_active = Some(saved.tabs.len() - 1);
    step(cx, &mut |w, _, cx| {
        let entry = w.entry_mut(&a).unwrap();
        if let Some(view) = entry.live.view.take() {
            view.update(cx, |t, cx| t.shut_down_at_quit(cx));
        }
        entry.session = saved.clone();
    });
    step(cx, &mut |w, window, cx| w.switch(&a, window, cx));
    let view_a = workspace.update(cx, |w, _| w.projects[0].work()[0].live.view.clone().unwrap());
    cx.run_until_parked();
    assert!(asleep(cx, &view_a), "shown on a file, its agent sleeps on");
    step(cx, &mut |w, window, cx| {
        let view = w.active_view().unwrap();
        view.update(cx, |t, cx| t.bring_main_tab(window, cx));
    });
    wait(cx, "A's agent resumed", &mut |_| {
        std::fs::metadata(a.join(".claude-args")).and_then(|m| m.modified()).is_ok_and(|at| at > started_again)
            && std::fs::read_to_string(a.join(".claude-args")).is_ok_and(|args| args.contains("--resume after-clear"))
    });
    assert!(!asleep(cx, &view_a), "awake again");
    // A timer it set would not go off: it is left running.
    hear(cx, "UserPromptSubmit", None);
    hear(cx, "PreToolUse", Some("CronCreate:0"));
    hear(cx, "Stop", None);
    for _ in 0..50 {
        cx.update_window(handle.into(), |_, window, cx| view_a.update(cx, |t, cx| {
            t.set_visible(false, window, cx);
            t.put_agent_to_sleep(cx);
        }))
        .unwrap();
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!asleep(cx, &view_a), "a timer keeps it running");

    // B tells nothing: it is seen to work while it writes, and to be done at the bell.
    wait(cx, "B guessed at work", &mut |cx| workspace.update(cx, |w, cx| w.projects[0].work()[1].live.view.as_ref().unwrap().read(cx).agent.status == AgentStatus::Working));
    std::fs::write(&finish, "").unwrap();
    wait(cx, "B guessed done", &mut |cx| {
        workspace.update(cx, |w, cx| {
            let v = w.projects[0].work()[1].live.view.as_ref().unwrap().read(cx);
            v.agent.status == AgentStatus::Done && v.agent.guessed
        })
    });

    // The marks: variants on different agents each have their letter, the project's usual one too; as Settings says else.
    let marked = |cx: &mut gpui_kit::TestAppContext, marks: &str| {
        let mut settings = crate::state::settings();
        settings.agent_marks = marks.into();
        crate::state::set_settings(settings);
        workspace.update(cx, |w, cx| [&a, &b].map(|path| {
            let (pi, ti) = w.find(path).unwrap();
            let id = w.task_profile_at(pi, ti, cx).unwrap().id;
            w.marks_agent(pi, ti, &id, cx)
        }))
    };
    assert_eq!((marked(cx, "never"), marked(cx, "always"), marked(cx, "other")), ([false; 2], [true; 2], [true; 2]));
    // A window with an agent of its own (`--agent`, `--no-agent`): none, a task not opened yet neither.
    for own in [Some("sh".to_string()), None] {
        workspace.update(cx, |w, _| w.agent_override = Some(own));
        assert_eq!(marked(cx, "other"), [false; 2]);
    }
    workspace.update(cx, |w, _| w.agent_override = None);
    // Apart, only the one on another agent than the project's.
    let groups = workspace.update(cx, |w, _| [&a, &b].map(|path| std::mem::take(&mut w.entry_mut(path).unwrap().group)));
    assert_eq!(marked(cx, "other"), [false, true]);
    let named = |cx: &mut gpui_kit::TestAppContext| {
        use gpui_kit::test::TestWindowExt as _;
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            (window.try_find(gpui_kit::SharedString::from(format!("agent-mark-{}", a.display()))).is_some(), window.try_find("agent-head-name").is_some())
        })
        .unwrap()
    };
    step(cx, &mut |w, window, cx| w.switch(&a, window, cx));
    assert_eq!(named(cx), (false, false), "on the project's agent nothing is said");
    step(cx, &mut |w, _, cx| w.set_project_agent(0, Some("other".into()), cx));
    assert_eq!((marked(cx, "other"), named(cx)), ([true, false], (true, true)), "the project's agent another: its letter on the row, its name in the head");
    step(cx, &mut |w, _, cx| w.set_project_agent(0, None, cx));
    workspace.update(cx, |w, _| [&a, &b].into_iter().zip(groups).for_each(|(path, group)| w.entry_mut(path).unwrap().group = group));

    // A's profile marked otherwise while it runs: its row has the new mark at once, it runs as it was started.
    let started = workspace.update(cx, |w, cx| w.task_profile(&a, cx).unwrap());
    crate::state::update_profile("claude", |p| {
        (p.color, p.mark) = (3, "W".into());
        p.command = "another".into();
        true
    });
    workspace.update(cx, |w, cx| {
        let now = w.task_profile(&a, cx).unwrap();
        assert_eq!((now.color, now.letter().as_str(), now.command.as_str()), (3, "W", started.command.as_str()));
    });

    // A carried on by the other agent: told the task and where to look.
    step(cx, &mut |w, window, cx| w.continue_with(&a, crate::task::Who::Main, "other", window, cx));
    workspace.update(cx, |w, _| {
        let t = &w.projects[0].work()[0];
        assert_eq!(t.sessions.iter().map(|s| s.profile.as_str()).collect::<Vec<_>>(), ["claude", "claude", "other"], "the earlier sessions stay recorded");
    });
    wait(cx, "the handoff to reach the new agent", &mut |_| std::fs::read_to_string(a.join(".other-told")).is_ok_and(|told| told.contains("Make the file.") && told.contains("git log")));
    assert_eq!(std::fs::read_to_string(a.join(".other-env")).unwrap().trim(), "second", "the new agent in its own environment");

    // What the tasks started ends with them.
    step(cx, &mut |w, _, cx| {
        for view in w.views() {
            view.update(cx, |t, cx| t.shut_down_at_quit(cx));
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A task whose agent is OpenCode 2.x, as far as the app goes: a stand-in
/// says it is one and loads the plugin it is given, by its config. Its
/// session is resumed on a server of its own, its model in the config;
/// what it tells is the task's: a turn that failed waits for the user,
/// one that ended is done, with what it said and used.
///
/// `cargo build && cargo test -- --ignored an_opencode_2_task` after changing OpenCode's launcher, plugin or adapter.
#[cfg(unix)]
#[gpui_kit::test]
#[ignore]
fn an_opencode_2_task(cx: &mut gpui_kit::TestAppContext) {
    use crate::agent::AgentStatus;
    use crate::agents::{Kind, Profile};
    use crate::state::{self, ProjectState, State, TaskState};
    use crate::task::Who;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    if std::process::Command::new("node").arg("--version").output().is_err() {
        eprintln!("no node here: OpenCode's plugin is not tried");
        return;
    }
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("opencode-task");
    assert!(std::process::Command::new("sh").arg("-ec").arg("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base").current_dir(&dir).status().unwrap().success());
    let repo = dir.join("repo").canonicalize().unwrap();
    let opencode = dir.join("opencode");
    crate::testing::script(
        &opencode,
        &r#"#!/usr/bin/env node
const args = process.argv.slice(2);
if (args[0] === "--version") { console.log("opencode v2.99.0"); process.exit(); }
const fs = require("node:fs");
const config = JSON.parse(process.env.OPENCODE_CONFIG_CONTENT);
fs.writeFileSync("STARTED", JSON.stringify({ args, config, flags: process.env.OPENCODE_FLAGS }));
const folder = new URL(config.plugin[0]).pathname;
fs.copyFileSync(folder + "/index.js", "PLUGIN.mjs");
const queue = []; let wake = () => {}, n = 0;
const e = (type, data) => { queue.push({ id: "evt_" + ++n, type, data: { sessionID: "ses_1", ...data } }); wake(); };
import("PLUGIN.mjs").then(async ({ default: plugin }) => {
  await plugin.setup({
    location: { directory: process.cwd() },
    model: { list: async () => ({ data: [{ id: "m", providerID: "p", limit: { context: 1000 } }] }) },
    session: { get: async () => ({ id: "ses_1", title: "One", cost: 0.25, tokens: { input: 90, output: 10, reasoning: 0, cache: { read: 0, write: 0 } } }) },
    event: { subscribe: async function* () { for (;;) { if (queue.length) yield queue.shift(); else await new Promise((r) => (wake = r)); } } },
  });
  e("session.execution.started", {});
  e("session.execution.failed", { error: { type: "x", message: "No credit left" } });
});
// Then its subagent asks, its own turn over, and is answered by the user.
const asks = () => {
  const child = { sessionID: "ses_2" };
  e("session.execution.started", {});
  e("session.created", { ...child, parentID: "ses_1", title: "Build it", agent: "general" });
  e("session.execution.started", child);
  e("session.execution.succeeded", {});
  e("permission.asked", { ...child, id: "per_1", action: "shell", resources: ["cargo build"] });
  setTimeout(() => e("permission.replied", { ...child, requestID: "per_1" }), 1200);
};
let turns = 0;
process.stdin.on("data", () => {
  if (++turns === 2) asks();
  if (turns > 1) return;
  e("session.execution.started", {});
  e("session.step.started", { assistantMessageID: "m1", model: { id: "m", providerID: "p" } });
  e("session.text.ended", { assistantMessageID: "m1", ordinal: 0, text: "All done here" });
  e("session.step.ended", { assistantMessageID: "m1", cost: 0.25, tokens: { input: 90, output: 10, reasoning: 0, cache: { read: 0, write: 0 } } });
  e("session.execution.succeeded", {});
});
"#
        .replace("STARTED", &dir.join("started").display().to_string())
        .replace("PLUGIN.mjs", &dir.join("plugin.mjs").display().to_string()),
    );
    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let main = TaskState { record: state::TaskRecord { path: repo.clone(), main: true, sessions: vec![state::AgentSession { profile: "oc".into(), id: Some("ses_1".into()), started: 1 }], ..Default::default() }, ..Default::default() };
    let saved = State { projects: vec![ProjectState { path: repo.clone(), tasks: vec![main], ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let profile = Profile { id: "oc".into(), name: "OpenCode".into(), kind: Kind::OpenCode, command: format!("{} -m p/m", opencode.display()), ..Profile::default() };
    state::set_settings(state::Settings { notifications: false, pr_status: false, agents: vec![profile.clone()], default_agent: "oc".into(), ..Default::default() });
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), None, None, window, cx)))
    });
    // The app itself is what the agent starts through and reports by, not this test.
    let (app, folder) = (crate::testing::app_binary(), dir.join("hooks.opencode"));
    crate::agents::opencode::write_plugin(&app, &folder).unwrap();
    crate::agents::set_hooks(crate::agents::Hooks { exe: Some(app), opencode_plugin: Some(folder), claude_mcp: Some(dir.join("mcp.json")), ..Default::default() });
    let status = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, cx| w.projects[0].tasks[0].live.view.as_ref().map(|v| v.read(cx).agent.status.clone()));
    let wait = |cx: &mut gpui_kit::TestAppContext, what: &str, done: &mut dyn FnMut(&mut gpui_kit::TestAppContext) -> bool| {
        for _ in 0..1500 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
        }
        panic!("waited in vain for {what}: {:?}", status(cx));
    };
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.switch(&repo, window, cx))).unwrap();
    wait(cx, "the failed turn", &mut |cx| status(cx) == Some(AgentStatus::NeedsInput("Stopped by an error: No credit left".into())));
    let started: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("started")).unwrap()).unwrap();
    assert_eq!(started["args"], serde_json::json!(["--standalone", "--session", "ses_1"]));
    assert_eq!((started["config"]["model"].as_str(), started["config"]["mcp"]["ideae"]["type"].as_str(), started["flags"].as_str()), (Some("p/m"), Some("local"), Some("todo")));

    let view = workspace.update(cx, |w, _| w.projects[0].tasks[0].live.view.clone().unwrap());
    cx.update_window(handle.into(), |_, window, cx| view.update(cx, |t, cx| t.submit_to(Who::Main, "go on".into(), window, cx))).unwrap();
    wait(cx, "the turn's end", &mut |cx| status(cx) == Some(AgentStatus::Done));
    let who = crate::agents::SessionRef { profile, id: Some("ses_1".into()) };
    assert_eq!(who.last_answer(&repo).as_deref(), Some("All done here"));
    let (_, used) = who.usage(&repo).unwrap();
    assert_eq!((used.context, used.window(), used.cost), (100, 1000, Some(0.25)));

    // Its subagent's question, answered: nothing waits for the user, the subagent is at work.
    cx.update_window(handle.into(), |_, window, cx| view.update(cx, |t, cx| t.submit_to(Who::Main, "build".into(), window, cx))).unwrap();
    wait(cx, "the subagent's question", &mut |cx| status(cx) == Some(AgentStatus::NeedsInput("OpenCode needs your permission: shell cargo build".into())));
    wait(cx, "it answered", &mut |cx| status(cx) == Some(AgentStatus::Working));
    wait(cx, "the subagent waited for", &mut |cx| workspace.update(cx, |w, _| !w.projects[0].tasks[0].live.waiting.is_empty()));
    assert_eq!(status(cx), Some(AgentStatus::Working));
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.stop(&repo, window, cx))).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
