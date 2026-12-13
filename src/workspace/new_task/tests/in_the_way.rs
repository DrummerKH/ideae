use super::{TaskEntry, Workspace};
use crate::state::{ProjectState, State};
use gpui_kit::{AppContext as _, Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

/// A request's task is made at a placeholder and moved to its worktree
/// once that is there; the list's look at git found the worktree
/// meanwhile and made a row of it. The made task takes that row's place:
/// one row of the path, with its title and its review mark.
#[gpui_kit::test]
fn a_request_s_task_takes_the_row_git_found_meanwhile(cx: &mut TestAppContext) {
    let _one = super::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = crate::testing::fresh("found-meanwhile");
    let ok = std::process::Command::new("bash")
        .arg("-ec")
        .arg("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base")
        .current_dir(&dir)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(700.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.run_until_parked();
    let placeholder = crate::git::task_worktree_dir(&repo, "request-7.making-1");
    let path = crate::git::task_worktree_dir(&repo, "DEV-7");
    workspace.update(cx, |w, _| {
        w.projects[0].tasks.push(TaskEntry { rec: crate::state::TaskRecord { path: placeholder.clone(), title: "#7".into(), review: true, ..Default::default() }, live: super::TaskLive { busy: Some("fetching #7…".into()), ..Default::default() }, ..Default::default() })
    });
    // Its worktree made, and the list's look at git before the task hears of it.
    let made = std::process::Command::new("git").arg("-C").arg(&repo).args(["worktree", "add", "-q", "-b", "DEV-7"]).arg(&path).status().unwrap().success();
    assert!(made);
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.sync_worktrees(window, cx))).unwrap();
    cx.run_until_parked();
    let at_path = |cx: &mut TestAppContext| workspace.update(cx, |w, _| w.projects[0].tasks.iter().filter(|t| t.path == path).map(|t| (t.title.clone(), t.review)).collect::<Vec<_>>());
    assert_eq!(at_path(cx), [(String::new(), false)], "the row git's look made");
    // Made: as create_request_task moves its task there.
    workspace.update(cx, |w, _| {
        let t = w.move_made_task(&placeholder, &path).expect("the task being made");
        t.title = "Fix it".into();
        t.live.busy = None;
    });
    assert_eq!(at_path(cx), [("Fix it".to_string(), true)], "one row, the made task's");
    // The mark taken off by hand, and put back.
    workspace.update(cx, |w, cx| w.toggle_review(&path, cx));
    assert_eq!(at_path(cx), [("Fix it".to_string(), false)]);
    workspace.update(cx, |w, cx| w.toggle_review(&path, cx));
    assert_eq!(at_path(cx), [("Fix it".to_string(), true)]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A task already on the branch a new one would make keeps its row: the
/// new one is refused before git. One git fails takes only its own row,
/// the one still being made, whichever else is at its path.
#[gpui_kit::test]
fn a_new_task_leaves_the_row_of_one_there(cx: &mut TestAppContext) {
    let _one = super::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = crate::testing::fresh("in-the-way");
    let ok = std::process::Command::new("bash")
        .arg("-ec")
        .arg("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base")
        .current_dir(&dir)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let repo = dir.join("repo");
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(700.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    let path = crate::git::task_worktree_dir(&repo, "DEV-7");
    let rows = |cx: &mut TestAppContext| workspace.update(cx, |w, _| w.projects[0].tasks.iter().filter(|t| !t.main).map(|t| (t.title.clone(), t.live.busy.is_some())).collect::<Vec<_>>());
    // A real worktree: the list keeps no row of a task git has none of.
    let made = std::process::Command::new("git").arg("-C").arg(&repo).args(["worktree", "add", "-q", "-b", "DEV-7"]).arg(&path).status().unwrap().success();
    assert!(made);
    cx.run_until_parked();
    workspace.update(cx, |w, _| {
        let tasks = &mut w.projects[0].tasks;
        match tasks.iter_mut().find(|t| t.path == path) {
            Some(t) => t.title = "DEV-7 paused".into(),
            None => tasks.push(TaskEntry { rec: crate::state::TaskRecord { path: path.clone(), branch: "DEV-7".into(), title: "DEV-7 paused".into(), ..Default::default() }, ..Default::default() }),
        }
    });
    cx.update_window(handle.into(), |_, window, cx| {
        workspace.update(cx, |w, cx| w.create_worktree_task(0, "DEV-7".into(), String::new(), vec![String::new()], Vec::new(), false, Vec::new(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(rows(cx), [("DEV-7 paused".to_string(), false)], "refused: one task of the branch, the one there");
    // Its folder there already, of no task: git refuses, its row goes.
    std::fs::create_dir_all(crate::git::task_worktree_dir(&repo, "DEV-8")).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        workspace.update(cx, |w, cx| w.create_worktree_task(0, "DEV-8".into(), String::new(), vec![String::new()], Vec::new(), false, Vec::new(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(rows(cx), [("DEV-7 paused".to_string(), false)], "failed: its own row gone, the other kept");
    // One made at its path anyway (by an older build) and failed: its row goes, not the other.
    workspace.update(cx, |w, _| {
        w.projects[0].tasks.push(TaskEntry { rec: crate::state::TaskRecord { path: path.clone(), branch: "DEV-7".into(), title: "DEV-7".into(), ..Default::default() }, live: super::TaskLive { busy: Some("creating…".into()), ..Default::default() }, ..Default::default() });
        w.drop_unmade(&path);
    });
    assert_eq!(rows(cx), [("DEV-7 paused".to_string(), false)]);
    let _ = std::fs::remove_dir_all(&dir);
}
