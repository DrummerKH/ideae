use super::{Answer, Request, Workspace};
use crate::agent::HookEvent;
use crate::state;
use std::path::Path;
use crate::state::{ProjectState, State, TaskState};

/// A task's agent asks another agent of its project and gets its answer;
/// proposes a task, which the user allows (made out of view, its agent
/// told) or declines; a question's agent proposes one under its task and
/// reaches only its own; a question or a task an agent started starts none.
///
/// `cargo test -- --ignored agents_start_agents` after changing crew.rs.
#[gpui_kit::test]
#[ignore]
fn agents_start_agents(cx: &mut gpui_kit::TestAppContext) {
    use crate::agents::Profile;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-crew-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    assert!(std::process::Command::new("sh").arg("-ec").arg("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base").current_dir(&dir).status().unwrap().success());
    let repo = dir.join("repo").canonicalize().unwrap();
    // Claude Code's stand-in: what it was told goes to a file, then it waits.
    let claude = dir.join("bin").join("claude");
    crate::testing::script(&claude, "#!/bin/sh\n[ \"$1\" = -p ] && exit 0\nexec cat > \"$PWD/.told-$IDEAE_AGENT\"\n");
    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let main = TaskState { record: crate::state::TaskRecord { path: repo.clone(), main: true, ..Default::default() }, ..Default::default() };
    let saved = State { projects: vec![ProjectState { path: repo.clone(), tasks: vec![main], ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let mut settings = state::Settings { notifications: false, pr_status: false, agents_start_agents: true, ..Default::default() };
    settings.agents = vec![Profile { command: claude.display().to_string(), ..Profile::claude_code() }];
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
    // A tool called as the MCP server would, its answer waited for.
    let call = |cx: &mut gpui_kit::TestAppContext, root: &Path, agent: Option<&str>, tool: &str, args: serde_json::Value| -> Answer {
        let (tx, rx) = async_channel::bounded(1);
        let request = Request { root: root.to_path_buf(), token: String::new(), tool: tool.into(), args, agent: agent.map(str::to_string) };
        step(cx, &mut |w, window, cx| w.on_mcp(request.clone(), tx.clone(), window, cx));
        let mut got = None;
        wait(cx, tool, &mut |_| {
            got = rx.try_recv().ok();
            got.is_some()
        });
        got.unwrap()
    };
    // What Claude Code says when it is up, which its prompt waits for.
    let up = |cx: &mut gpui_kit::TestAppContext, task: &Path, agent: Option<&str>| {
        let event = HookEvent { task: task.to_path_buf(), agent: agent.map(str::to_string), event: "SessionStart".into(), message: None, kind: None, file: None, said: None, replayed: None, session: None, guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
        step(cx, &mut |w, window, cx| w.on_hook(event.clone(), window, cx));
    };
    let id_in = |a: &Answer| a.text.split("id ").nth(1).and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse::<u64>().ok()).expect("an id");

    step(cx, &mut |w, window, cx| w.create_task(0, "Fix login".into(), String::new(), vec![String::new()], Vec::new(), window, cx));
    let mut parent = None;
    wait(cx, "the task", &mut |cx| {
        parent = workspace.update(cx, |w, _| w.projects[0].tasks.iter().find(|t| !t.main && t.live.busy.is_none() && t.live.view.is_some()).map(|t| t.path.clone()));
        parent.is_some()
    });
    let parent = parent.unwrap();

    // A question: started at once, out of view; its answer when its turn ends.
    let asked = call(cx, &parent, None, "ask_agent", serde_json::json!({ "question": "Where is the login form?" }));
    assert!(!asked.error, "{}", asked.text);
    let q = id_in(&asked);
    wait(cx, "the question's agent", &mut |_| parent.join(".told-q-1").exists());
    up(cx, &parent, Some("q-1"));
    wait(cx, "the question's agent told", &mut |_| std::fs::read_to_string(parent.join(".told-q-1")).is_ok_and(|t| t.contains("Where is the login form?")));
    assert_eq!(workspace.update(cx, |w, _| w.active.clone()), Some(parent.clone()), "what you look at stays");
    assert!(workspace.update(cx, |w, cx| w.view_of(&parent).unwrap().read(cx).questions_in_front().is_empty()), "its tab behind");
    let early = call(cx, &parent, None, "wait_for", serde_json::json!({ "id": q, "timeout_seconds": 1 }));
    assert!(early.text.starts_with("Still at it"), "{}", early.text);
    let begun = HookEvent { task: parent.clone(), agent: Some("q-1".into()), event: "UserPromptSubmit".into(), message: None, kind: None, file: None, said: None, replayed: None, session: None, guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
    step(cx, &mut |w, window, cx| w.on_hook(begun.clone(), window, cx));
    let said = HookEvent { task: parent.clone(), agent: Some("q-1".into()), event: "Stop".into(), message: None, kind: None, file: None, said: Some("In src/login.rs.".into()), replayed: None, session: None, guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
    step(cx, &mut |w, window, cx| w.on_hook(said.clone(), window, cx));
    let answer = call(cx, &parent, None, "wait_for", serde_json::json!({ "id": q }));
    assert_eq!(answer.text, "In src/login.rs.");
    workspace.update(cx, |w, _| {
        let asked = w.projects[0].tasks.iter().find(|t| t.path == parent).and_then(|t| t.questions.iter().find(|q| q.id == 1)).unwrap();
        assert!(asked.asked_by.as_deref() == Some(parent.as_path()) && !asked.unread, "the agent's to read, not yours");
    });
    // As after a restart: the ids from the state, its answer the one kept.
    workspace.update(cx, |w, _| w.crew = super::Crew::from_records(&w.crew.records()));
    assert_eq!(call(cx, &parent, None, "wait_for", serde_json::json!({ "id": q, "timeout_seconds": 1 })).text, "In src/login.rs.");
    // A question's agent shares its asker's folder: what another started is not its.
    let theirs = call(cx, &parent, Some("q-1"), "wait_for", serde_json::json!({ "id": q }));
    assert!(theirs.error, "{}", theirs.text);
    let refused = call(cx, &parent, Some("q-1"), "ask_agent", serde_json::json!({ "question": "x" }));
    assert!(refused.error && refused.text.contains("question's agent"), "{}", refused.text);
    let foreign = call(cx, &repo, None, "wait_for", serde_json::json!({ "id": q }));
    assert!(foreign.error, "an id of another task's agent: {}", foreign.text);
    // A question an agent asked proposes no task.
    let task = serde_json::json!({ "title": "Tune the server", "prompt": "Add the endpoint." });
    let refused = call(cx, &parent, Some("q-1"), "start_task", task.clone());
    assert!(refused.error && refused.text.contains("started by another agent"), "{}", refused.text);
    // One the user asked does, under its task: it reaches it, the task's own agent does not.
    workspace.update(cx, |w, _| w.projects[0].tasks.iter_mut().filter(|t| t.path == parent).flat_map(|t| t.questions.iter_mut()).for_each(|q| q.asked_by = None));
    let proposed = call(cx, &parent, Some("q-1"), "start_task", task);
    assert!(!proposed.error, "{}", proposed.text);
    let by_question = id_in(&proposed);
    let waits = call(cx, &parent, Some("q-1"), "wait_for", serde_json::json!({ "id": by_question, "timeout_seconds": 1 }));
    assert!(waits.text.starts_with("Still at it: waiting for the user"), "{}", waits.text);
    assert!(call(cx, &parent, None, "wait_for", serde_json::json!({ "id": by_question })).error, "not the task's own agent's");
    workspace.update(cx, |w, _| {
        let kept = super::Crew::from_records(&w.crew.records());
        assert!(kept.started.get(&(by_question as u32)).is_some_and(|s| s.by.as_deref() == Some("q-1")), "whose, kept in the state");
    });
    step(cx, &mut |w, window, cx| w.answer_proposal(by_question as u32, false, window, cx));
    assert_eq!(call(cx, &parent, Some("q-1"), "wait_for", serde_json::json!({ "id": by_question })).text, "The user declined it.");

    // The user goes on with the task: answered, the subagent's row goes; its answer can be had still.
    assert!(!repo.join(".told-q-1").exists(), "in its asker's worktree, not beside the main thread");
    workspace.update(cx, |w, _| w.projects[0].tasks.iter_mut().filter(|t| t.path == parent).flat_map(|t| t.questions.iter_mut()).for_each(|q| q.asked_by = Some(parent.clone())));
    workspace.update(cx, |w, cx| {
        let (pi, ti) = w.find(&parent).unwrap();
        let q = w.projects[pi].tasks[ti].questions[0].clone();
        assert_eq!(w.question_facts(pi, ti, &q, cx).state.as_deref(), Some("subagent"));
    });
    let next = HookEvent { task: parent.clone(), agent: None, event: "UserPromptSubmit".into(), message: None, kind: None, file: None, said: None, replayed: None, session: None, guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
    step(cx, &mut |w, window, cx| w.on_hook(next.clone(), window, cx));
    assert!(workspace.update(cx, |w, _| w.entry(&parent).unwrap().questions[0].closed > 0));
    assert_eq!(call(cx, &parent, None, "wait_for", serde_json::json!({ "id": q, "timeout_seconds": 1 })).text, "In src/login.rs.");
    assert!(call(cx, &parent, None, "tell_agent", serde_json::json!({ "id": q, "message": "And the tests?" })).text.contains("ask anew"));

    // Closed as you went on, what it said is there; closed by you at a later message, nothing is.
    for (tag, more) in [("q-2", false), ("q-3", true)] {
        let asked = call(cx, &parent, None, "ask_agent", serde_json::json!({ "question": "Review it." }));
        let id = id_in(&asked);
        wait(cx, "the next one's agent", &mut |_| parent.join(format!(".told-{tag}")).exists());
        up(cx, &parent, Some(tag));
        wait(cx, "it told", &mut |_| std::fs::read_to_string(parent.join(format!(".told-{tag}"))).is_ok_and(|t| t.contains("Review it.")));
        let long = "A finding. ".repeat(600);
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { agent: Some(tag.into()), ..begun.clone() }, window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { agent: Some(tag.into()), said: Some(long.clone()), ..said.clone() }, window, cx));
        if more {
            let told = call(cx, &parent, None, "tell_agent", serde_json::json!({ "id": id, "message": "And the tests?" }));
            assert!(!told.error, "{}", told.text);
            step(cx, &mut |w, window, cx| w.close_question(&parent, 3, window, cx));
        } else {
            // Its turn going on after your answer to a question is no prompt.
            let answered = HookEvent { sub: ideae_core::status::Sub { automatic: true, ..Default::default() }, ..next.clone() };
            step(cx, &mut |w, window, cx| w.on_hook(answered.clone(), window, cx));
            assert!(workspace.update(cx, |w, _| w.entry(&parent).unwrap().questions.iter().any(|q| q.id == 2 && q.closed == 0)), "not in the midst of a turn");
            step(cx, &mut |w, window, cx| w.on_hook(next.clone(), window, cx));
        }
        assert!(workspace.update(cx, |w, _| w.entry(&parent).unwrap().questions.iter().all(|q| q.closed > 0)));
        let answer = call(cx, &parent, None, "wait_for", serde_json::json!({ "id": id, "timeout_seconds": 1 })).text;
        // No transcript of it here: its start, said to be that.
        assert!(if more { answer == "The user closed this question." } else { answer.starts_with("A finding. A finding.") && answer.contains("only the start of this answer") }, "{answer}");
    }

    // A task: the user is asked; declined, it is said.
    let proposed = call(cx, &parent, None, "start_task", serde_json::json!({ "title": "Try another way", "prompt": "Do it with a form." }));
    let declined = id_in(&proposed) as u32;
    assert_eq!(workspace.update(cx, |w, _| w.proposals().len()), 1, "it waits in Needs you");
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        assert!(window.try_find(gpui_kit::SharedString::from(format!("proposal-{declined}"))).is_some(), "its row, with Start and Decline");
    })
    .unwrap();
    // The sidebar narrowed to a rail has it too.
    workspace.update(cx, |w, _| w.sidebar.sidebar_rail = true);
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        assert!(window.try_find(gpui_kit::SharedString::from(format!("rail-proposal-{declined}"))).is_some(), "on the rail");
    })
    .unwrap();
    workspace.update(cx, |w, _| w.sidebar.sidebar_rail = false);
    step(cx, &mut |w, window, cx| w.answer_proposal(declined, false, window, cx));
    assert_eq!(call(cx, &parent, None, "wait_for", serde_json::json!({ "id": declined })).text, "The user declined it.");
    // Allowed: made out of view, its agent sent the prompt, marked whose.
    let proposed = call(cx, &parent, None, "start_task", serde_json::json!({ "title": "Try another way", "prompt": "Do it with a form." }));
    let allowed = id_in(&proposed) as u32;
    step(cx, &mut |w, window, cx| w.answer_proposal(allowed, true, window, cx));
    let mut child = None;
    wait(cx, "the task made", &mut |cx| {
        child = workspace.update(cx, |w, _| w.projects[0].tasks.iter().find(|t| t.spawned_by.as_deref() == Some(parent.as_path()) && t.live.busy.is_none() && t.live.view.is_some()).map(|t| t.path.clone()));
        child.is_some()
    });
    let child = child.unwrap();
    wait(cx, "its agent", &mut |_| child.join(".told-").exists());
    up(cx, &child, None);
    wait(cx, "its agent told", &mut |_| std::fs::read_to_string(child.join(".told-")).is_ok_and(|t| t.contains("Do it with a form.")));
    assert_eq!(workspace.update(cx, |w, _| w.active.clone()), Some(parent.clone()), "what you look at stays");
    // Its work, as the agent that asked for it reads it.
    std::fs::write(child.join("form.txt"), "a form\n").unwrap();
    let changes = call(cx, &parent, None, "agent_changes", serde_json::json!({ "id": allowed }));
    assert!(!changes.error && changes.text.contains("Commits:\nnone") && changes.text.contains("form.txt"), "{}", changes.text);
    // Kept in the state: after a restart the same ids are known.
    workspace.update(cx, |w, _| {
        let again = super::Crew::from_records(&w.crew.records());
        assert_eq!(again.records(), w.crew.records());
        assert_eq!(again.records().len(), 6, "the three questions, the question's declined, these two");
    });
    let more = call(cx, &child, None, "start_task", serde_json::json!({ "title": "More", "prompt": "x" }));
    assert!(more.error && more.text.contains("started by another agent"), "{}", more.text);
    // Turned off in Settings: refused, even to an agent whose server still lists the tools.
    state::set_settings(state::Settings { agents_start_agents: false, ..state::settings() });
    let off = call(cx, &parent, None, "ask_agent", serde_json::json!({ "question": "x" }));
    assert!(off.error && off.text.contains("not allowed"), "{}", off.text);
    assert!(workspace.update(cx, |w, cx| w.snapshot(cx).projects[0].tasks.iter().any(|t| t.spawned_by.as_deref() == Some(parent.as_path()))), "kept in the state");

    step(cx, &mut |w, _, cx| {
        for view in w.views() {
            view.update(cx, |t, cx| t.shut_down_at_quit(cx));
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A task's agent and other projects: the first time it asks which it may
/// work with, the user is asked over its tab and links one, both ways; a
/// task proposed there is made in that project, told whose agent asked for
/// it, and reached as any; a question to a project not linked yet links it
/// when the user says so; a name the user would not link is not asked
/// again; a space can link all of its projects; kept apart, not asked again.
///
/// `cargo test -- --ignored agents_work_across_projects` after changing linked.rs.
#[gpui_kit::test]
#[ignore]
fn agents_work_across_projects(cx: &mut gpui_kit::TestAppContext) {
    use crate::agents::Profile;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-across-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let names = ["app", "server", "abc", "web"];
    for name in names {
        let made = std::process::Command::new("sh")
            .arg("-ec")
            .arg(format!("git init -q -b main {name}; cd {name}; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base"))
            .current_dir(&dir)
            .status()
            .unwrap();
        assert!(made.success());
    }
    let repo = |name: &str| dir.join(name).canonicalize().unwrap();
    let (app, server, abc, web) = (repo("app"), repo("server"), repo("abc"), repo("web"));
    // Claude Code's stand-in: what it was told goes to a file, then it waits.
    let claude = dir.join("bin").join("claude");
    crate::testing::script(&claude, "#!/bin/sh\n[ \"$1\" = -p ] && exit 0\nexec cat > \"$PWD/.told-$IDEAE_AGENT\"\n");
    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let project = |path: &Path| ProjectState { path: path.to_path_buf(), tasks: vec![TaskState { record: crate::state::TaskRecord { path: path.to_path_buf(), main: true, ..Default::default() }, ..Default::default() }], ..Default::default() };
    let saved = State { projects: [&app, &server, &abc, &web].into_iter().map(|p| project(p)).collect(), ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let mut settings = state::Settings { notifications: false, pr_status: false, agents_start_agents: true, ..Default::default() };
    settings.agents = vec![Profile { command: claude.display().to_string(), ..Profile::claude_code() }];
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
    // A tool called as the MCP server would: its answer to come.
    let send = |cx: &mut gpui_kit::TestAppContext, root: &Path, agent: Option<&str>, tool: &str, args: serde_json::Value| {
        let (tx, rx) = async_channel::bounded(1);
        let request = Request { root: root.to_path_buf(), token: String::new(), tool: tool.into(), args, agent: agent.map(str::to_string) };
        step(cx, &mut |w, window, cx| w.on_mcp(request.clone(), tx.clone(), window, cx));
        rx
    };
    let answer = |cx: &mut gpui_kit::TestAppContext, rx: async_channel::Receiver<Answer>, what: &str| -> Answer {
        let mut got = None;
        wait(cx, what, &mut |_| {
            got = rx.try_recv().ok();
            got.is_some()
        });
        got.unwrap()
    };
    let call = |cx: &mut gpui_kit::TestAppContext, root: &Path, tool: &str, args: serde_json::Value| -> Answer {
        let rx = send(cx, root, None, tool, args);
        answer(cx, rx, tool)
    };
    let id_in = |a: &Answer| a.text.split("id ").nth(1).and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse::<u32>().ok()).expect("an id");
    // What Claude Code says when it is up, which its prompt waits for.
    let up = |cx: &mut gpui_kit::TestAppContext, task: &Path, agent: Option<&str>| {
        let event = HookEvent { task: task.to_path_buf(), agent: agent.map(str::to_string), event: "SessionStart".into(), message: None, kind: None, file: None, said: None, replayed: None, session: None, guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
        step(cx, &mut |w, window, cx| w.on_hook(event.clone(), window, cx));
    };
    let pi_of = |cx: &mut gpui_kit::TestAppContext, path: &Path| workspace.update(cx, |w, _| w.project_at(path).unwrap());

    step(cx, &mut |w, window, cx| w.create_task(0, "Fix login".into(), String::new(), vec![String::new()], Vec::new(), window, cx));
    let mut parent = None;
    wait(cx, "the task", &mut |cx| {
        parent = workspace.update(cx, |w, _| w.projects[0].tasks.iter().find(|t| !t.main && t.live.busy.is_none() && t.live.view.is_some()).map(|t| t.path.clone()));
        parent.is_some()
    });
    let parent = parent.unwrap();
    let (app_pi, server_pi, abc_pi, web_pi) = (pi_of(cx, &app), pi_of(cx, &server), pi_of(cx, &abc), pi_of(cx, &web));

    // Asked which projects it may work with: the user is asked over its tab, the answer waits for that.
    let asked = send(cx, &parent, None, "projects", serde_json::json!({}));
    assert!(asked.try_recv().is_err(), "it waits for the user");
    cx.update_window(handle.into(), |_, window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        assert!(window.try_find("projects-ask-card").is_some(), "the question over its tab");
    })
    .unwrap();
    step(cx, &mut |w, window, cx| {
        w.pick_for_projects_ask(&app, &server);
        w.answer_projects_ask(&app, crate::workspace::linked::Choice::Chosen, window, cx);
    });
    let listed = answer(cx, asked, "the projects");
    assert!(listed.text.contains("- server") && !listed.text.contains("abc"), "{}", listed.text);
    workspace.update(cx, |w, _| {
        assert!(w.is_linked(app_pi, server_pi) && w.is_linked(server_pi, app_pi), "both ways");
        assert!(w.projects[server_pi].settings.linked.as_ref().is_some_and(|l| l.contains(&app.display().to_string())), "kept in each project's own layer");
    });
    // Asked again: at once, as kept.
    assert_eq!(call(cx, &parent, "projects", serde_json::json!({})).text, listed.text);

    // A task in the linked project: made there, told whose agent asked for it, under that task.
    let proposed = call(cx, &parent, "start_task", serde_json::json!({ "title": "Add the endpoint", "prompt": "Add GET /login.", "project": "Server" }));
    assert!(!proposed.error, "{}", proposed.text);
    let id = id_in(&proposed);
    assert!(workspace.update(cx, |w, _| w.proposals().iter().any(|p| p.0 == id && p.2 == "server: Add the endpoint")), "its project named");
    step(cx, &mut |w, window, cx| w.answer_proposal(id, true, window, cx));
    let mut child = None;
    wait(cx, "the task there", &mut |cx| {
        child = workspace.update(cx, |w, _| w.projects[server_pi].tasks.iter().find(|t| !t.main && t.live.busy.is_none() && t.live.view.is_some()).map(|t| t.path.clone()));
        child.is_some()
    });
    let child = child.unwrap();
    workspace.update(cx, |w, _| {
        assert_eq!(w.entry(&child).and_then(|t| t.spawned_by.clone()), Some(parent.clone()));
        assert_eq!(w.started_elsewhere().get(parent.as_path()).map(Vec::len), Some(1), "a line under its asker");
    });
    wait(cx, "its agent", &mut |_| child.join(".told-").exists());
    up(cx, &child, None);
    wait(cx, "its agent told", &mut |_| std::fs::read_to_string(child.join(".told-")).is_ok_and(|t| t.contains("in the project app asked for this task") && t.contains("Add GET /login.")));
    std::fs::write(child.join("endpoint.txt"), "GET /login\n").unwrap();
    let changes = call(cx, &parent, "agent_changes", serde_json::json!({ "id": id }));
    assert!(!changes.error && changes.text.contains("endpoint.txt"), "{}", changes.text);

    // A question to a project not linked: the user is asked; Link and ask links it and asks.
    let proposed = call(cx, &parent, "ask_agent", serde_json::json!({ "question": "Which port?", "project": "abc" }));
    assert!(!proposed.error && proposed.text.contains("not linked"), "{}", proposed.text);
    let id = id_in(&proposed);
    let waits = call(cx, &parent, "wait_for", serde_json::json!({ "id": id, "timeout_seconds": 1 }));
    assert!(waits.text.starts_with("Still at it: waiting for the user"), "{}", waits.text);
    step(cx, &mut |w, window, cx| w.answer_proposal_as(id, super::Allow::AndLink, window, cx));
    assert!(workspace.update(cx, |w, _| w.is_linked(app_pi, abc_pi)));
    wait(cx, "the question's agent there", &mut |_| abc.join(".told-q-1").exists());
    up(cx, &abc, Some("q-1"));
    wait(cx, "the question asked there", &mut |_| std::fs::read_to_string(abc.join(".told-q-1")).is_ok_and(|t| t.contains("in the project app:") && t.contains("Which port?")));

    // One not there, and one the user would not link: told alike, the second not asked again.
    let none = call(cx, &parent, "start_task", serde_json::json!({ "title": "x", "prompt": "x", "project": "nope" }));
    assert!(none.error && none.text.starts_with("No project called nope"), "{}", none.text);
    let proposed = call(cx, &parent, "start_task", serde_json::json!({ "title": "Page", "prompt": "Make it.", "project": "web" }));
    let id = id_in(&proposed);
    step(cx, &mut |w, window, cx| w.answer_proposal_as(id, super::Allow::No, window, cx));
    assert!(!workspace.update(cx, |w, _| w.is_linked(app_pi, web_pi)));
    let again = call(cx, &parent, "start_task", serde_json::json!({ "title": "Page", "prompt": "Make it.", "project": "web" }));
    assert!(again.error && again.text.starts_with("No project called web"), "{}", again.text);
    // Linked later, in Settings: reached after all.
    step(cx, &mut |w, _, cx| w.link_projects(app_pi, web_pi, cx));
    let linked = call(cx, &parent, "start_task", serde_json::json!({ "title": "Page", "prompt": "Make it.", "project": "web" }));
    assert!(!linked.error, "{}", linked.text);
    let id = id_in(&linked);
    workspace.update(cx, |w, _| {
        let kept = w.crew.records().into_iter().find(|r| r.id == id).unwrap();
        assert_eq!(kept.kind, "proposed_in", "a kind an older build sharing the store skips");
    });
    step(cx, &mut |w, window, cx| {
        w.answer_proposal(id, false, window, cx);
        let (a, b) = (w.project_at(&app).unwrap(), w.project_at(&web).unwrap());
        let (ak, bk) = (app.display().to_string(), web.display().to_string());
        let (mut sa, mut sb) = (w.projects[a].settings.clone(), w.projects[b].settings.clone());
        crate::layers::unlink(&mut sa, &ak, &mut sb, &bk);
        (w.projects[a].settings, w.projects[b].settings) = (sa, sb);
        w.resolve_projects(cx);
    });

    // Kept apart: a project's agents are not asked again.
    step(cx, &mut |w, window, cx| w.switch(&web, window, cx));
    wait(cx, "web's main thread", &mut |cx| workspace.update(cx, |w, _| w.entry(&web).is_some_and(|t| t.live.view.is_some())));
    let asked = send(cx, &web, None, "projects", serde_json::json!({}));
    step(cx, &mut |w, window, cx| w.answer_projects_ask(&web, crate::workspace::linked::Choice::Apart, window, cx));
    let kept = answer(cx, asked, "kept apart");
    assert!(kept.text.starts_with("None is open to you"), "{}", kept.text);
    assert!(workspace.update(cx, |w, _| w.projects[web_pi].values().linked_declined));
    assert!(call(cx, &web, "projects", serde_json::json!({})).text.starts_with("None is open to you"), "not asked again");

    // A space that links its projects: those of it, those added later too.
    step(cx, &mut |w, _, cx| {
        w.spaces = vec![crate::state::Space { id: "work".into(), name: "Work".into(), settings: crate::layers::Overrides { space_linked: Some(true), ..Default::default() }, ..Default::default() }];
        w.projects[web_pi].space = Some("work".into());
        w.projects[abc_pi].space = Some("work".into());
        w.resolve_projects(cx);
    });
    workspace.update(cx, |w, _| {
        assert!(w.linked_of(web_pi).iter().any(|&(bi, how)| bi == abc_pi && how == crate::layers::Linked::Space));
        assert!(!w.is_linked(web_pi, server_pi), "not of the space");
    });

    // A project removed: no link to it is kept by the others.
    step(cx, &mut |w, _, cx| {
        w.projects.retain(|p| p.path != server);
        w.forget_links_to(&server, cx);
    });
    workspace.update(cx, |w, _| {
        let app_pi = w.project_at(&app).unwrap();
        assert!(!w.projects[app_pi].settings.linked.as_ref().is_some_and(|l| l.contains(&server.display().to_string())));
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent is given all of an answer, not the start a row shows.
#[test]
fn an_answer_is_given_whole() {
    let long = format!("## Findings\n\n- **One** is `wrong`.\n\n```\ncode\n```\n{}", "And more. ".repeat(300));
    let shown = crate::said::Said::new(&crate::said::plain(&long)).unwrap().whole.to_string();
    assert!(shown.ends_with('…'));
    assert_eq!(super::whole_answer(shown.clone(), Some(long.clone())), long);
    // As a chat's is kept, not made plain.
    assert_eq!(super::whole_answer(crate::said::cap(&long, 800), Some(long.clone())), long);
    assert!(super::whole_answer(shown.clone(), Some("Another answer.".into())).contains("only the start"), "one of before");
    assert_eq!(super::whole_answer("Short.".into(), None), "Short.");
}
