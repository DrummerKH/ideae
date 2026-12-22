use super::super::Workspace;
use crate::state::{self, ProjectState, State, TaskState};
use gpui_kit::SharedString;

/// A question asked of a project whose main thread has a session of
/// before, its id never told: that one is found and kept, the question's
/// agent starts alone, reports as its own, hides, closes and comes back;
/// the main thread's agent, started later, resumes its own session.
///
/// `cargo test -- --ignored a_question_beside` after changing questions
/// or how a task's agents are told apart.
#[gpui_kit::test]
#[ignore]
fn a_question_beside_the_main_thread(cx: &mut gpui_kit::TestAppContext) {
    use crate::agent::{AgentStatus, HookEvent};
    use crate::agents::Profile;
    use crate::task::Who;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-questions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    assert!(std::process::Command::new("sh").arg("-ec").arg("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base").current_dir(&dir).status().unwrap().success());
    let repo = dir.join("repo").canonicalize().unwrap();
    // Claude Code's stand-in: how it was started, by which agent, then it waits.
    // Asked once (`-p`, a question's title), it says nothing: it runs where
    // the tests do, in the app's own checkout.
    let claude = dir.join("bin").join("claude");
    crate::testing::script(&claude, "#!/bin/sh\n[ \"$1\" = -p ] && exit 0\necho \"$@\" > \"$PWD/.args-$IDEAE_AGENT\"\nexec sleep 60\n");
    // The main thread's session of before, in Claude Code's folder for the repository.
    let config = dir.join("claude-config");
    let transcripts = config.join("projects").join(crate::agents::claude::project_dir(&repo));
    std::fs::create_dir_all(&transcripts).unwrap();
    std::fs::write(transcripts.join("main-before.jsonl"), "{}\n").unwrap();

    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let main = TaskState { record: crate::state::TaskRecord { path: repo.clone(), main: true, sessions: vec![state::AgentSession { profile: "claude".into(), id: None, started: 1 }], ..Default::default() }, ..Default::default() };
    let saved = State { projects: vec![ProjectState { path: repo.clone(), tasks: vec![main], ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let mut settings = state::Settings { notifications: false, pr_status: false, ..Default::default() };
    let mut profile = Profile { command: claude.display().to_string(), ..Profile::claude_code() };
    profile.env.insert("CLAUDE_CONFIG_DIR".into(), config.display().to_string());
    // Another agent, to carry a question on: what it is told.
    let other = dir.join("bin").join("other");
    crate::testing::script(&other, "#!/bin/sh\nfor i in 1 2 3 4 5; do echo working; sleep 0.2; done\nexec cat > \"$PWD/.told-$IDEAE_AGENT\"\n");
    let other = Profile { id: "other".into(), name: "Other".into(), kind: crate::agents::Kind::Generic, command: other.display().to_string(), ..Default::default() };
    settings.agents = vec![profile, other];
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
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
        }
        panic!("waited in vain for {what}");
    };
    fn main_entry(w: &Workspace) -> &crate::workspace::TaskEntry {
        w.projects[0].tasks.iter().find(|t| t.main).unwrap()
    }
    let args = |who: &str| std::fs::read_to_string(repo.join(format!(".args-{who}"))).unwrap_or_default();

    // As it is asked: typed into its dialog and sent from the keyboard.
    step(cx, &mut |w, window, cx| w.ask_question_dialog(0, window, cx));
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.simulate_input(handle.into(), "Why does f.txt say one?");
    cx.simulate_keystrokes(handle.into(), "enter");
    cx.simulate_input(handle.into(), "And where is it read?");
    cx.simulate_keystrokes(handle.into(), "secondary-enter");
    wait(cx, "the question's agent to start", &mut |_| !args("q-1").is_empty());
    let asked = args("q-1");
    let id = workspace.update(cx, |w, _| {
        let t = main_entry(w);
        assert_eq!(t.asked, 1);
        assert_eq!(t.sessions[0].id.as_deref(), Some("main-before"), "the main thread's session found while it was the latest");
        assert_eq!(t.questions[0].title, "Why does f.txt say one?");
        t.questions[0].session.clone().expect("an id chosen")
    });
    assert!(asked.contains(&format!("--session-id {id}")) && asked.contains("--append-system-prompt"), "{asked}");
    assert!(args("").is_empty(), "the main thread's own agent not started for a question");

    // Its reports are its own: the main thread's agent is not touched.
    let path = repo.clone();
    let hook = |event: &str, agent: Option<&str>| HookEvent { task: path.clone(), agent: agent.map(str::to_string), event: event.into(), message: None, kind: None, file: None, said: None, replayed: None, session: None, guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
    step(cx, &mut |w, window, cx| w.on_hook(hook("UserPromptSubmit", Some("q-1")), window, cx));
    workspace.update(cx, |w, cx| {
        let v = main_entry(w).live.view.as_ref().unwrap().read(cx);
        assert_eq!(v.agent_of(Who::Question(1)).unwrap().status, AgentStatus::Working);
        assert_eq!(v.agent.status, AgentStatus::Unknown);
    });
    // It asks something: the task waits for you, for it.
    step(cx, &mut |w, window, cx| {
        let asks = HookEvent { kind: Some("permission_prompt".into()), message: Some("Allow: cat f.txt?".into()), ..hook("Notification", Some("q-1")) };
        w.on_hook(asks, window, cx);
    });
    workspace.update(cx, |w, cx| assert_eq!(main_entry(w).live.view.as_ref().unwrap().read(cx).question_asks(), Some(1)));
    // Its row under the main thread.
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        assert!(window.try_find(SharedString::from(format!("question-{}-1", repo.display()))).is_some(), "the question's row");
    })
    .unwrap();

    // × hides its tab, its agent going on; its row brings it back.
    step(cx, &mut |w, window, cx| {
        let view = main_entry(w).live.view.clone().unwrap();
        view.update(cx, |t, cx| t.hide_question(1, window, cx));
        assert!(view.read(cx).agent_of(Who::Question(1)).is_some(), "still open");
        w.show_question(&repo, 1, window, cx);
    });

    // The main thread's own agent, opened: its session of before.
    step(cx, &mut |w, window, cx| {
        let view = main_entry(w).live.view.clone().unwrap();
        view.update(cx, |t, cx| t.show_view(0, window, cx));
    });
    wait(cx, "the main thread's agent", &mut |_| !args("").is_empty());
    assert!(args("").contains("--resume main-before"), "{}", args(""));

    // Closed: its agent ends, it is kept as closed; asked again, it goes on.
    step(cx, &mut |w, window, cx| w.close_question(&repo, 1, window, cx));
    workspace.update(cx, |w, cx| {
        let t = main_entry(w);
        assert!(t.questions[0].closed > 0);
        assert!(t.live.view.as_ref().unwrap().read(cx).agent_of(Who::Question(1)).is_none());
    });
    let _ = std::fs::remove_file(repo.join(".args-q-1"));
    step(cx, &mut |w, window, cx| w.reopen_question(&repo, 1, window, cx));
    wait(cx, "the question asked again", &mut |_| !args("q-1").is_empty());
    assert!(args("q-1").contains(&format!("--resume {id}")), "{}", args("q-1"));

    step(cx, &mut |w, _, cx| {
        let snapshot = w.snapshot(cx);
        let main = snapshot.projects[0].tasks.iter().find(|t| t.main).unwrap();
        assert_eq!((main.asked, main.questions.len()), (1, 1), "kept in the state");
    });

    // Done and out of sight, it sleeps: its agent ends, the question stays; shown, it resumes.
    step(cx, &mut |w, window, cx| {
        w.on_hook(hook("Stop", Some("q-1")), window, cx);
        let view = main_entry(w).live.view.clone().unwrap();
        view.update(cx, |t, cx| {
            t.hide_question(1, window, cx);
            t.sleep_idle_questions(std::time::Duration::ZERO, cx);
            assert!(t.question_asleep(1) && t.agent_of(Who::Question(1)).is_some(), "asleep, still open");
        });
    });
    let _ = std::fs::remove_file(repo.join(".args-q-1"));
    step(cx, &mut |w, window, cx| w.show_question(&repo, 1, window, cx));
    wait(cx, "the question woken", &mut |_| !args("q-1").is_empty());
    assert!(args("q-1").contains(&format!("--resume {id}")), "{}", args("q-1"));
    // The main thread paused: a question at work is told of, and stays
    // listed; opened, it goes on and the main thread's agent stays stopped.
    step(cx, &mut |w, window, cx| {
        w.on_hook(hook("UserPromptSubmit", Some("q-1")), window, cx);
        w.close_task(&repo, window, cx);
        assert!(main_entry(w).live.view.is_some(), "asked first");
        {
            use gpui_kit::component::WindowExt as _;
            window.close_dialog(cx);
        }
        w.stop(&repo, window, cx);
        let t = main_entry(w);
        assert!(t.live.view.is_none() && t.questions[0].asleep);
    });
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        assert!(window.try_find(SharedString::from(format!("question-{}-1", repo.display()))).is_some(), "its row, the task paused");
    })
    .unwrap();
    let _ = std::fs::remove_file(repo.join(".args-q-1"));
    let _ = std::fs::remove_file(repo.join(".args-"));
    step(cx, &mut |w, window, cx| w.show_question(&repo, 1, window, cx));
    wait(cx, "the question to go on", &mut |_| !args("q-1").is_empty());
    assert!(args("q-1").contains(&format!("--resume {id}")), "{}", args("q-1"));
    assert!(args("").is_empty(), "the main thread's agent still paused");
    workspace.update(cx, |w, _| assert!(!main_entry(w).questions[0].asleep));
    let tabs = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, cx| main_entry(w).live.view.as_ref().unwrap().read(cx).agent_tabs());
    assert_eq!(tabs(cx), [(Who::Main, true), (Who::Question(1), false)], "the task's agent keeps the first place, not started");
    workspace.update(cx, |w, cx| assert!(!main_entry(w).live.view.as_ref().unwrap().read(cx).runs_own_agent(), "a question opened does not make it run"));

    // Its answer, with another tab in front, waits to be read: in Needs
    // you and under the project folded, and read when its tab is opened.
    step(cx, &mut |w, window, cx| {
        let view = main_entry(w).live.view.clone().unwrap();
        view.update(cx, |t, cx| t.show_view(1, window, cx));
        w.on_hook(hook("UserPromptSubmit", Some("q-1")), window, cx);
        w.on_hook(hook("Stop", Some("q-1")), window, cx);
        assert!(main_entry(w).questions[0].unread, "not in front");
        w.projects[0].collapsed = true;
        cx.notify();
    });
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        assert!(window.try_find(SharedString::from(format!("waiting-question-{}-1", repo.display()))).is_some(), "in Needs you");
        assert!(window.try_find(SharedString::from(format!("folded-question-{}-1", repo.display()))).is_some(), "under the folded project");
    })
    .unwrap();
    // The sidebar narrowed to its rail lists them too: in its Needs you, and under the project once
    // unfolded (folded, the rail has the project's name alone, as the list has).
    step(cx, &mut |w, _, cx| {
        w.sidebar.sidebar_rail = true;
        w.projects[0].collapsed = false;
        cx.notify();
    });
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        assert!(window.try_find(SharedString::from(format!("rail-question-project-{}-1", repo.display()))).is_some(), "in the rail");
        assert!(window.try_find(SharedString::from(format!("rail-question-waiting-{}-1", repo.display()))).is_some(), "in the rail's Needs you");
    })
    .unwrap();
    step(cx, &mut |w, _, cx| {
        w.sidebar.sidebar_rail = false;
        cx.notify();
    });
    step(cx, &mut |w, window, cx| {
        w.projects[0].collapsed = false;
        w.show_question(&repo, 1, window, cx);
    });
    workspace.update(cx, |w, _| assert!(!main_entry(w).questions[0].unread, "read"));

    // What it wrote is told as its own, until its next prompt.
    step(cx, &mut |w, window, cx| {
        let wrote = HookEvent { file: Some(repo.join("note.md").display().to_string()), message: Some("Writing".into()), ..hook("PreToolUse", Some("q-1")) };
        w.on_hook(wrote, window, cx);
        assert!(main_entry(w).live.view.as_ref().unwrap().read(cx).question_wrote("note.md"));
        w.on_hook(hook("UserPromptSubmit", Some("q-1")), window, cx);
        assert!(!main_entry(w).live.view.as_ref().unwrap().read(cx).question_wrote("note.md"));
        w.on_hook(hook("Stop", Some("q-1")), window, cx);
    });

    // Asleep, it keeps its place among the tabs, and goes on in it.
    step(cx, &mut |w, window, cx| {
        let view = main_entry(w).live.view.clone().unwrap();
        view.update(cx, |t, cx| {
            t.show_view(1, window, cx);
            t.sleep_idle_questions(std::time::Duration::ZERO, cx);
        });
    });
    assert_eq!(tabs(cx)[1], (Who::Question(1), true));
    let _ = std::fs::remove_file(repo.join(".args-q-1"));
    step(cx, &mut |w, window, cx| w.show_question(&repo, 1, window, cx));
    wait(cx, "the question woken in its tab", &mut |_| !args("q-1").is_empty());
    assert_eq!(tabs(cx)[1], (Who::Question(1), false));

    // Started late, the task's agent takes the first tab; a tab dragged
    // goes where it is dropped, not before it.
    step(cx, &mut |w, window, cx| {
        let view = main_entry(w).live.view.clone().unwrap();
        view.update(cx, |t, cx| {
            t.show_view(0, window, cx);
            let (first, question) = (t.tab_id(0), t.tab_id(1));
            t.reorder_tab(question, first, window, cx);
        });
    });
    wait(cx, "the task's own agent", &mut |_| !args("").is_empty());
    assert_eq!(tabs(cx), [(Who::Main, false), (Who::Question(1), false)]);

    // A pause and back: the question's tab is where it was, its agent not started.
    step(cx, &mut |w, window, cx| {
        w.on_hook(hook("Stop", Some("q-1")), window, cx);
        w.stop(&repo, window, cx);
        w.switch(&repo, window, cx);
    });
    assert_eq!(tabs(cx), [(Who::Main, false), (Who::Question(1), true)]);

    // Paused, opened from a file kept in the sidebar: the file in front,
    // the agent still paused; from its row, as it was left: the file.
    let kept = crate::state::Kept { path: Some("f.txt".into()), ..Default::default() };
    step(cx, &mut |w, window, cx| {
        w.stop(&repo, window, cx);
        w.entry_mut(&repo).unwrap().session.kept = vec![kept.clone()];
        w.show_kept(&repo, &kept, window, cx);
    });
    wait(cx, "the kept file in front", &mut |cx| {
        workspace.update(cx, |w, cx| main_entry(w).live.view.as_ref().unwrap().read(cx).front_row(cx) == crate::task::FrontRow::Kept(0))
    });
    assert_eq!(tabs(cx)[0], (Who::Main, true), "the task's agent not started");
    step(cx, &mut |w, window, cx| {
        w.stop(&repo, window, cx);
        w.show_task(&repo, window, cx);
    });
    assert_eq!(tabs(cx)[0], (Who::Main, true), "shown on the file, its agent paused");
    // Its tab chosen, it goes on; paused there, its row brings it back running.
    step(cx, &mut |w, window, cx| {
        let view = main_entry(w).live.view.clone().unwrap();
        view.update(cx, |t, cx| t.show_view(0, window, cx));
    });
    assert_eq!(tabs(cx)[0], (Who::Main, false));
    step(cx, &mut |w, window, cx| {
        w.stop(&repo, window, cx);
        w.show_task(&repo, window, cx);
    });
    assert_eq!(tabs(cx)[0], (Who::Main, false), "paused on its agent, opened running");

    // Left for days, it is closed by itself.
    step(cx, &mut |w, window, cx| {
        let entry = w.entry_mut(&repo).unwrap();
        let q = entry.questions.iter_mut().find(|q| q.id == 1).unwrap();
        (q.created, q.active) = (1, 1);
        w.tend_questions(window, cx);
        assert!(main_entry(w).questions.iter().find(|q| q.id == 1).unwrap().closed > 0);
    });

    // Another question writes a note, then goes on as a task of its own.
    step(cx, &mut |w, window, cx| w.ask(0, "Sketch a plan for reading f.txt".into(), String::new(), None, None, false, window, cx));
    wait(cx, "the second question's agent", &mut |_| !args("q-2").is_empty());
    let second = workspace.update(cx, |w, _| main_entry(w).questions.iter().find(|q| q.id == 2).and_then(|q| q.session.clone()).expect("its id"));
    std::fs::write(transcripts.join(format!("{second}.jsonl")), "{\"second\":1}\n").unwrap();
    step(cx, &mut |w, window, cx| {
        let wrote = HookEvent { file: Some(repo.join("plan.md").display().to_string()), message: Some("Writing plan.md".into()), ..hook("PreToolUse", Some("q-2")) };
        w.on_hook(wrote, window, cx);
    });
    workspace.update(cx, |w, _| assert_eq!(main_entry(w).questions.iter().find(|q| q.id == 2).unwrap().wrote, ["plan.md"]));
    // In view at once, the keyboard with it: what is typed meanwhile goes to its agent, not the main thread's.
    let mut typed_in_time = false;
    step(cx, &mut |w, window, cx| {
        w.question_to_task(&repo, 2, window, cx);
        let made = w.projects[0].tasks.iter().find(|t| !t.main).map(|t| t.path.clone()).expect("a task made of it");
        assert_eq!(w.active.as_deref(), Some(made.as_path()), "in view while it is made");
        typed_in_time = w.pending_has_keys(&made, window, cx);
        w.type_in_pending(&made, "And add tests.", false, window, cx);
    });
    assert!(typed_in_time, "the keyboard not left with the main thread");
    let task = workspace.update(cx, |w, _| {
        assert!(main_entry(w).questions.iter().all(|q| q.id != 2), "no longer a question of the main thread");
        w.projects[0].tasks.iter().find(|t| !t.main).map(|t| t.path.clone()).expect("a task made of it")
    });
    wait(cx, "the task in view", &mut |cx| workspace.update(cx, |w, _| w.entry(&task).is_some_and(|e| e.live.pending.is_none() && e.live.view.is_some())));
    let queued = workspace.update(cx, |w, cx| w.view_of(&task).and_then(|v| v.read(cx).queued_for_agent()));
    assert!(queued.as_ref().is_some_and(|(text, send)| *send && text.contains("plan.md") && text.ends_with("And add tests.")), "told where it is, and what was typed: {queued:?}");
    workspace.update(cx, |w, _| assert_eq!(w.active.as_deref(), Some(task.as_path())));
    wait(cx, "the task's agent", &mut |_| task.join(".args-").is_file());
    let resumed = std::fs::read_to_string(task.join(".args-")).unwrap();
    assert!(resumed.contains(&format!("--resume {second}")) && !resumed.contains("--append-system-prompt"), "its session, free to change files: {resumed}");
    let carried = config.join("projects").join(crate::agents::claude::project_dir(&task)).join(format!("{second}.jsonl"));
    assert!(carried.is_file(), "its conversation where Claude Code looks for the worktree");

    // A third, carried on by another agent: told what was asked, where the
    // conversation is and what was said last; the main thread left alone.
    step(cx, &mut |w, window, cx| w.ask(0, "Who reads f.txt?\nLook in every folder.".into(), "claude".into(), None, None, false, window, cx));
    wait(cx, "the third question's agent", &mut |_| !args("q-3").is_empty());
    let third = workspace.update(cx, |w, _| main_entry(w).questions.iter().find(|q| q.id == 3).and_then(|q| q.session.clone()).expect("its id"));
    std::fs::write(transcripts.join(format!("{third}.jsonl")), "{}\n").unwrap();
    step(cx, &mut |w, window, cx| {
        w.on_hook(hook("UserPromptSubmit", Some("q-3")), window, cx);
        w.on_hook(HookEvent { said: Some("Nobody so far.".into()), ..hook("Stop", Some("q-3")) }, window, cx);
    });
    let main_sessions = workspace.update(cx, |w, _| main_entry(w).sessions.clone());
    step(cx, &mut |w, window, cx| w.continue_with(&repo, Who::Question(3), "other", window, cx));
    wait(cx, "the handoff to reach the question's new agent", &mut |_| {
        std::fs::read_to_string(repo.join(".told-q-3")).is_ok_and(|told| told.contains("Look in every folder.") && told.contains(&format!("{third}.jsonl")) && told.contains("Nobody so far."))
    });
    step(cx, &mut |w, window, cx| {
        // The last word of the one before, come late: not the new one's.
        w.on_hook(HookEvent { session: Some(third.clone()), ..hook("SessionEnd", Some("q-3")) }, window, cx);
        let t = main_entry(w);
        let q = t.questions.iter().find(|q| q.id == 3).unwrap();
        assert_eq!((q.profile.as_str(), q.session.as_deref(), q.before.as_slice()), ("other", None, [third.clone()].as_slice()));
        assert_eq!(t.sessions, main_sessions);
        let view = t.live.view.as_ref().unwrap().read(cx);
        let agent = view.agent_of(Who::Question(3)).unwrap();
        assert!(agent.status != AgentStatus::Exited && agent.launch.as_ref().is_some_and(|l| l.aside && l.profile.id == "other"));
        assert_eq!(view.agent_tabs().iter().filter(|(who, _)| *who == Who::Question(3)).count(), 1, "in the tab it had");
    });
    // One whose agent's profile is gone has no place in the view: it gets one.
    step(cx, &mut |w, window, cx| {
        let lost = state::QuestionState { id: 9, title: "Lost".into(), profile: "removed".into(), created: 1, active: 1, ..Default::default() };
        w.entry_mut(&path).unwrap().questions.push(lost);
        w.continue_with(&path, Who::Question(9), "other", window, cx);
    });
    wait(cx, "the lost question's agent", &mut |cx| {
        workspace.update(cx, |w, cx| {
            let view = main_entry(w).live.view.as_ref().unwrap().read(cx);
            view.agent_tabs().iter().any(|(who, _)| *who == Who::Question(9)) && view.agent_of(Who::Question(9)).unwrap().launch.as_ref().is_some_and(|l| l.profile.id == "other")
        })
    });

    step(cx, &mut |w, _, cx| {
        for view in w.views() {
            view.update(cx, |t, cx| t.shut_down_at_quit(cx));
        }
    });
    let _ = std::process::Command::new("git").args(["worktree", "remove", "--force"]).arg(&task).current_dir(&repo).status();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Closed questions stay as long as archived tasks, the latest of them at
/// most; open ones whatever their age.
#[test]
fn closed_questions_are_kept_as_long_as_archived_tasks() {
    let day = 86_400;
    let now = 1_000 * day;
    let q = |id: u32, closed: u64| state::QuestionState { id, closed, created: 1, ..Default::default() };
    let mut qs = vec![q(1, 0), q(2, now - 100 * day), q(3, now - 10 * day), q(4, now - day)];
    super::prune_closed(&mut qs, now, 90);
    assert_eq!(qs.iter().map(|q| q.id).collect::<Vec<_>>(), [1, 3, 4]);
    super::prune_closed(&mut qs, now, 0);
    assert_eq!(qs.len(), 3, "0: always");
    let mut many: Vec<_> = (1..=150).map(|id| q(id, now - u64::from(id))).chain([q(999, 0)]).collect();
    super::prune_closed(&mut many, now, 0);
    assert_eq!(many.len(), super::CLOSED_MOST + 1);
    assert!(many.iter().any(|q| q.id == 999) && many.iter().any(|q| q.id == 1) && !many.iter().any(|q| q.id == 150), "the latest closed kept, the open one too");
}
