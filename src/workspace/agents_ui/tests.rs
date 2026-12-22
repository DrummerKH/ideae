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

    // The marks: each task's agent, by its letter.
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        assert!(window.try_find(gpui_kit::SharedString::from(format!("agent-mark-{}", a.display()))).is_some() || window.try_find(gpui_kit::SharedString::from(format!("agent-mark-{}", b.display()))).is_some(), "an agent's letter on a row");
    })
    .unwrap();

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
