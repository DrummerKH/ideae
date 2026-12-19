#[cfg_attr(not(unix), allow(unused_imports))]
use super::{ProjectState, State, Workspace, state};

/// A task titled by a ticket's key alone is named after its agent's
/// first turn, by the agent for quick questions: its title only, the
/// branch left to its agent and the project's rules.
///
/// `cargo test -- --ignored a_ticket_task_is_named` after changing it.
#[cfg(unix)]
#[gpui_kit::test]
#[ignore]
fn a_ticket_task_is_named_by_its_agent(cx: &mut gpui_kit::TestAppContext) {
    use crate::agent::HookEvent;
    use crate::agents::Profile;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-ticket-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let sh = |script: &str| crate::testing::sh(&dir, script);
    sh("git init -q --bare -b main remote.git; git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base; git remote add origin \"$(cd ../remote.git && pwd)\"; git push -q -u origin main; git remote set-head origin main");
    let repo = dir.join("repo").canonicalize().unwrap();
    // Claude Code's stand-in: asked once (-p), it names the task; else it waits.
    let claude = dir.join("bin").join("claude");
    crate::testing::script(&claude, "#!/bin/sh\nif [ \"$1\" = -p ]; then cat >/dev/null; echo 'Fix login'; exit 0; fi\nexec sleep 60\n");
    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let mut settings = state::Settings { notifications: false, pr_status: false, ..Default::default() };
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
    let made = |cx: &mut gpui_kit::TestAppContext, key: &str| -> std::path::PathBuf {
        let key = key.to_string();
        step(cx, &mut |w, window, cx| w.create_task(0, key.clone(), String::new(), vec![String::new()], Vec::new(), window, cx));
        let mut path = None;
        wait(cx, "the task", &mut |cx| {
            path = workspace.update(cx, |w, _| w.projects[0].tasks.iter().find(|t| t.title == key && t.live.busy.is_none() && t.live.view.is_some()).map(|t| t.path.clone()));
            path.is_some()
        });
        path.unwrap()
    };
    let turn = |cx: &mut gpui_kit::TestAppContext, task: &std::path::Path| {
        for (event, said) in [("UserPromptSubmit", None), ("Stop", Some("The issue asks to fix the login form."))] {
            let hook = HookEvent { task: task.to_path_buf(), agent: None, event: event.into(), message: None, kind: None, file: None, said: said.map(str::to_string), replayed: None, session: None, guessed: false, sub: Default::default(), worktree: None, call: None, plan: None };
            step(cx, &mut |w, window, cx| w.on_hook(hook.clone(), window, cx));
        }
    };
    let named = |cx: &mut gpui_kit::TestAppContext, task: &std::path::Path| workspace.update(cx, |w, _| w.projects[0].tasks.iter().find(|t| t.path == task).map(|t| (t.title.clone(), t.branch.clone())).unwrap());
    let head = |task: &std::path::Path| String::from_utf8(std::process::Command::new("git").args(["branch", "--show-current"]).current_dir(task).output().unwrap().stdout).unwrap().trim().to_string();

    let one = made(cx, "DEV-1");
    turn(cx, &one);
    wait(cx, "DEV-1 named", &mut |cx| named(cx, &one).0 == "DEV-1 Fix login");
    assert_eq!((named(cx, &one).1, head(&one)), ("DEV-1".to_string(), "DEV-1".to_string()), "the branch is not renamed under its agent");
    // Named once: a title of yours after it stays.
    step(cx, &mut |w, _, _| w.entry_mut(&one).unwrap().title = "DEV-1".into());
    turn(cx, &one);
    assert_eq!(named(cx, &one).0, "DEV-1");

    step(cx, &mut |w, _, cx| {
        for view in w.views() {
            view.update(cx, |t, cx| t.shut_down_at_quit(cx));
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_ticket_s_words_name_its_branch() {
    let linear = "https://linear.app/acme/issue/ENG-123/fix-the-login-form";
    let found = crate::integrations::tickets::ticket_in(linear, &[]).unwrap();
    assert_eq!(crate::naming::branch_name(&format!("{} {}", found.ticket.key, found.words)), "ENG-123_fixTheLoginForm");
    assert_eq!(super::told_of(&found, false), format!("Linear issue ENG-123 ({linear}): read it, its description and comments, and do what it asks."));
}
