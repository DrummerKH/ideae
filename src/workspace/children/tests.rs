use super::{ChildState, Workspace};
use crate::agent::{AgentStatus, HookEvent};
use crate::state::{self, ProjectState, State, TaskState};
use crate::task::Who;
use ideae_core::status::{Sub, Waiting};

/// A task's agent starts a subagent in the background and ends its
/// turn: it still works, for it; the subagent's row is under it, its
/// tool calls its own, its transcript in a tab. Its report taken up,
/// the turn is over; your next prompt puts its row away. One whose
/// report is never taken up ends the wait on its own.
///
/// `cargo test -- --ignored agents_start_subagents` after changing children.rs or the hooks of subagents.
#[gpui_kit::test]
#[ignore]
fn agents_start_subagents(cx: &mut gpui_kit::TestAppContext) {
    use crate::agents::Profile;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-subagents-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    assert!(std::process::Command::new("sh").arg("-ec").arg("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base").current_dir(&dir).status().unwrap().success());
    let repo = dir.join("repo").canonicalize().unwrap();
    let claude = dir.join("bin").join("claude");
    crate::testing::script(&claude, "#!/bin/sh\n[ \"$1\" = -p ] && exit 0\nexec cat > /dev/null\n");
    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    // Its subagent's files, where Claude Code keeps them for this profile.
    let config = dir.join("claude");
    let session = config.join("projects").join(crate::agents::claude::project_dir(&repo)).join("s-main");
    std::fs::create_dir_all(session.join("subagents")).unwrap();
    std::fs::write(session.join("subagents/agent-c1.meta.json"), r#"{"agentType":"Explore","description":"Find the login form","requestShape":"background","model":"claude-haiku-5-5"}"#).unwrap();
    let lines = [
        serde_json::json!({"type":"user","isSidechain":true,"agentId":"c1","timestamp":"2026-12-11T10:00:00Z","message":{"role":"user","content":"Find where the login form is"}}),
        serde_json::json!({"type":"assistant","isSidechain":true,"agentId":"c1","message":{"model":"claude-haiku-5-5","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":repo.join("f.txt")}}]}}),
    ];
    std::fs::write(session.join("subagents/agent-c1.jsonl"), lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    // One a skill started, long ended: its meta file never says so (Claude Code leaves `finished` out), its transcript does.
    std::fs::write(session.join("subagents/agent-c0.meta.json"), r#"{"agentType":"general-purpose","requestShape":"foreground"}"#).unwrap();
    let ended = [
        serde_json::json!({"type":"user","isSidechain":true,"agentId":"c0","timestamp":"2026-12-10T10:00:00Z","message":{"role":"user","content":"Review the range"}}),
        serde_json::json!({"type":"assistant","isSidechain":true,"agentId":"c0","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"No findings."}]}}),
    ];
    std::fs::write(session.join("subagents/agent-c0.jsonl"), ended.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();

    // A question of the task's whose agent is Codex: its subagents are found by their rollouts alone.
    let question = state::QuestionState { id: 4, title: "Why".into(), profile: "codex".into(), session: Some("t-q".into()), created: state::now(), ..Default::default() };
    let main = TaskState { record: crate::state::TaskRecord { path: repo.clone(), main: true, questions: vec![question], ..Default::default() }, ..Default::default() };
    let saved = State { projects: vec![ProjectState { path: repo.clone(), tasks: vec![main], ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let mut settings = state::Settings { notifications: false, pr_status: false, ..Default::default() };
    let mut profile = Profile { command: claude.display().to_string(), ..Profile::claude_code() };
    profile.env.insert("CLAUDE_CONFIG_DIR".into(), config.display().to_string());
    let codex_home = dir.join("codex");
    let mut codex = Profile { id: "codex".into(), name: "Codex".into(), kind: crate::agents::Kind::Codex, command: claude.display().to_string(), ..Profile::default() };
    codex.env.insert("CODEX_HOME".into(), codex_home.display().to_string());
    settings.agents = vec![profile, codex];
    state::set_settings(settings);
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
            cx.executor().advance_clock(std::time::Duration::from_millis(100));
        }
        panic!("waited in vain for {what}");
    };
    let hook = |event: &str| HookEvent { task: repo.clone(), event: event.into(), ..Default::default() };
    let of = |event: &str, child: &str| HookEvent { sub: Sub { child: Some(child.into()), kind: Some("Explore".into()), ..Default::default() }, ..hook(event) };
    let status = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, cx| w.projects[0].tasks[0].live.view.as_ref().map(|v| (v.read(cx).agent.status.clone(), v.read(cx).agent.doing.clone())));
    let rows = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, _| w.projects[0].tasks[0].live.children.iter().map(|r| (r.child.id.clone(), r.state, r.child.about.clone(), r.doing.clone())).collect::<Vec<_>>());

    step(cx, &mut |w, window, cx| w.switch(&repo, window, cx));
    wait(cx, "the task's view", &mut |cx| status(cx).is_some());
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { session: Some("s-main".into()), ..hook("SessionStart") }, window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Fix the login form".into()), ..hook("UserPromptSubmit") }, window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { message: Some("Delegating: Find the login form".into()), ..hook("PreToolUse") }, window, cx));
    // Started: its row, what it was asked read from its files.
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStart", "c1"), window, cx));
    wait(cx, "its files read", &mut |cx| rows(cx).first().is_some_and(|r| r.2.is_some()));
    // What it does, from its transcript till its hooks say; the one long ended is not at work.
    assert_eq!(rows(cx), [("c1".to_string(), ChildState::Running, Some("Find the login form".to_string()), Some("Reading f.txt".to_string()))]);
    assert!(workspace.update(cx, |w, _| w.projects[0].tasks[0].live.children_ended.contains("c0")), "not read again");
    assert!(workspace.update(cx, |w, _| w.polling.children_polling), "its files read again while it works");
    // Claude Code's own after a turn: of no kind, never started: no row. One known goes on without its kind.
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { sub: Sub { child: Some("a9f1".into()), ..Default::default() }, ..hook("SubagentStop") }, window, cx));
    assert_eq!(rows(cx).len(), 1, "not the harness's own");
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { sub: Sub { child: Some("c1".into()), ..Default::default() }, message: Some("Reading f.txt".into()), ..hook("PreToolUse") }, window, cx));
    assert_eq!(rows(cx)[0].1, ChildState::Running);
    // The agent's turn ends with it at work: not over.
    let stop = HookEvent { said: Some("Started it.".into()), sub: Sub { waiting: vec![Waiting { id: "c1".into(), kind: Some("Explore".into()), about: None }], ..Default::default() }, ..hook("Stop") };
    step(cx, &mut |w, window, cx| w.on_hook(stop.clone(), window, cx));
    assert_eq!(status(cx), Some((AgentStatus::Working, Some("Waiting for 1 agent".into()))));
    // Its tool calls are its own.
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { message: Some("Reading form.rs".into()), ..of("PreToolUse", "c1") }, window, cx));
    assert_eq!(rows(cx)[0].3.as_deref(), Some("Reading form.rs"));
    assert_eq!(status(cx), Some((AgentStatus::Working, Some("Waiting for 1 agent".into()))), "the agent's own doing untouched");
    // Even one is folded under a row of them all (as Settings has it at first); opened, its row; a click opens its transcript.
    let shown = |cx: &mut gpui_kit::TestAppContext, id: String| {
        cx.update_window(handle.into(), |_, window, cx| {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            window.try_find(gpui_kit::SharedString::from(id)).is_some()
        })
        .unwrap()
    };
    assert!(shown(cx, format!("children-{}-Main", repo.display())) && !shown(cx, format!("child-{}-c1", repo.display())), "one, folded");
    step(cx, &mut |w, _, cx| {
        w.sidebar.children_folds.insert((repo.clone(), Who::Main), true);
        cx.notify();
    });
    assert!(shown(cx, format!("child-{}-c1", repo.display())), "the subagent's row");
    step(cx, &mut |w, _, cx| {
        w.sidebar.children_folds.remove(&(repo.clone(), Who::Main));
        cx.notify();
    });
    step(cx, &mut |w, window, cx| w.open_child(&repo, "c1", window, cx));
    let entries = |cx: &mut gpui_kit::TestAppContext| {
        workspace.update(cx, |w, cx| {
            let view = w.projects[0].tasks[0].live.view.clone().unwrap();
            view.read(cx).child_entries(cx)
        })
    };
    wait(cx, "its transcript in its tab", &mut |cx| entries(cx) == Some(2));
    // Its keys (PgUp, PgDn, Home, End) scroll it: the keyboard is with it, not left with the task.
    let keys = cx.update_window(handle.into(), |_, window, cx| workspace.read(cx).projects[0].tasks[0].live.view.as_ref().unwrap().read(cx).child_has_keys(window, cx)).unwrap();
    assert!(keys, "the transcript has the keyboard");
    assert_eq!(workspace.update(cx, |w, cx| w.projects[0].tasks[0].live.view.as_ref().unwrap().read(cx).front_row(cx)), crate::task::FrontRow::Child(crate::task::child_key("c1")));
    // It grows: read on.
    let more = serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"one"}]}});
    let edit = serde_json::json!({"type":"assistant","message":{"id":"m2","model":"claude-haiku-5-5","usage":{"input_tokens":1500,"output_tokens":500},"content":[{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":repo.join("f.txt"),"old_string":"one","new_string":"two"}}]}});
    let edited = serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"e1","content":"ok"}]}});
    let report = serde_json::json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"SubagentHandback","input":{"message":"In f.txt."}}]}});
    let mut f = std::fs::OpenOptions::new().append(true).open(session.join("subagents/agent-c1.jsonl")).unwrap();
    std::io::Write::write_all(&mut f, format!("{more}\n{edit}\n{edited}\n{report}\n").as_bytes()).unwrap();
    wait(cx, "its report", &mut |cx| entries(cx) == Some(4));
    // What it changed and what it cost, as its transcript tells: in its tab.
    let shown = |cx: &mut gpui_kit::TestAppContext| {
        workspace.update(cx, |w, cx| {
            let view = w.projects[0].tasks[0].live.view.clone().unwrap();
            view.read(cx).child_rows(cx).into_iter().next().map(|r| (r.files.clone(), r.cost()))
        })
    };
    assert_eq!(shown(cx), Some((vec![repo.join("f.txt").display().to_string()], Some("2k tokens".to_string()))), "a subscription's: tokens, not money");
    // Kept for a restart: opened again as it was.
    let saved = workspace.update(cx, |w, cx| w.projects[0].tasks[0].live.view.as_ref().unwrap().read(cx).session(cx));
    let tab = saved.tabs.iter().find(|t| t.kind == "child").expect("its tab saved");
    assert_eq!(tab.child.as_ref().map(|c| c.id.as_str()), Some("c1"));
    step(cx, &mut |w, window, cx| {
        let view = w.projects[0].tasks[0].live.view.clone().unwrap();
        view.update(cx, |t, cx| {
            t.close_child_tabs(window, cx);
            assert_eq!(t.child_entries(cx), None);
            t.restore(&saved, window, cx);
        });
    });
    wait(cx, "its tab back", &mut |cx| entries(cx) == Some(4));
    // An answer of its that ends its turn (Claude Code may make it go on): one heard of is at work till its hooks
    // or its meta file say, and still waited for.
    let answer = serde_json::json!({"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Found it in f.txt"}]}});
    std::io::Write::write_all(&mut f, format!("{answer}\n").as_bytes()).unwrap();
    let ended = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, _| w.projects[0].tasks[0].live.child_readers.get("c1").is_some_and(|r| r.turn_ended));
    wait(cx, "its answer read", &mut |cx| ended(cx));
    assert_eq!(rows(cx)[0].1, ChildState::Running);
    assert_eq!(status(cx), Some((AgentStatus::Working, Some("Waiting for 1 agent".into()))));

    // It ends, its report taken up by a turn of the harness's: not yours, and then the turn is over.
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("In f.txt.".into()), ..of("SubagentStop", "c1") }, window, cx));
    assert_eq!(rows(cx)[0].1, ChildState::Done);
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { sub: Sub { automatic: true, ..Default::default() }, ..hook("UserPromptSubmit") }, window, cx));
    assert_eq!(rows(cx).len(), 1, "a turn of the harness's puts nothing away");
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("It is in f.txt.".into()), ..hook("Stop") }, window, cx));
    assert_eq!(status(cx).map(|s| s.0), Some(AgentStatus::Done));
    // Your next prompt: done ones go.
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Now fix it".into()), ..hook("UserPromptSubmit") }, window, cx));
    assert!(rows(cx).is_empty(), "{:?}", rows(cx));

    // Its tab with it: looked at, once it is left.
    let tabs = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, cx| w.projects[0].tasks[0].live.view.as_ref().unwrap().read(cx).child_rows(cx).len());
    assert_eq!(tabs(cx), 1, "not taken from under your eyes");
    step(cx, &mut |w, window, cx| w.projects[0].tasks[0].live.view.clone().unwrap().update(cx, |t, cx| t.show_view(0, window, cx)));
    assert_eq!(tabs(cx), 0, "left, it goes as its row did");

    // One whose report is never taken up: the wait ends on its own, with what the agent said.
    let stop2 = HookEvent { said: Some("Started the tests.".into()), sub: Sub { waiting: vec![Waiting { id: "c2".into(), kind: None, about: Some("Run the tests".into()) }], ..Default::default() }, ..hook("Stop") };
    step(cx, &mut |w, window, cx| w.on_hook(stop2.clone(), window, cx));
    assert_eq!(status(cx).map(|s| s.0), Some(AgentStatus::Working));
    assert_eq!(rows(cx)[0].2.as_deref(), Some("Run the tests"));
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStop", "c2"), window, cx));
    cx.executor().advance_clock(super::TAKEN_UP + std::time::Duration::from_secs(1));
    wait(cx, "the turn over", &mut |cx| status(cx).is_some_and(|s| s.0 == AgentStatus::Done));
    let said = workspace.update(cx, |w, cx| w.projects[0].tasks[0].live.view.as_ref().unwrap().read(cx).agent.said.as_ref().map(|s| s.whole.to_string()));
    assert_eq!(said.as_deref(), Some("Started the tests."));
    assert!(!workspace.update(cx, |w, _| w.polling.children_polling), "none at work: no polling, and the next one starts it again");
    // Its stop heard before the turn's end that still lists it (two processes): not at work again, and the turn over.
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Again".into()), ..hook("UserPromptSubmit") }, window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStart", "c41"), window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStop", "c41"), window, cx));
    let late = HookEvent { said: Some("Started c41.".into()), sub: Sub { waiting: vec![Waiting { id: "c41".into(), kind: None, about: None }], ..Default::default() }, ..hook("Stop") };
    step(cx, &mut |w, window, cx| w.on_hook(late.clone(), window, cx));
    assert!(rows(cx).iter().any(|r| r.0 == "c41" && r.1 == ChildState::Done), "{:?}", rows(cx));
    cx.executor().advance_clock(super::TAKEN_UP + std::time::Duration::from_secs(1));
    wait(cx, "that turn over", &mut |cx| status(cx).is_some_and(|s| s.0 == AgentStatus::Done));
    // Its report taken up with no prompt told: the agent's own calls end the wait, no end of the turn made up.
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Once more".into()), ..hook("UserPromptSubmit") }, window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStart", "c51"), window, cx));
    let waits = HookEvent { sub: Sub { waiting: vec![Waiting { id: "c51".into(), kind: None, about: None }], ..Default::default() }, ..hook("Stop") };
    step(cx, &mut |w, window, cx| w.on_hook(waits.clone(), window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStop", "c51"), window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { message: Some("Editing form.rs".into()), ..hook("PreToolUse") }, window, cx));
    cx.executor().advance_clock(super::TAKEN_UP + std::time::Duration::from_secs(1));
    step(cx, &mut |_, _, _| {});
    assert_eq!(status(cx).map(|s| s.0), Some(AgentStatus::Working), "at work on what it reported");
    // A subagent that waits for you: its agent does too, until it goes on.
    let asks = HookEvent { kind: Some("permission_prompt".into()), message: Some("Claude needs your permission to use Bash".into()), ..of("Notification", "c61") };
    assert!(asks.child_asks());
    step(cx, &mut |w, window, cx| w.on_hook(asks.clone(), window, cx));
    assert!(matches!(status(cx).map(|s| s.0), Some(AgentStatus::NeedsInput(_))), "{:?}", status(cx));
    step(cx, &mut |w, window, cx| w.on_hook(of("PostToolUse", "c61"), window, cx));
    assert_eq!(status(cx).map(|s| s.0), Some(AgentStatus::Working));
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStop", "c61"), window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Done.".into()), ..hook("Stop") }, window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Next".into()), ..hook("UserPromptSubmit") }, window, cx));
    assert!(rows(cx).is_empty(), "{:?}", rows(cx));
    // A question's subagents are under it, not the task's.
    let asked = HookEvent { agent: Some("q-3".into()), ..of("SubagentStart", "c3") };
    step(cx, &mut |w, window, cx| w.on_hook(asked.clone(), window, cx));
    workspace.update(cx, |w, _| {
        assert_eq!(w.children_of(0, 0, Who::Question(3)).len(), 1);
        assert!(w.children_of(0, 0, Who::Main).iter().all(|r| r.child.id != "c3"));
    });
    // Its question is not there (closed): the subagent is not at work any more.
    step(cx, &mut |w, _, cx| w.end_orphans(&repo, cx));
    workspace.update(cx, |w, _| assert_eq!(w.children_of(0, 0, Who::Question(3))[0].state, ChildState::Interrupted));
    // Several: one row for them all, folded; opened, each.
    step(cx, &mut |w, window, cx| {
        w.on_hook(of("SubagentStart", "c4"), window, cx);
        w.on_hook(of("SubagentStart", "c5"), window, cx);
    });
    let found = |cx: &mut gpui_kit::TestAppContext, id: String| {
        cx.update_window(handle.into(), |_, window, cx| {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            window.try_find(gpui_kit::SharedString::from(id)).is_some()
        })
        .unwrap()
    };
    let fold = format!("children-{}-Main", repo.display());
    assert!(found(cx, fold.clone()), "the row of them all");
    assert!(!found(cx, format!("child-{}-c4", repo.display())), "folded");
    step(cx, &mut |w, _, cx| {
        w.sidebar.children_folds.insert((repo.clone(), Who::Main), true);
        cx.notify();
    });
    assert!(found(cx, format!("child-{}-c4", repo.display())) && found(cx, format!("child-{}-c5", repo.display())), "opened");
    // The one long ended, resumed: its hooks bring it back.
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStart", "c0"), window, cx));
    assert!(rows(cx).iter().any(|r| r.0 == "c0" && r.1 == ChildState::Running), "{:?}", rows(cx));
    // One at work its hooks never told of (they came before ideae listened): found in its files, at work, then over
    // once its transcript's answer ends its turn.
    std::fs::write(session.join("subagents/agent-c7.meta.json"), r#"{"agentType":"general-purpose","requestShape":"foreground"}"#).unwrap();
    let call = serde_json::json!({"type":"assistant","message":{"stop_reason":"tool_use","content":[{"type":"tool_use","id":"b7","name":"Bash","input":{"command":"make"}}]}});
    std::fs::write(session.join("subagents/agent-c7.jsonl"), format!("{}\n{call}\n", serde_json::json!({"type":"user","message":{"content":"Build it"}}))).unwrap();
    let c7 = |cx: &mut gpui_kit::TestAppContext| rows(cx).into_iter().find(|r| r.0 == "c7").map(|r| r.1);
    wait(cx, "the one not heard of found", &mut |cx| c7(cx).is_some());
    assert_eq!(c7(cx), Some(ChildState::Running));
    let mut f = std::fs::OpenOptions::new().append(true).open(session.join("subagents/agent-c7.jsonl")).unwrap();
    std::io::Write::write_all(&mut f, format!("{}\n", serde_json::json!({"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Built."}]}})).as_bytes()).unwrap();
    wait(cx, "its turn over, as its transcript says", &mut |cx| c7(cx) == Some(ChildState::Done));
    // Its agent's turn ends and lists it: told of, at work after all, whatever its transcript's turn says.
    let lists = HookEvent { sub: Sub { waiting: vec![Waiting { id: "c7".into(), kind: None, about: None }], ..Default::default() }, ..hook("Stop") };
    step(cx, &mut |w, window, cx| w.on_hook(lists.clone(), window, cx));
    assert_eq!(c7(cx), Some(ChildState::Running));
    std::io::Write::write_all(&mut f, format!("{}\n", serde_json::json!({"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Built twice."}]}})).as_bytes()).unwrap();
    let read = |cx: &mut gpui_kit::TestAppContext| {
        let len = std::fs::metadata(session.join("subagents/agent-c7.jsonl")).unwrap().len();
        workspace.update(cx, |w, _| w.projects[0].tasks[0].live.child_readers.get("c7").is_some_and(|r| r.offset == len && r.turn_ended))
    };
    wait(cx, "its answer read again", &mut |cx| read(cx));
    assert_eq!(c7(cx), Some(ChildState::Running), "waited for till its hooks say");
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStop", "c7"), window, cx));
    assert_eq!(c7(cx), Some(ChildState::Done));
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { message: Some("Editing form.rs".into()), ..hook("PreToolUse") }, window, cx));

    // Codex tells nothing of its subagents till their turn ends: while its agent works, their rollouts are read.
    let now = state::now();
    let z = (now / 86_400) as i64 + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let day = codex_home.join(format!("sessions/{:04}/{m:02}/{d:02}", yoe + era * 400 + i64::from(m <= 2)));
    std::fs::create_dir_all(&day).unwrap();
    let rollout = day.join("rollout-2026-12-11T10-00-00-t-kid.jsonl");
    let line = |kind: &str, payload: serde_json::Value| format!("{}\n", serde_json::json!({ "timestamp": "2026-12-11T10:00:00Z", "type": kind, "payload": payload }));
    let source = serde_json::json!({ "subagent": { "thread_spawn": { "parent_thread_id": "t-q", "depth": 1, "agent_role": "explorer" } } });
    std::fs::write(&rollout, [line("session_meta", serde_json::json!({ "id": "t-kid", "source": source })), line("response_item", serde_json::json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "Read the docs" }] })), line("event_msg", serde_json::json!({ "type": "task_started" }))].concat()).unwrap();
    step(cx, &mut |w, window, cx| w.on_hook(HookEvent { agent: Some("q-4".into()), session: Some("t-q".into()), ..hook("UserPromptSubmit") }, window, cx));
    let kid = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, _| w.children_of(0, 0, Who::Question(4)).first().map(|r| (r.child.id.clone(), r.state, r.child.about.clone(), r.child.kind.clone())));
    wait(cx, "the Codex subagent found", &mut |cx| kid(cx).is_some());
    assert_eq!(kid(cx), Some(("t-kid".to_string(), ChildState::Running, Some("Read the docs".to_string()), Some("explorer".to_string()))));
    let mut f = std::fs::OpenOptions::new().append(true).open(&rollout).unwrap();
    std::io::Write::write_all(&mut f, line("event_msg", serde_json::json!({ "type": "task_complete", "last_agent_message": "Read." })).as_bytes()).unwrap();
    wait(cx, "its end read from its rollout", &mut |cx| kid(cx).is_some_and(|k| k.1 == ChildState::Done));

    // One given a worktree of its own: listed among the agents' worktrees under the task, as what it was
    // asked; opened, its transcript in front, no agent started.
    let own = repo.join(".claude/worktrees/agent-c6");
    std::fs::write(session.join("subagents/agent-c6.meta.json"), serde_json::json!({"agentType":"general-purpose","description":"Try the other parser","worktreePath":own,"finished":true}).to_string()).unwrap();
    std::fs::write(session.join("subagents/agent-c6.jsonl"), format!("{}\n", serde_json::json!({"type":"user","timestamp":"2026-12-11T10:00:00Z","message":{"content":"Try it"}}))).unwrap();
    assert!(std::process::Command::new("git").args(["worktree", "add", "-q", "-b", "agent-c6"]).arg(&own).current_dir(&repo).status().unwrap().success());
    step(cx, &mut |w, window, cx| w.sync_worktrees(window, cx));
    wait(cx, "its worktree under the task", &mut |cx| {
        workspace.update(cx, |w, _| w.projects[0].tasks.iter().any(|t| t.path == own && t.label() == "Try the other parser" && t.live.side.as_ref().is_some_and(|s| s.child.is_some())))
    });
    step(cx, &mut |w, window, cx| w.switch(&own, window, cx));
    let side_tab = |cx: &mut gpui_kit::TestAppContext| {
        workspace.update(cx, |w, cx| {
            let t = w.projects[0].tasks.iter().find(|t| t.path == own)?;
            let view = t.live.view.as_ref()?.read(cx);
            Some((view.child_entries(cx), view.front_row(cx), !t.sessions.is_empty()))
        })
    };
    wait(cx, "its transcript", &mut |cx| side_tab(cx).is_some_and(|s| s.0 == Some(1)));
    let (_, front, agent) = side_tab(cx).unwrap();
    assert_eq!(front, crate::task::FrontRow::Child(crate::task::child_key("c6")), "in front");
    assert!(!agent, "no agent of its own: a shell");

    // Paused, its agents end and their subagents with them: no rows, none found again.
    step(cx, &mut |w, window, cx| w.stop(&repo, window, cx));
    workspace.update(cx, |w, _| {
        let t = &w.projects[0].tasks[0];
        assert!(t.live.view.is_none() && t.live.children.is_empty(), "no subagents of a paused task");
        assert!(t.live.children_gone.contains("c4"));
    });
    // What its dying agent still tells of them: none back.
    step(cx, &mut |w, window, cx| w.on_hook(of("PreToolUse", "c4"), window, cx));
    step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStart", "c9"), window, cx));
    workspace.update(cx, |w, _| assert!(w.projects[0].tasks[0].live.children.is_empty() && w.projects[0].tasks[0].live.waiting.is_empty(), "none back, nothing waited for"));
    let _ = std::fs::remove_dir_all(&dir);
}
