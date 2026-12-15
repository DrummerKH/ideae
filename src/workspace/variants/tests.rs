use super::{branch_for, full_prompt, judge_pick, letter, span, tokens};
#[cfg(unix)]
use super::{Judged, RunSlot, RunState, end_run, judge_brief, run_captured, shell, tail};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

use super::{VariantInfo, Workspace};
use crate::state::{ProjectState, State, TaskState};

/// The sidebar's group and the group's screen draw, with what is known
/// of each variant, before any of them runs.
/// The tests that open the app's window say where its state is through
/// the environment, which is the whole process's: one at a time.
pub(crate) static ONE_WINDOW: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[gpui_kit::test]
fn a_group_draws_in_the_sidebar_and_on_its_screen(cx: &mut TestAppContext) {
    let _one = ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-group-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them. A state of its
    // own and no daemon: the test is no window of the app in use.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    // The group comes from a saved state, as after a restart; with a
    // project in it the app does not open the directory it runs in.
    let variant = |variant: u32, note: &str| TaskState {
        record: crate::state::TaskRecord {
            path: dir.join(format!("fix-login-{variant}")),
            branch: super::branch_for("fix-login-x1", variant),
            title: "Fix login".into(),
            group: "fix-login-x1".into(),
            variant,
            note: note.into(),
            prompt: "Users cannot log in with a plus in their address.".into(),
            created: crate::state::now() - 300,
            last_active: crate::state::now(),
            ..Default::default()
        },
        ..Default::default()
    };
    let other = TaskState { record: crate::state::TaskRecord { path: dir.join("other"), branch: "other".into(), title: "Something else".into(), ..Default::default() }, ..Default::default() };
    let mut tasks = vec![variant(1, ""), variant(2, "the smallest patch that works"), variant(3, ""), other];
    tasks[0].check = Some(super::Run { seconds: 4.2, output: "ok".into(), ..super::Run::new("cargo test", super::RunState::Passed) });
    let saved = State { projects: vec![ProjectState {
        path: dir.join("repo"),
        tasks,
        check: "cargo test".into(),
        check_auto: true,
        // What the judge said before the restart.
        verdicts: [("fix-login-x1".to_string(), super::Run { state: super::RunState::Passed, output: "B is the one.\n\nKEEP: B".into(), ..super::Run::new("", super::RunState::Passed) })].into(),
        ..Default::default()
    }], ..Default::default() };
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update(|cx| {
        workspace.update(cx, |w, _| {
            assert_eq!(w.projects.len(), 1, "the saved project and no other");
            assert!(w.groups.judges.contains_key("fix-login-x1") && w.groups.judged.contains("fix-login-x1"), "the verdict is back, and not asked for again");
            assert!(w.groups.checks.get(&dir.join("fix-login-1")).is_some_and(|run| run.what == "cargo test"), "and the check's result");
            w.groups.variant_info.insert(
                dir.join("fix-login-2"),
                VariantInfo { files: 2, additions: 14, deletions: 3, tokens: 38_400, answer: "Escaped the plus in the address parser.".into(), ..Default::default() },
            );
            w.overlap.touched.insert(dir.join("fix-login-1"), ["src/auth.rs".to_string()].into());
            w.overlap.touched.insert(dir.join("fix-login-2"), ["src/auth.rs".to_string(), "src/parse.rs".to_string()].into());
            w.find_shared();
            w.active_group = Some("fix-login-x1".into());
        });
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        for id in ["group-send", "group-another", "group-stop", "group-discard", "group-run", "group-run-auto", "group-judge"] {
            // Some are below the fold: the judge's opinion makes the screen long.
            assert!(window.try_find(id).is_some(), "{id} on the group's screen");
        }
        assert!(window.find("judge-tell").visible(), "the restored opinion, with its pick to send on");
        for ti in 0..3usize {
            assert!(window.try_find(("variant-keep", ti)).is_some(), "Keep of variant {ti}");
        }
        assert!(window.try_find(("variant-keep", 3usize)).is_none(), "the other task is no variant");

        // The dialog of a new task: more than one variant is a click.
        workspace.update(cx, |w, cx| w.new_task_dialog(0, window, cx));
        window.render_frame(cx);
        assert!(window.find("create-task").visible());
        window.click(("variants", 3usize), cx);
        assert!(window.find("create-task").visible() && window.find(("variants", 3usize)).visible());
    })
    .unwrap();
    workspace.update(cx, |w, cx| {
        assert_eq!(w.members("fix-login-x1").len(), 3);
        assert!(w.group_settled("fix-login-x1", cx), "none of them runs");
        assert_eq!(w.group_summary("fix-login-x1", cx), ("0 of 3 done".to_string(), false));
        // One variant deleted by hand, then another: what is left is a task like any other.
        w.projects[0].tasks.remove(0);
        w.dissolve_lonely_groups();
        assert_eq!(w.members("fix-login-x1").len(), 2);
        w.projects[0].tasks.remove(0);
        w.dissolve_lonely_groups();
        assert!(w.projects[0].tasks.iter().all(|t| t.group.is_empty()) && w.active_group.is_none());
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn names_and_prompts() {
    assert_eq!((letter(1), letter(3)), ("A".to_string(), "C".to_string()));
    assert_eq!(branch_for("fix-login-x1y2", 2), "fix-login-x1y2-b");
    assert_eq!(full_prompt("Fix it.\n", ""), "Fix it.\n");
    assert_eq!(full_prompt("Fix it.\n", " With the smallest patch. "), "Fix it.\n\nWith the smallest patch.");
    assert_eq!((tokens(950), tokens(38_400), tokens(1_250_000)), ("950".to_string(), "38k".to_string(), "1.2M".to_string()));
    assert_eq!((span(40), span(250), span(3900)), ("40s".to_string(), "4m".to_string(), "1h 5m".to_string()));
}

#[test]
fn the_judge_picks_by_its_last_line() {
    let printed = r#"{"type":"result","result":"B is the one.\n\nKEEP: B\n","usage":{"input_tokens":1200,"cache_creation_input_tokens":300,"cache_read_input_tokens":9000,"output_tokens":80}}"#;
    assert_eq!(crate::agents::claude::json_answer(printed), ("B is the one.\n\nKEEP: B".to_string(), 1580), "the answer, and what it took: not what was read from the cache again");
    assert_eq!(crate::agents::claude::json_answer("Plain words.\n"), ("Plain words.".to_string(), 0), "an agent that prints no JSON");
    assert_eq!(judge_pick("**KEEP: C**").as_deref(), Some("C"));
    assert_eq!(super::without_keep("B is the one.\n\nKEEP: B\n"), "B is the one.");
    assert_eq!(super::without_keep("No verdict."), "No verdict.");
    assert_eq!(judge_pick("B is the one.\n\nKEEP: B\n").as_deref(), Some("B"));
    assert_eq!(judge_pick("`KEEP: A`").as_deref(), Some("A"));
    assert_eq!(judge_pick("Neither.\nKEEP: none"), None);
    assert_eq!(judge_pick("No verdict."), None);
}

#[cfg(unix)]
#[test]
fn the_judge_is_given_the_task_each_diff_and_the_check() {
    let dir = std::env::temp_dir().join(format!("ideae-brief-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("out")).unwrap();
    let script = "git init -q -b main repo && cd repo && git config user.email t@t && git config user.name t \
            && echo one > f.txt && git add f.txt && git commit -qm base && echo two >> f.txt && echo fresh > new.txt";
    assert!(std::process::Command::new("sh").arg("-c").arg(script).current_dir(&dir).status().unwrap().success());
    let variant = Judged {
        letter: "B".into(),
        path: dir.join("repo"),
        base: "HEAD".into(),
        note: "the smallest patch".into(),
        check: Some(("make test".into(), "failed with exit 1 after 2.0 s".into(), "test login ... FAILED".into())),
        site: None,
        who: None,
    };
    let brief = judge_brief("Fix the login.", &[variant], &dir.join("out"));
    for part in ["<task>\nFix the login.\n</task>", "Variant B", "the smallest patch", "`make test` failed with exit 1", "test login ... FAILED", "KEEP: A"] {
        assert!(brief.contains(part), "{part} in {brief}");
    }
    let diff = std::fs::read_to_string(dir.join("out/B.diff")).unwrap();
    assert!(diff.contains("+two") && diff.contains("new file new.txt:\nfresh"), "the change and the new file: {diff}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_run_gives_its_output_and_how_it_went_and_can_be_stopped() {
    let slot = RunSlot::default();
    let (state, _, output) = run_captured(shell("cat; echo out; echo err >&2; exit 3"), Some("typed\n".into()), &slot);
    assert_eq!(state, RunState::Failed(3));
    assert!(output.contains("typed") && output.contains("out") && output.contains("err"), "{output}");
    assert_eq!(run_captured(shell("true"), None, &slot).0, RunState::Passed);
    assert_eq!(tail("a\nb\nc\n", 2), "b\nc");

    // Stopped with what it started: the sleep under the shell too.
    let running = slot.clone();
    let run = std::thread::spawn(move || run_captured(shell("sleep 30 & wait"), None, &running));
    let started = std::time::Instant::now();
    while slot.lock().unwrap().is_none() {
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    end_run(&slot);
    let (state, seconds, _) = run.join().unwrap();
    assert!(state == RunState::Stopped && seconds < 10., "{state:?} after {seconds}s");
}

/// A task in two variants on a real repository, all the way: made from
/// one commit, checked, judged (by a stand-in that answers as Claude
/// Code would), one kept, tried once more, then all discarded. The
/// agents' part is played by the hook events they would send.
///
/// With real terminals and git, it takes its time and now and then
/// more: run when variants change, `cargo test -- --ignored two_variants`.
#[cfg(unix)]
#[gpui_kit::test]
#[ignore]
fn two_variants_from_the_prompt_to_the_one_kept(cx: &mut TestAppContext) {
    use crate::agent::HookEvent;
    use std::os::unix::fs::PermissionsExt as _;
    let _one = ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    // The tasks' terminals are real: their threads wake the app when they like.
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-scenario-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let sh = crate::testing::sh;
    let git = |at: &std::path::Path, args: &[&str]| {
        String::from_utf8_lossy(&std::process::Command::new("git").args(args).current_dir(at).output().unwrap().stdout).trim().to_string()
    };
    crate::testing::new_repo(&dir, "echo one > f.txt; \
            printf '[[service]]\\nname = \"web\"\\ncommand = \"sleep 30\"\\nport = 43100\\nurl = \"http://localhost:{port}/\"\\n' > .ideae.toml; \
            git add f.txt .ideae.toml; git commit -qm base");
    let repo = dir.join("repo").canonicalize().unwrap();
    // The judge: what it is told goes to a file, and it answers as asked.
    let judge = dir.join("bin/claude");
    std::fs::write(&judge, format!("#!/bin/sh\ncat > '{}'\nprintf 'B does it with less.\\n\\nKEEP: B\\n'\n", dir.join("told.txt").display())).unwrap();
    std::fs::set_permissions(&judge, std::fs::Permissions::from_mode(0o755)).unwrap();

    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let project = ProjectState { path: repo.clone(), check: "test -f made.txt".into(), check_auto: true, ..Default::default() };
    let saved = State { projects: vec![project], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    crate::state::set_settings(crate::state::Settings { agent: judge.display().to_string(), agents: Vec::new(), notifications: false, pr_status: false, show_tokens: true, ..Default::default() });
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        // No agent in the tasks: their terminals are plain shells.
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    let step = |cx: &mut TestAppContext, act: &mut dyn FnMut(&mut Workspace, &mut gpui_kit::Window, &mut gpui_kit::Context<Workspace>)| {
        cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| act(w, window, cx))).unwrap();
        cx.run_until_parked();
    };
    let hook = |task: &std::path::Path, event: &str| HookEvent { task: task.to_path_buf(), agent: None, event: event.into(), message: None, kind: None, file: None, said: None, replayed: None, session: None, guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };

    step(cx, &mut |w, window, cx| w.create_task(0, "Fix login".into(), "Make the file.".into(), vec![String::new(), "With the smallest patch.".into()], Vec::new(), window, cx));
    let (group, paths) = workspace.update(cx, |w, _| {
        let tasks = &w.projects[0].work();
        assert_eq!(tasks.len(), 2, "two variants");
        assert!(tasks.iter().all(|t| t.live.busy.is_none() && t.live.view.is_some() && t.path.exists()), "made and started");
        assert!(tasks[0].base == tasks[1].base && !tasks[0].base.is_empty(), "from one commit");
        assert_eq!(w.active_group.as_deref(), Some(tasks[0].group.as_str()), "the group is in view");
        (tasks[0].group.clone(), [tasks[0].path.clone(), tasks[1].path.clone()])
    });
    assert_eq!(git(&paths[1], &["rev-parse", "--abbrev-ref", "HEAD"]), format!("{group}-b"));

    // A site in each: the variants serve it on ports of their own.
    step(cx, &mut |w, window, cx| w.serve_group(&group, true, window, cx));
    workspace.update(cx, |w, cx| {
        let sites: Vec<Option<String>> = w.projects[0].work().iter().map(|t| t.live.view.as_ref().unwrap().read(cx).site()).collect();
        assert_eq!(sites, [Some("http://localhost:43200/".to_string()), Some("http://localhost:43300/".to_string())]);
        assert!(w.projects[0].work().iter().all(|t| t.live.view.as_ref().unwrap().read(cx).running_services(cx).len() == 1), "served in each");
    });
    step(cx, &mut |w, window, cx| w.serve_group(&group, false, window, cx));
    workspace.update(cx, |w, cx| {
        assert!(w.projects[0].work().iter().all(|t| t.live.view.as_ref().unwrap().read(cx).running_services(cx).is_empty()), "and stopped");
    });

    // The agents work: A changes a line and makes the file, B only makes the file.
    sh(&paths[0], "echo two >> f.txt; echo a > made.txt");
    sh(&paths[1], "echo b > made.txt");
    step(cx, &mut |w, window, cx| {
        w.on_hook(hook(&paths[0], "UserPromptSubmit"), window, cx);
        w.on_hook(hook(&paths[1], "UserPromptSubmit"), window, cx);
        w.on_hook(hook(&paths[0], "Stop"), window, cx);
        assert!(!w.group_settled(&group, cx) && w.groups.judges.is_empty(), "B still works: nothing is judged");
    });
    // The last one stops: the project's check runs in each, then the judge reads them.
    step(cx, &mut |w, window, cx| w.on_hook(hook(&paths[1], "Stop"), window, cx));
    // Checks and the judge run on threads of their own: wait for them.
    for _ in 0..1000 {
        if workspace.update(cx, |w, _| w.groups.judges.get(&group).is_some_and(|run| run.is_over())) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
    workspace.update(cx, |w, cx| {
        assert!(w.group_settled(&group, cx));
        for path in &paths {
            assert_eq!(w.groups.checks.get(path).map(|run| run.state), Some(RunState::Passed), "the check in {}", path.display());
        }
        let verdict = w.groups.judges.get(&group).expect("a verdict");
        assert_eq!((verdict.state, judge_pick(&verdict.output).as_deref()), (RunState::Passed, Some("B")), "{}", verdict.output);
    });
    let told = std::fs::read_to_string(dir.join("told.txt")).unwrap();
    for part in ["Make the file.", "Variant A", "Variant B", "With the smallest patch.", "`test -f made.txt` passed"] {
        assert!(told.contains(part), "{part} in what the judge was told:\n{told}");
    }
    // What was found out is in the state: there after a restart.
    workspace.update(cx, |w, cx| {
        let saved = w.snapshot(cx);
        assert!(saved.projects[0].verdicts.get(&group).is_some_and(|run| run.output.contains("KEEP: B")));
        assert!(saved.projects[0].tasks.iter().filter(|t| !t.main).all(|t| t.check.as_ref().is_some_and(|run| run.state == RunState::Passed)));
    });
    // What an agent has used is known: its task shows how full its context is, the title what the day took.
    workspace.update(cx, |w, cx| {
        let limits = vec![crate::meter::Limit { name: "5h".into(), used: 23., resets: crate::state::now() + 3600 }, crate::meter::Limit { name: "7d".into(), used: 41., resets: 1 }];
        let used = crate::usage::Usage { context: 170_000, recent: 495_000, limits, limits_at: 1, ..Default::default() };
        w.used.usage.insert(paths[0].clone(), (None, used));
        let _ = w.recount_usage();
        cx.notify();
    });
    // The screen draws with all of it on.
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("group-judge").visible());
        assert!(window.find("tokens-day").visible() && window.find("context-dial").visible());
        assert!(window.find("plan-limits").visible(), "the plan's limits by it");
        assert!(window.find("compare-A-B").visible(), "the pair, by the files changed");
    })
    .unwrap();
    workspace.update(cx, |w, _| {
        let names: Vec<Vec<String>> = w.limits().into_iter().map(|(_, limits)| limits.into_iter().map(|l| l.name).collect()).collect();
        assert_eq!(names, [["5h"]], "a window past its reset left out");
    });
    use gpui_kit::component::WindowExt as _;
    // A against B: they differ in what they made, and the diff of that opens.
    step(cx, &mut |w, window, cx| w.compare_variants(&paths[0], &paths[1], window, cx));
    for _ in 0..500 {
        if cx.update_window(handle.into(), |_, window, cx| window.has_active_dialog(cx)).unwrap() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
    cx.update_window(handle.into(), |_, window, cx| {
        assert!(window.has_active_dialog(cx), "the comparison is shown");
        window.render_frame(cx);
        window.close_all_dialogs(cx);
    })
    .unwrap();
    cx.run_until_parked();

    // From A to B on a chip: the file open in A is the one B shows, and the changes stay the changes.
    step(cx, &mut |w, window, cx| {
        w.switch(&paths[0], window, cx);
        let file = paths[0].join("f.txt");
        w.active_view().unwrap().update(cx, |t, cx| t.open_file(file, 1, window, cx));
    });
    step(cx, &mut |w, window, cx| w.switch_variant(&paths[1], window, cx));
    workspace.update(cx, |w, cx| {
        assert_eq!(w.active.as_deref(), Some(paths[1].as_path()));
        let place = w.active_view().unwrap().read(cx).shown_place(cx).expect("a file in front");
        assert_eq!((place.0, place.1.as_str()), (false, "f.txt"), "B's own f.txt");
    });
    step(cx, &mut |w, window, cx| {
        w.active_view().unwrap().update(cx, |t, cx| t.show_view(1, window, cx));
        w.switch_variant(&paths[0], window, cx);
    });
    workspace.update(cx, |w, cx| assert_eq!(w.active_view().unwrap().read(cx).shown_view(), 1, "A's changes"));

    // A's history draws, with what narrows it and what can be done with a commit.
    step(cx, &mut |w, window, cx| w.active_view().unwrap().update(cx, |t, cx| t.show_view(2, window, cx)));
    for _ in 0..300 {
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx)).unwrap();
        cx.run_until_parked();
        if cx.update_window(handle.into(), |_, window, _| window.try_find("commit-pick").is_some()).unwrap() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cx.update_window(handle.into(), |_, window, _| {
        for id in ["history-branch", "commit-pick", "commit-revert", "commit-task", "commit-compare"] {
            assert!(window.find(id).visible(), "{id}");
        }
    })
    .unwrap();

    // Presenting with A alone: B leaves the window, and what it asks meanwhile is told at the end.
    step(cx, &mut |w, window, cx| {
        w.switch(&paths[1], window, cx);
        w.present([paths[0].clone()].into(), window, cx);
    });
    workspace.update(cx, |w, _| {
        let (a, b) = (w.find(&paths[0]).unwrap(), w.find(&paths[1]).unwrap());
        assert!(w.shows(a.0, a.1) && !w.shows(b.0, b.1));
        assert_eq!(w.active.as_deref(), Some(paths[0].as_path()), "the task in hand was not one to show");
    });
    step(cx, &mut |w, window, cx| {
        w.on_hook(hook(&paths[1], "UserPromptSubmit"), window, cx);
        w.on_hook(hook(&paths[1], "Stop"), window, cx);
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("presenting").visible(), "that it is on, and the way out");
        assert_eq!(crate::zoom::scale(cx), 1.25, "text of the size for an audience");
        assert_eq!(crate::zoom::current(cx).terminal, None, "the terminals drawn larger, their own size not taken for a new choice");
        assert!(window.find("sidebar-rail").visible() && window.try_find("sidebar-peek").is_none(), "the tasks as a rail, their names out of sight");
        assert!(crate::workspace::present::on());
        assert!(window.try_find("tokens-day").is_none(), "what the agents took is not for the audience");
        assert!(window.try_find("plan-limits").is_none());
    })
    .unwrap();
    workspace.update(cx, |w, cx| {
        let saved = w.snapshot(cx);
        assert_eq!(saved.presenting.map(|p| p.kept), Some(vec![paths[0].clone()]), "on again after a restart");
    });
    step(cx, &mut |w, window, cx| w.end_presentation(window, cx));
    workspace.update(cx, |w, _| {
        let b = w.find(&paths[1]).unwrap();
        assert!(!w.is_presenting() && w.shows(b.0, b.1));
    });
    cx.update(|cx| {
        assert_eq!(crate::zoom::scale(cx), 1., "and of your own size again");
        assert_eq!(crate::zoom::current(cx).terminal, None);
    });
    assert!(!crate::workspace::present::on());
    // Dragged narrow, the sidebar is a rail; the whole of it opens over the task, with the way back.
    workspace.update(cx, |w, cx| {
        (w.sidebar.sidebar_rail, w.sidebar.sidebar_peek) = (true, true);
        cx.notify();
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        for id in ["sidebar-rail", "sidebar-peek"] {
            assert!(window.find(id).visible(), "{id}");
        }
    })
    .unwrap();
    // What the rail says of a task whose agent does not run.
    workspace.update(cx, |w, cx| {
        let (pi, ti) = w.find(&paths[0]).unwrap();
        let view = w.projects[pi].tasks[ti].live.view.take();
        w.projects[pi].tasks[ti].starred = true;
        // On the rail itself: what goes on in a line, the figures in another.
        assert_eq!(w.rail_doing(pi, ti, cx), None, "paused is the sign before its name: no line of its own");
        assert_eq!(w.rail_figures(pi, ti, cx).into_iter().map(|(figure, _)| figure).collect::<Vec<_>>(), ["★"]);
        w.projects[pi].tasks[ti].starred = false;
        w.projects[pi].tasks[ti].live.view = view;
    });
    workspace.update(cx, |w, cx| {
        (w.sidebar.sidebar_rail, w.sidebar.sidebar_peek) = (false, false);
        cx.notify();
    });
    // Spaces: the project is sorted into one; in another nothing of it is in the window or told, in all of them it is back.
    step(cx, &mut |w, window, cx| {
        let space = |id: &str, name: &str| crate::workspace::spaces::Space { id: id.into(), name: name.into(), ..Default::default() };
        w.set_spaces(vec![space("w", "Work"), space("h", "Home")], window, cx);
        w.set_project_space(0, Some("w".into()), window, cx);
        w.switch(&paths[0], window, cx);
        w.switch_space(Some("w".into()), window, cx);
    });
    workspace.update(cx, |w, cx| {
        assert!(w.in_space(0) && w.active.as_deref() == Some(paths[0].as_path()), "its own space: as before");
        assert_eq!(w.waiting_elsewhere(cx), 0);
    });
    step(cx, &mut |w, window, cx| w.switch_space(Some("h".into()), window, cx));
    step(cx, &mut |w, window, cx| {
        w.on_hook(hook(&paths[1], "UserPromptSubmit"), window, cx);
        w.on_hook(hook(&paths[1], "Stop"), window, cx);
    });
    workspace.update(cx, |w, cx| {
        let b = w.find(&paths[1]).unwrap();
        assert!(!w.in_space(0) && !w.shows(b.0, b.1) && w.active.is_none(), "another space: its task left the window");
        assert!(w.waiting_elsewhere(cx) >= 1, "that one waits there is a number by the switch");
        assert_eq!(w.used.usage_shown.tokens, 0, "what its agents took is not this space's");
        let saved = w.snapshot(cx);
        assert_eq!((saved.space.as_deref(), saved.projects[0].space.as_deref()), (Some("Home"), Some("Work")), "by name, for older versions");
        assert_eq!((saved.space_id.as_deref(), saved.projects[0].space_id.as_deref()), (Some("h"), Some("w")));
        assert!(!saved.tells_of(&paths[1]), "nor is it told of with the window closed");
        assert!(crate::sysmon::OUT_OF_WINDOW.lock().unwrap().contains(&paths[1].display().to_string()), "nor named in the load readout");
        let long = crate::workspace::spaces::Space { name: "Client".into(), icon: "CLIENT".into(), color: 2, ..Default::default() };
        assert_eq!((long.mark(), crate::workspace::spaces::Space { name: "home".into(), ..Default::default() }.mark()), ("CLI".to_string(), "H".to_string()));
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("space-switch").visible());
    })
    .unwrap();
    // Renamed, the space keeps its projects; removed, they are in none and in every one.
    step(cx, &mut |w, window, cx| {
        let space = |id: &str, name: &str| crate::workspace::spaces::Space { id: id.into(), name: name.into(), ..Default::default() };
        w.set_spaces(vec![space("w", "Job"), space("h", "Home")], window, cx);
    });
    workspace.update(cx, |w, cx| {
        assert_eq!(w.projects[0].space.as_deref(), Some("w"));
        assert_eq!(w.snapshot(cx).projects[0].space.as_deref(), Some("Job"), "its name follows");
    });
    step(cx, &mut |w, window, cx| w.switch_space(None, window, cx));
    workspace.update(cx, |w, _| assert!(w.in_space(0) && w.active.is_some(), "all of them: a task is in hand again"));
    step(cx, &mut |w, window, cx| w.set_spaces(Vec::new(), window, cx));
    workspace.update(cx, |w, cx| {
        assert!(w.projects[0].space.is_none() && w.space.is_none() && w.snapshot(cx).tells_of(&paths[1]));
        assert!(crate::sysmon::OUT_OF_WINDOW.lock().unwrap().is_empty(), "all in the window: all named");
    });
    step(cx, &mut |w, window, cx| w.spaces_dialog(window, cx));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("space-add").visible());
        assert!(window.try_find("space-projects").is_none(), "no spaces: nothing to sort the projects into");
        window.close_all_dialogs(cx);
    })
    .unwrap();
    cx.run_until_parked();
    // A theme gone to in the list is drawn at once and is the one set; the list itself draws.
    step(cx, &mut |w, window, cx| w.use_theme("Gruvbox", window, cx));
    cx.update(|cx| assert_eq!((crate::theme::family(cx), crate::state::settings().theme.as_str()), ("Gruvbox", "Gruvbox")));
    step(cx, &mut |w, window, cx| w.theme_picker(window, cx));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.close_all_dialogs(cx);
    })
    .unwrap();
    step(cx, &mut |w, window, cx| w.use_theme("Ayu", window, cx));
    // The question of what to leave in the window draws, with its way on.
    step(cx, &mut |w, window, cx| w.presentation_dialog(window, cx));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("present-go").visible());
        window.close_all_dialogs(cx);
    })
    .unwrap();
    cx.run_until_parked();

    // B is kept: A goes, parked; B gets the clean branch name.
    step(cx, &mut |w, window, cx| w.settle_group(&group, Some(&paths[1]), &super::pushed_of(&w.member_paths(&group)), window, cx));
    workspace.update(cx, |w, _| {
        let tasks = &w.projects[0].work();
        assert_eq!(tasks.len(), 1, "only the one kept");
        assert!(tasks[0].path == paths[1] && tasks[0].group.is_empty() && tasks[0].branch == group, "a task of its own on {}", tasks[0].branch);
        assert_eq!(w.active.as_deref(), Some(paths[1].as_path()));
        assert!(w.groups.judges.is_empty() && w.groups.checks.is_empty(), "nothing of the group is left");
    });
    assert!(!paths[0].exists() && git(&paths[1], &["rev-parse", "--abbrev-ref", "HEAD"]) == group);
    let parked = git(&repo, &["for-each-ref", "--format=%(refname)", crate::git::PARKED]);
    assert!(parked.ends_with(&format!("-{group}/a")), "A is parked: {parked}");
    assert!(git(&repo, &["show", "--stat", "--format=", &parked]).contains("made.txt"), "with its uncommitted work");

    // One more try at it: the kept one becomes A again, and the new one
    // gets a letter whose directory is free (B's is the kept one's).
    step(cx, &mut |w, _, cx| w.set_task_memo(&paths[1], "Acme #support".into(), cx));
    step(cx, &mut |w, window, cx| w.add_variant(&paths[1], "Make the file.".into(), "Another way.".into(), String::new(), window, cx));
    workspace.update(cx, |w, _| assert!(w.projects[0].work().iter().all(|t| t.memo == "Acme #support"), "one task, one note: the new one has it too"));
    let third = workspace.update(cx, |w, _| {
        let tasks = &w.projects[0].work();
        assert_eq!(tasks.len(), 2, "the kept one and the new one");
        assert!(tasks[0].path == paths[1] && tasks[0].variant == 1 && tasks[0].live.view.is_some(), "the kept one is there, running");
        assert!(tasks[1].branch == format!("{group}-c") && tasks[1].live.busy.is_none() && tasks[1].path.exists(), "the new one is {}", tasks[1].branch);
        tasks[1].path.clone()
    });

    // None of them after all.
    step(cx, &mut |w, window, cx| w.settle_group(&group, None, &super::pushed_of(&w.member_paths(&group)), window, cx));
    workspace.update(cx, |w, _| assert!(w.projects[0].work().is_empty() && w.active_group.is_none()));
    assert!(!paths[1].exists() && !third.exists());
    assert_eq!(git(&repo, &["for-each-ref", "--format=%(refname)", crate::git::PARKED]).lines().count(), 3, "all three parked");
    assert_eq!(git(&repo, &["worktree", "list", "--porcelain"]).matches("worktree ").count(), 1, "only the main checkout is left");

    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(repo.with_file_name("repo.worktrees"));
}

/// The tasks open in the last run: the one in view with the window,
/// the others right after, and all of them open to a save in between.
#[cfg(unix)]
#[gpui_kit::test]
#[ignore]
fn the_tasks_of_the_last_run_come_back_after_the_one_in_view(cx: &mut TestAppContext) {
    let _one = ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("restore");
    let script = "git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; \
            git commit -qm base; git worktree add -q ../repo.worktrees/other -b other";
    assert!(std::process::Command::new("sh").arg("-ec").arg(script).current_dir(&dir).status().unwrap().success());
    let repo = dir.join("repo").canonicalize().unwrap();
    let other = repo.with_file_name("repo.worktrees").join("other");
    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let tasks = vec![
        // With a file open, which asks for the keyboard as it is restored.
        TaskState {
            record: crate::state::TaskRecord {
                path: repo.clone(),
                branch: "main".into(),
                main: true,
                seen_at: 100,
                ..Default::default()
            },
            open: true,
            session: crate::state::TaskSession {
            tabs: vec![
            crate::state::TabSession { kind: "agent".into(), ..Default::default() },
            crate::state::TabSession { kind: "file".into(), path: Some("f.txt".into()), ..Default::default() },
            ],
            left_active: Some(1),
            ..Default::default()
            },
            ..Default::default()
        },
        TaskState { record: crate::state::TaskRecord { path: other.clone(), branch: "other".into(), title: "Other".into(), ..Default::default() }, open: true, ..Default::default() },
    ];
    let saved = State { projects: vec![ProjectState { path: repo.clone(), tasks, ..Default::default() }], active_task: Some(other.clone()), ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    crate::state::set_settings(crate::state::Settings { notifications: false, pr_status: false, ..Default::default() });
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let (other, repo) = (other.clone(), repo.clone());
        gpui_kit::open_window(options, cx, move |window, cx| {
            let workspace = cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx));
            // Before anything else runs: as the first frame finds it.
            workspace.update(cx, |w, cx| {
                assert_eq!(w.active.as_deref(), Some(other.as_path()));
                let loaded: Vec<bool> = w.projects[0].tasks.iter().map(|t| t.live.view.is_some()).collect();
                assert_eq!((loaded, w.restoring.clone()), (vec![false, true], vec![repo.clone()]), "the one in view, the other to come");
                assert!(w.snapshot(cx).projects[0].tasks.iter().all(|t| t.open), "a save now keeps both open");
            });
            workspace
        })
    });
    cx.run_until_parked();
    workspace.update(cx, |w, _| {
        assert!(w.restoring.is_empty() && w.projects[0].tasks.iter().all(|t| t.live.view.is_some()), "both back");
        assert_eq!(w.active.as_deref(), Some(other.as_path()));
    });
    // The keyboard is still with the task in view, not with the file of the one that came after.
    cx.update_window(handle.into(), |_, window, cx| {
        let views: Vec<_> = workspace.read(cx).projects[0].tasks.iter().map(|t| t.live.view.clone().unwrap()).collect();
        let focused: Vec<bool> = views.iter().map(|view| view.read(cx).front_tab_has_focus(window, cx)).collect();
        assert_eq!(focused, [false, true], "the main checkout restored later, the task in view");
    })
    .unwrap();
    // What the daemon heard before is told again on connect: new only
    // when it came after the task was last looked at.
    let hook = |event: &str, replayed: Option<u64>| crate::agent::HookEvent { task: repo.clone(), agent: None, event: event.into(), message: None, kind: None, file: None, said: None, replayed, session: None, guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
    let unseen_after = |cx: &mut TestAppContext, event: crate::agent::HookEvent| {
        cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.on_hook(event, window, cx))).unwrap();
        workspace.update(cx, |w, cx| w.projects[0].tasks[0].live.view.as_ref().unwrap().read(cx).unseen)
    };
    assert!(!unseen_after(cx, hook("Stop", Some(90))), "a turn that ended before the last look");
    unseen_after(cx, hook("UserPromptSubmit", None));
    assert!(unseen_after(cx, hook("Stop", Some(200))), "one that ended after it");
    workspace.update(cx, |w, cx| assert_eq!(w.snapshot(cx).projects[0].tasks[0].seen_at, 100, "the last look is kept"));
    workspace.update(cx, |w, cx| {
        for view in w.views() {
            view.update(cx, |t, cx| t.shut_down(cx));
        }
    });
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

