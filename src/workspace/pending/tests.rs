use super::super::{ProjectState, Workspace, state};
use crate::state::State;

/// A new task is in view the moment it is asked for, its draft with the
/// keyboard, while origin is slow to answer. Made while you type, it waits
/// for a pause; what you typed goes to its agent with its prompt. Made
/// while you look at another task, it stays out of view.
///
/// `cargo test -- --ignored a_task_being_made` after changing pending.rs or how a task is made.
#[gpui_kit::test]
#[ignore]
fn a_task_being_made_is_in_view_at_once(cx: &mut gpui_kit::TestAppContext) {
    use crate::agents::Profile;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    use std::os::unix::fs::PermissionsExt as _;
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-pending-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let sh = |script: &str| crate::testing::sh(&dir, script);
    // origin, a moment late at every asking.
    sh("printf '#!/bin/sh\\nsleep 0.6\\nexec \"$1\" \"$2\"\\n' > slow.sh; chmod +x slow.sh; git init -q --bare -b main remote.git");
    sh("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; git config protocol.ext.allow always; echo one > f.txt; git add f.txt; git commit -qm base; git remote add origin \"ext::$(cd .. && pwd)/slow.sh %S $(cd ../remote.git && pwd)\"; git push -q -u origin main; git remote set-head origin main");
    let repo = dir.join("repo").canonicalize().unwrap();
    let claude = dir.join("bin").join("claude");
    std::fs::write(&claude, "#!/bin/sh\n[ \"$1\" = -p ] && exit 0\nexec sleep 60\n").unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: set before anything of the app reads them.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let mut settings = state::Settings { notifications: false, pr_status: false, send_new_prompt: false, ..Default::default() };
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
    let task_of = |w: &Workspace, title: &str| w.projects[0].tasks.iter().find(|t| t.title == title).map(|t| t.path.clone());

    step(cx, &mut |w, window, cx| w.open_main(0, window, cx));
    let main = workspace.update(cx, |w, _| w.active.clone().expect("the main thread in view"));

    // Asked for: in view at once, the keyboard with its draft; typed in, it waits for a pause.
    let mut first = None;
    step(cx, &mut |w, window, cx| {
        w.create_worktree_task(0, "Slow one".into(), "Do it".into(), vec![String::new()], Vec::new(), false, Vec::new(), window, cx);
        let at = task_of(w, "Slow one").expect("its row");
        assert_eq!(w.active.as_deref(), Some(at.as_path()), "in view while it is made");
        assert!(w.pending_has_keys(&at, window, cx), "the keyboard with its draft");
        w.type_in_pending(&at, "and the tests", true, window, cx);
        first = Some(at);
    });
    let first = first.unwrap();
    // Kept typing: made meanwhile, it waits.
    wait(cx, "made, waiting for the typing to pause", &mut |cx| {
        let done = workspace.update(cx, |w, _| w.pending_ready(&first));
        if !done {
            cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.type_in_pending(&first, "and the tests", true, window, cx))).unwrap();
        }
        done
    });
    workspace.update(cx, |w, _| assert!(w.entry(&first).is_some_and(|e| e.live.view.is_some()), "its agent starts out of sight meanwhile"));
    wait(cx, "in view at the pause", &mut |cx| workspace.update(cx, |w, _| w.entry(&first).is_some_and(|e| e.live.pending.is_none())));
    let queued = workspace.update(cx, |w, cx| w.view_of(&first).and_then(|v| v.read(cx).queued_for_agent()));
    assert_eq!(queued, Some(("Do it\n\nand the tests".to_string(), false)), "its prompt and what was typed, left to finish");
    workspace.update(cx, |w, _| assert_eq!(w.active.as_deref(), Some(first.as_path())));

    // Looked away from while it is made: what you look at stays.
    let mut second = None;
    step(cx, &mut |w, window, cx| {
        w.create_worktree_task(0, "Out of sight".into(), String::new(), vec![String::new()], Vec::new(), false, Vec::new(), window, cx);
        let at = task_of(w, "Out of sight").expect("its row");
        w.switch(&main, window, cx);
        second = Some(at);
    });
    let second = second.unwrap();
    wait(cx, "made", &mut |cx| workspace.update(cx, |w, _| w.entry(&second).is_some_and(|e| e.live.busy.is_none() && e.live.pending.is_none())));
    workspace.update(cx, |w, _| {
        assert_eq!(w.active.as_deref(), Some(main.as_path()), "not taken away from the main thread");
        assert!(w.entry(&second).is_some_and(|e| e.live.view.is_some()), "started out of sight");
    });

    step(cx, &mut |w, _, cx| {
        for view in w.views() {
            view.update(cx, |t, cx| t.shut_down_at_quit(cx));
        }
    });
    for task in [&first, &second] {
        let _ = std::process::Command::new("git").args(["worktree", "remove", "--force"]).arg(task).current_dir(&repo).status();
    }
    let _ = std::fs::remove_dir_all(&dir);
}
