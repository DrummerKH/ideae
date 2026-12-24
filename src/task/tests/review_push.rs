use super::TaskView;
use crate::state::{ProjectState, State};
use crate::workspace::Workspace;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

/// A push from a review asks first: the branch is a colleague's.
/// Cancel pushes nothing.
#[gpui_kit::test]
fn a_push_from_a_review_asks_first(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("review-push");
    let sh = |script: &str| crate::testing::sh(&dir, script);
    sh("git init -q --bare -b main remote.git
            git clone -q remote.git repo 2>/dev/null; cd repo; git config user.email t@t; git config user.name t
            echo one > f.txt; git add f.txt; git commit -qm base; git push -q origin main 2>/dev/null; echo two >> f.txt; git commit -qam mine");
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
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    let origin_main = || String::from_utf8(std::process::Command::new("git").args(["rev-parse", "main"]).current_dir(dir.join("remote.git")).output().unwrap().stdout).unwrap();
    let before = origin_main();
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| {
            t.review = true;
            t.push(window, cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("review-push").is_some(), "asked first");
        window.click("review-push-cancel", cx);
        window.render_frame(cx);
        assert!(window.try_find("review-push").is_none());
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(origin_main(), before, "nothing pushed");
    assert!(task.read_with(cx, |t, _| t.job.busy.is_none()));
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}
/// A discard's Undo lasts until the next git job, whatever it is: after a
/// rebase what it kept may no longer be what the tree had.
#[gpui_kit::test]
fn a_rebase_ends_a_discard_s_undo(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("discard-undo");
    crate::testing::new_repo(&dir, "echo one > f.txt; git add f.txt; git commit -qm base; echo two >> f.txt");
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
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    // The jobs run on threads of their own: waited for, not parked on.
    let done = |cx: &mut TestAppContext| {
        for _ in 0..200 {
            cx.run_until_parked();
            if task.read_with(cx, |t, _| t.job.busy.is_none()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("the git job never ended");
    };
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.confirm_discard("f.txt".into(), window, cx))).unwrap();
    done(cx);
    assert_eq!(std::fs::read_to_string(repo.join("f.txt")).unwrap(), "one\n");
    assert!(task.read_with(cx, |t, _| t.job.discard_undo.is_some()), "Undo offered");
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.rebase_onto_base("main".into(), window, cx))).unwrap();
    done(cx);
    assert!(task.read_with(cx, |t, _| t.job.discard_undo.is_none()), "no Undo after the rebase");
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A review comment is added from the keyboard: Enter is a new line in it,
/// Ctrl+Enter (Cmd+Enter on macOS, Ctrl+Enter there too) adds it.
#[gpui_kit::test]
fn a_review_comment_is_added_from_the_keyboard(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = std::env::temp_dir().join(format!("ideae-review-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("repo")).unwrap();
    let script = "git init -q -b main; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base";
    assert!(std::process::Command::new("sh").arg("-ec").arg(script).current_dir(dir.join("repo")).status().unwrap().success());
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
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    let changes = task.read_with(cx, |t, _| t.changes.clone());
    let ask = |cx: &mut TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            changes.update(cx, |c, cx| {
                let note = crate::state::ReviewNote { location: "f.txt:1".into(), path: "f.txt".into(), line: 1, ..Default::default() };
                c.ask_comment(note, window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    let open = |cx: &mut TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find("review-add").is_some()
        })
        .unwrap()
    };
    let said = |cx: &mut TestAppContext| changes.read_with(cx, |c, _| c.review.iter().map(|n| n.text.clone()).collect::<Vec<_>>());

    ask(cx);
    cx.simulate_input(handle.into(), "one");
    cx.simulate_keystrokes(handle.into(), "enter");
    cx.simulate_input(handle.into(), "two");
    assert!(open(cx), "Enter is a new line");
    cx.simulate_keystrokes(handle.into(), "secondary-enter");
    cx.run_until_parked();
    assert_eq!(said(cx), vec!["one\ntwo".to_string()]);
    assert!(!open(cx), "added and closed");

    if cfg!(target_os = "macos") {
        ask(cx);
        cx.simulate_input(handle.into(), "three");
        cx.simulate_keystrokes(handle.into(), "ctrl-enter");
        cx.run_until_parked();
        assert_eq!(said(cx).len(), 2, "Ctrl+Enter adds it on macOS too");
        assert!(!open(cx));
    }

    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Above a hunk, lines its patch does not have: asked for, the whole file
/// is read and as many of them shown as Settings say (ten here), the rest
/// folded to open further, its colours back; past its last change, the
/// lines below asked for the same way. A gap tells where the code after
/// it is: the class and the method holding it.
#[gpui_kit::test]
fn more_lines_above_a_change_are_shown_when_asked(cx: &mut TestAppContext) {
    use gpui_kit::component::diff::{DiffEvent, MoreContext};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    crate::grammars::register();
    let dir = crate::testing::fresh("more-context");
    crate::testing::new_repo(&dir, "for i in $(seq 1 100); do echo line $i; done > f.txt; cp f.txt g.txt; git add f.txt g.txt; git commit -qm base
            sed -i.bak -e 's/^line 10$/line ten/' -e 's/^line 80$/line eighty/' f.txt; rm f.txt.bak
            sed -i.bak -e 's/^line 80$/line eighty/' g.txt; rm g.txt.bak
            printf '<?php\\nclass Shop\\n{\\n    public function one(): void\\n    {\\n        $a = 1;\\n    }\\n\\n    public function two(): void\\n    {\\n        $b = 1;\\n        $c = 1;\\n    }\\n}\\n' > a.php");
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    // Ten lines an arrow, as Settings may say.
    let settings = crate::state::Settings { diff_expand_lines: 10, ..Default::default() };
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], settings, ..Default::default() };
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
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| {
            t.show_tab(|k| matches!(k, super::TabKind::Changes), window, cx);
            let _ = t.refresh_tx.try_send(());
        })
    })
    .unwrap();
    let wait = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&mut TestAppContext) -> bool| {
        for _ in 0..1000 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
        }
        panic!("waited in vain for {what}");
    };
    let diff = task.read_with(cx, |t, cx| t.changes.read(cx).diff.clone());
    let rows = |cx: &mut TestAppContext| diff.read_with(cx, |d, _| d.shown_code_rows("f.txt"));
    wait(cx, "the two changes", &|cx| rows(cx) > 0);
    let before = rows(cx);
    let f = |cx: &mut TestAppContext| diff.read_with(cx, |d, _| d.files().iter().position(|file| file.path().as_ref() == "f.txt")).expect("f.txt shown");
    let at = f(cx);
    assert_eq!(diff.read_with(cx, |d, _| d.files()[at].hunks_len()), 2, "two hunks, sixty lines apart");
    assert!(diff.read_with(cx, |d, _| d.offers_more_below("f.txt")), "lines 84 to 100 below the last change, asked for there");
    // Above the second change (its hunk begins at line 77): ten more.
    diff.update(cx, |_, cx| cx.emit(DiffEvent::MoreContext { path: "f.txt".into(), line: 77, how: MoreContext::Up }));
    wait(cx, "ten more lines", &|cx| rows(cx) > before);
    assert_eq!(rows(cx), before + 10);
    let at = f(cx);
    assert_eq!(diff.read_with(cx, |d, _| d.files()[at].hunks_len()), 1, "the whole file, folded");
    assert!(!diff.read_with(cx, |d, _| d.offers_more_below("f.txt")), "all of it read: its folds open below");
    wait(cx, "its colours again", &|cx| diff.read_with(cx, |d, _| d.is_presented("f.txt")));
    // Below the last change of g.txt (its hunk ends at line 83): the
    // first ten of the lines past it.
    let rows_of = |cx: &mut TestAppContext| diff.read_with(cx, |d, _| d.shown_code_rows("g.txt"));
    assert!(diff.read_with(cx, |d, _| d.offers_more_below("g.txt")));
    let shown = rows_of(cx);
    diff.update(cx, |_, cx| cx.emit(DiffEvent::MoreContext { path: "g.txt".into(), line: 84, how: MoreContext::Down }));
    wait(cx, "ten lines below", &|cx| rows_of(cx) > shown);
    assert_eq!(rows_of(cx), shown + 10);
    assert!(!diff.read_with(cx, |d, _| d.offers_more_below("g.txt")));
    // Where the code is: `$c = 1;`, line 12 of a.php, is in Shop's two().
    wait(cx, "a.php's declarations", &|cx| diff.read_with(cx, |d, _| d.breadcrumb("a.php", 12)).is_some());
    assert_eq!(diff.read_with(cx, |d, _| d.breadcrumb("a.php", 12)).as_deref(), Some("Shop > two()"));
    assert_eq!(diff.read_with(cx, |d, _| d.breadcrumb("a.php", 6)).as_deref(), Some("Shop > one()"));
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Show in Files from a changed file's menu: the Files panel takes the Changes panel's half, the Tabs panel
/// under it staying, and holds it.
#[gpui_kit::test]
fn show_in_files_brings_the_files_panel(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("show-in-files");
    crate::testing::new_repo(&dir, "mkdir -p src .ideae/in; echo k > .ideae/in/kept; echo /.ideae/ >> .git/info/exclude; echo a > src/a.txt; git add .; git commit -qm base; echo aa >> src/a.txt");
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    crate::state::set_settings(crate::state::Settings { notifications: false, pr_status: false, tabs_in_side: true, ..Default::default() });
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1700.), px(1000.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    cx.update(|cx| cx.set_global(super::SideLayout { below: super::SideLayout::with_tabs(1 << super::RightPane::Structure as u8 | 1 << super::RightPane::Run as u8, true), split: None }));
    task.update(cx, |t, cx| {
        t.open_panel(super::RightPane::Changes, cx);
        t.tabs_to_side(cx);
    });
    cx.run_until_parked();
    assert_eq!(task.read_with(cx, |t, _| t.side), [Some(super::RightPane::Changes), Some(super::RightPane::Tabs)]);
    task.update(cx, |t, cx| t.show_in_files(&repo.join("src/a.txt"), cx));
    for _ in 0..20 {
        cx.update_window(handle.into(), |_, window, _| window.refresh()).unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(std::time::Duration::from_millis(50));
    }
    assert_eq!(task.read_with(cx, |t, _| t.side), [Some(super::RightPane::Files), Some(super::RightPane::Tabs)], "Files in the Changes panel's place");
    // One in `.ideae/`, ignored: its folders are read first, then it is chosen.
    let wait = |cx: &mut TestAppContext, done: &dyn Fn(&TaskView, &App) -> bool| {
        for _ in 0..200 {
            cx.update_window(handle.into(), |_, window, _| window.refresh()).unwrap();
            cx.run_until_parked();
            if task.read_with(cx, |t, cx| done(t, cx)) {
                return true;
            }
            cx.executor().advance_clock(std::time::Duration::from_millis(50));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    };
    assert!(wait(cx, &|t, _| t.in_ignored(".ideae/")), "git names the ignored folder");
    for name in ["one.txt", "two.txt"] {
        // The second is new in a folder already read.
        std::fs::write(repo.join(".ideae/in").join(name), "x").unwrap();
        task.update(cx, |t, cx| t.show_in_files(&repo.join(".ideae/in").join(name), cx));
        let id = format!(".ideae/in/{name}");
        assert!(wait(cx, &|t, cx| t.tree.read(cx).selected_item().is_some_and(|item| item.id.as_ref() == id)), "{id} chosen in the tree");
    }
    // A link's menu: a file printed with its line, a folder, nothing by that name; a second one takes the first's place.
    let find = |cx: &mut TestAppContext, target: &str| {
        let found = std::rc::Rc::new(std::cell::RefCell::new(None));
        let told = found.clone();
        task.update(cx, |t, cx| {
            let search = t.find_path(target, None, cx);
            cx.spawn(async move |_, _| *told.borrow_mut() = Some(search.await)).detach();
        });
        assert!(wait(cx, &|_, _| found.borrow().is_some()), "{target} looked for");
        found.take().unwrap()
    };
    assert_eq!(find(cx, ".ideae/in/one.txt:3"), Some((repo.join(".ideae/in/one.txt"), false)));
    assert_eq!(find(cx, ".ideae/in/"), Some((repo.join(".ideae/in/"), true)));
    assert_eq!(find(cx, "a.txt:1"), Some((repo.join("src/a.txt"), false)), "the end of a project file's path");
    assert_eq!(find(cx, ".ideae/in/none.txt"), None);
    for target in [".ideae/in/one.txt:3", ".ideae/in/none.txt"] {
        cx.update_window(handle.into(), |_, window, cx| {
            task.update(cx, |t, cx| t.link_menu(super::link_menu::Linked::Path { target: target.into(), cwd: None }, gpui_kit::point(px(300.), px(300.)), window, cx))
        })
        .unwrap();
        assert!(wait(cx, &|t, _| t.link_menu.is_some()), "a menu for {target}");
    }
    cx.update_window(handle.into(), |_, window, cx| window.dispatch_keystroke(gpui_kit::Keystroke::parse("escape").unwrap(), cx)).unwrap();
    assert!(wait(cx, &|t, _| t.link_menu.is_none() && t.link_menu_before.is_none()), "Escape closes it");
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file marked viewed in Changes: folded, and its mark on the
/// scrollbar of the accent's color; unmarked, as the others again. All
/// marked at once and unmarked at once.
#[gpui_kit::test]
fn a_viewed_file_s_mark_is_of_its_own_color(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("viewed-marks");
    crate::testing::new_repo(&dir, "echo a > a.txt; echo b > b.txt; git add .; git commit -qm base; echo aa >> a.txt; echo bb >> b.txt");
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
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| {
            t.show_tab(|k| matches!(k, super::TabKind::Changes), window, cx);
            let _ = t.refresh_tx.try_send(());
        })
    })
    .unwrap();
    let diff = task.read_with(cx, |t, cx| t.changes.read(cx).diff.clone());
    let marks = |cx: &mut TestAppContext| diff.read_with(cx, |d, _| d.file_marks().into_iter().map(|mark| (mark.folded, mark.marked)).collect::<Vec<_>>());
    for _ in 0..1000 {
        cx.run_until_parked();
        if marks(cx).len() == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.executor().advance_clock(std::time::Duration::from_millis(10));
    }
    assert_eq!(marks(cx), [(false, false), (false, false)], "two files, neither viewed");
    task.update(cx, |t, cx| t.toggle_viewed("a.txt", cx));
    cx.run_until_parked();
    assert_eq!(marks(cx), [(true, true), (false, false)], "a.txt viewed: folded and marked");
    task.update(cx, |t, cx| t.toggle_viewed("a.txt", cx));
    cx.run_until_parked();
    assert_eq!(marks(cx), [(false, false), (false, false)], "not viewed any more");
    // Mark all viewed, then Unmark all viewed.
    task.update(cx, |t, cx| t.toggle_viewed("b.txt", cx));
    task.update(cx, |t, cx| t.set_all_viewed(super::DiffScope::Uncommitted, true, cx));
    cx.run_until_parked();
    assert_eq!(marks(cx), [(true, true), (true, true)], "all viewed and folded");
    assert!(diff.read_with(cx, |d, _| d.all_marked()), "the button offers to unmark");
    task.update(cx, |t, cx| t.set_all_viewed(super::DiffScope::Uncommitted, false, cx));
    cx.run_until_parked();
    assert_eq!(marks(cx), [(false, false), (false, false)], "none viewed, each open");
    assert!(task.read_with(cx, |t, _| t.seen.viewed.is_empty()), "no mark kept");
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A terminal's `file://` link: a file opens in the editor at the line
/// the link tells; a folder's is not the editor's.
#[gpui_kit::test]
fn a_file_link_opens_in_the_editor(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("file-link");
    crate::testing::new_repo(&dir, "mkdir -p 'тесты'; printf 'a\nb\nc\nd\n' > 'тесты/My Test.php'; git add .; git commit -qm base");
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
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    let files = |cx: &mut TestAppContext| task.read_with(cx, |t, cx| t.tabs.iter().filter_map(|tab| match &tab.kind {
        super::TabKind::File(f) => Some((f.read(cx).path.clone(), f.read(cx).editor.read(cx).cursor_position().line)),
        _ => None,
    }).collect::<Vec<_>>());
    let folder = format!("file://{}/%D1%82%D0%B5%D1%81%D1%82%D1%8B/", repo.display());
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.open_file_url(&folder, window, cx))).unwrap();
    cx.run_until_parked();
    assert!(files(cx).is_empty(), "a folder is not opened in the editor");
    let file = format!("{folder}My%20Test.php#L3");
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.open_file_url(&file, window, cx))).unwrap();
    for _ in 0..500 {
        cx.run_until_parked();
        if !files(cx).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(files(cx), [(repo.join("тесты/My Test.php"), 2)], "opened at its third line");
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A review opened starts the language server of what it changed before any file is opened, once git has
/// been read; another task, or a review asleep, starts none. Passes without running where there is no
/// rust-analyzer.
#[gpui_kit::test]
#[ignore]
fn a_review_s_language_servers_start_before_a_file(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("warm");
    crate::testing::new_repo(&dir, "mkdir src
            printf '[package]\\nname = \"demo\"\\nversion = \"0.1.0\"\\nedition = \"2021\"\\n' > Cargo.toml
            printf 'pub fn answer() -> u32 {\\n    42\\n}\\n' > src/lib.rs; printf 'notes\\n' > README.md; git add .; git commit -qm base
            printf 'pub fn ask() -> u32 {\\n    answer()\\n}\\n' >> src/lib.rs; printf 'more\\n' >> README.md");
    let repo = dir.join("repo").canonicalize().unwrap();
    if crate::lsp::server_for(&repo.join("src/lib.rs")).is_err() {
        eprintln!("no rust-analyzer here: skipped");
        return;
    }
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
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while task.read_with(cx, |t, _| t.files_tree.tree_files.is_empty() || t.light.is_some()) {
        assert!(std::time::Instant::now() < until, "git not read in 60 s");
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for _ in 0..50 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!task.read_with(cx, |t, _| t.has_language_servers()), "not a review, none started");
    task.update(cx, |t, cx| {
        t.review = true;
        t.warm_language_servers(cx);
    });
    while !task.read_with(cx, |t, _| t.has_language_servers()) {
        assert!(std::time::Instant::now() < until, "no server started in 60 s");
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let files = task.read_with(cx, |t, _| t.tabs.iter().filter(|tab| matches!(tab.kind, super::TabKind::File(_))).count());
    assert_eq!(files, 0, "started with no file open");
    task.update(cx, |t, cx| {
        t.put_language_servers_to_sleep(cx);
        t.warm_language_servers(cx);
    });
    for _ in 0..50 {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!task.read_with(cx, |t, _| t.has_language_servers()), "asleep, none started");
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent's change shown from Changes on the branch: Changes turns to
/// what is not committed, as the task, which it cannot read meanwhile.
#[gpui_kit::test]
fn an_agent_s_change_is_shown_from_the_branch_s_diff(cx: &mut TestAppContext) {
    use super::DiffScope;
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("change-from-branch");
    crate::testing::new_repo(&dir, "echo one > f.txt; git add f.txt; git commit -qm base; echo two >> f.txt");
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
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| {
            t.show_tab(|k| matches!(k, super::TabKind::Changes), window, cx);
            let _ = t.refresh_tx.try_send(());
        })
    })
    .unwrap();
    for _ in 0..1000 {
        cx.run_until_parked();
        if task.read_with(cx, |t, _| t.changed_paths.contains("f.txt")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.executor().advance_clock(std::time::Duration::from_millis(10));
    }
    let changes = task.read_with(cx, |t, _| t.changes.clone());
    cx.update_window(handle.into(), |_, _, cx| task.update(cx, |t, cx| t.turn_changes_to(DiffScope::Branch, cx))).unwrap();
    assert!(changes.read_with(cx, |c, _| c.scope == DiffScope::Branch));
    let file = repo.join("f.txt").display().to_string();
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.review_change(&file, 2, window, cx))).unwrap();
    cx.run_until_parked();
    assert!(changes.read_with(cx, |c, _| c.scope == DiffScope::Uncommitted), "turned to what is not committed");
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A review marked read: what the branch gets after is Since review in
/// Changes, that and nothing of before.
#[gpui_kit::test]
fn what_came_since_a_review_is_shown_apart(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("since-review");
    let sh = |script: &str| crate::testing::sh(&dir, script);
    crate::testing::new_repo(&dir, "echo one > f.txt; git add f.txt; git commit -qm base; echo two >> f.txt; git commit -qam theirs");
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
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| {
            t.set_as_review(true, cx);
            t.show_tab(|k| matches!(k, super::TabKind::Changes), window, cx);
        })
    })
    .unwrap();
    let wait = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&mut TestAppContext) -> bool| {
        for _ in 0..1000 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
        }
        panic!("waited in vain for {what}");
    };
    let changes = task.read_with(cx, |t, _| t.changes.clone());
    wait(cx, "Mark reviewed offered", &|cx| changes.read_with(cx, |c, _| c.review_task));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("scope-since").is_none(), "never marked: no Since review");
        window.click("mark-reviewed", cx);
    })
    .unwrap();
    let head = |sh_dir: &std::path::Path| String::from_utf8(std::process::Command::new("git").args(["rev-parse", "HEAD"]).current_dir(sh_dir).output().unwrap().stdout).unwrap().trim().to_string();
    let read_to = head(&repo);
    wait(cx, "marked", &|cx| task.read_with(cx, |t, _| t.diffs.read_to.as_deref() == Some(read_to.as_str())));
    sh("cd repo; echo new > new.txt; git add new.txt; git commit -qm more");
    task.read_with(cx, |t, _| { let _ = t.refresh_tx.try_send(()); });
    wait(cx, "what came since", &|cx| task.read_with(cx, |t, _| t.diffs.since.files.len() == 1));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("scope-since", cx);
        window.render_frame(cx);
    })
    .unwrap();
    let shown: Vec<String> = changes.read_with(cx, |c, cx| c.diff.read(cx).files().iter().map(|f| f.path().to_string()).collect());
    assert_eq!(shown, ["new.txt"], "what came since, not f.txt of before");
    assert!(changes.read_with(cx, |c, _| c.scope == super::DiffScope::Since));
    // No review any more: neither Mark reviewed nor Since review, Changes out of it.
    task.update(cx, |t, cx| t.set_as_review(false, cx));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("scope-since").is_none() && window.try_find("mark-reviewed").is_none());
    })
    .unwrap();
    assert!(changes.read_with(cx, |c, _| c.scope != super::DiffScope::Since));
    // A review again: its mark is there still.
    task.update(cx, |t, cx| t.set_as_review(true, cx));
    wait(cx, "Since review back", &|cx| changes.read_with(cx, |c, _| c.read_to.is_some()));
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A review's first look: Changes on its branch, a tab behind the
/// agent's or in the column beside it, the agent in front.
#[gpui_kit::test]
fn a_review_opens_with_its_changes(cx: &mut TestAppContext) {
    use crate::task::{TabKind, changes::DiffScope, panes::Pane};
    use gpui_kit::{Context, Window};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("review-look");
    crate::testing::new_repo(&dir, "echo one > f.txt; git add f.txt; git commit -qm base");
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
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    let act = |cx: &mut TestAppContext, f: &dyn Fn(&mut TaskView, &mut Window, &mut Context<TaskView>)| {
        cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| f(t, window, cx))).unwrap();
        cx.run_until_parked();
    };
    // Where Changes is, and whether the tab in front is it.
    let look = |cx: &mut TestAppContext| {
        task.read_with(cx, |t, cx| {
            let changes = t.tabs.iter().find(|tab| matches!(tab.kind, TabKind::Changes)).map(|tab| tab.pane);
            let front = t.focused_ix().is_some_and(|ix| matches!(t.tabs[ix].kind, TabKind::Changes));
            (changes, front, t.changes.read(cx).scope == DiffScope::Branch)
        })
    };
    let first = task.read_with(cx, |t, _| t.tabs[0].pane);
    act(cx, &|t, window, cx| t.lay_out_review(false, window, cx));
    assert_eq!(look(cx), (Some(first), false, true), "a tab behind the agent's, on the branch");
    act(cx, &|t, window, cx| t.lay_out_review(true, window, cx));
    assert_eq!(look(cx), (Some(Pane { right: true, below: false }), false, true), "in the column beside, the agent in front");
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Air draws Changes' toolbar as its tab's head while the task draws itself: what the toolbar
/// shows of the task (its plan's steps, its commits, its request) is told by the task, not read
/// from it then, which would end the app.
#[gpui_kit::test]
fn air_draws_the_changes_tab_in_front(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("air-changes");
    let made = std::process::Command::new("bash")
        .arg("-ec")
        .arg("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base; echo two >> f.txt")
        .current_dir(&dir)
        .status()
        .unwrap()
        .success();
    assert!(made);
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    crate::state::set_settings(crate::state::Settings { style: "air".into(), notifications: false, pr_status: false, ..Default::default() });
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
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| t.show_tab(|k| matches!(k, super::TabKind::Changes), window, cx));
        window.render_frame(cx);
        assert!(window.try_find("scope-step").is_some() && window.try_find("scope-commit").is_some(), "the toolbar drawn as the tab's head");
    })
    .unwrap();
    crate::state::set_settings(crate::state::Settings::default());
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scope turned to (Since review here) has its files' keys too: more of
/// a file opens there at once, not only once its diff changed again, which
/// a review's seldom does.
#[gpui_kit::test]
fn more_lines_open_in_a_scope_turned_to(cx: &mut TestAppContext) {
    use gpui_kit::component::diff::{DiffEvent, MoreContext};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("since-more");
    let sh = |script: &str| crate::testing::sh(&dir, script);
    crate::testing::new_repo(&dir, "for i in $(seq 1 100); do echo line $i; done > f.txt; git add f.txt; git commit -qm base; echo more >> f.txt; git commit -qam theirs");
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let settings = crate::state::Settings { diff_expand_lines: 10, ..Default::default() };
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], settings, ..Default::default() };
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
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| {
            t.set_as_review(true, cx);
            t.show_tab(|k| matches!(k, super::TabKind::Changes), window, cx);
        })
    })
    .unwrap();
    let wait = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&mut TestAppContext) -> bool| {
        for _ in 0..1000 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
        }
        panic!("waited in vain for {what}");
    };
    let changes = task.read_with(cx, |t, _| t.changes.clone());
    wait(cx, "Mark reviewed offered", &|cx| changes.read_with(cx, |c, _| c.review_task));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("mark-reviewed", cx);
    })
    .unwrap();
    wait(cx, "marked", &|cx| task.read_with(cx, |t, _| t.diffs.read_to.is_some()));
    sh("cd repo; sed -i.bak -e 's/^line 10$/line ten/' -e 's/^line 80$/line eighty/' f.txt; rm f.txt.bak; git commit -qam later");
    task.read_with(cx, |t, _| { let _ = t.refresh_tx.try_send(()); });
    wait(cx, "what came since", &|cx| task.read_with(cx, |t, _| t.diffs.since.files.len() == 1));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("scope-since", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(changes.read_with(cx, |c, _| c.scope == super::DiffScope::Since));
    let diff = changes.read_with(cx, |c, _| c.diff.clone());
    let rows = |cx: &mut TestAppContext| diff.read_with(cx, |d, _| d.shown_code_rows("f.txt"));
    wait(cx, "the two changes", &|cx| rows(cx) > 0);
    let before = rows(cx);
    // Above the second change (its hunk begins at line 77): ten more.
    diff.update(cx, |_, cx| cx.emit(DiffEvent::MoreContext { path: "f.txt".into(), line: 77, how: MoreContext::Up }));
    wait(cx, "ten more lines", &|cx| rows(cx) > before);
    assert_eq!(rows(cx), before + 10);
    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}
