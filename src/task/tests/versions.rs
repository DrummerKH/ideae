use super::{TabKind, TaskView};
use crate::state::{ProjectState, State};
use crate::workspace::Workspace;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

/// File history: the file's versions alone, each with its diff of that file;
/// read again after a commit; Show commit opens the whole of it in History.
#[gpui_kit::test]
fn a_file_s_history_is_a_tab_of_its_versions(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("file-history");
    crate::testing::new_repo(&dir, "echo one > f.txt; echo x > g.txt; git add .; git commit -qm base; echo two >> f.txt; echo y >> g.txt; git commit -qam both; echo z >> g.txt; git commit -qam other");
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
        crate::keymap::bind_all(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(700.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
    cx.run_until_parked();
    let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
    let wait = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&mut TestAppContext) -> bool| {
        for _ in 0..1000 {
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx)).unwrap();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
        }
        panic!("waited in vain for {what}");
    };
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| t.open_file(repo.join("f.txt"), 0, window, cx));
    })
    .unwrap();
    wait(cx, "the file in the editor", &|cx| task.read_with(cx, |t, _| t.focused_ix().is_some_and(|ix| matches!(t.tabs[ix].kind, TabKind::File(_)))));
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.open_file_history(window, cx))).unwrap();
    let view = task.read_with(cx, |t, _| match &t.tabs[t.focused_ix().unwrap()].kind {
        TabKind::Versions(view) => view.clone(),
        _ => panic!("its history in front"),
    });
    let subjects = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.rows.iter().map(|c| c.subject.clone()).collect::<Vec<_>>());
    let shown = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.diff.read(cx).files().iter().map(|f| f.path().to_string()).collect::<Vec<_>>());
    wait(cx, "its versions", &|cx| subjects(cx) == ["both", "base"]);
    wait(cx, "its diff alone", &|cx| shown(cx) == ["f.txt"]);
    cx.update_window(handle.into(), |_, window, cx| window.click(("version", 1usize), cx)).unwrap();
    wait(cx, "the first version", &|cx| view.read_with(cx, |v, _| v.selected == Some(1)));

    // Changed on the disk, then committed: the version read stays the one shown.
    crate::testing::sh(&repo, "echo three >> f.txt");
    task.read_with(cx, |t, _| { let _ = t.refresh_tx.try_send(()); });
    wait(cx, "what is not committed", &|cx| subjects(cx) == ["Not committed", "both", "base"]);
    assert_eq!(view.read_with(cx, |v, _| v.selected), Some(2));
    crate::testing::sh(&repo, "git commit -qam third");
    task.read_with(cx, |t, _| { let _ = t.refresh_tx.try_send(()); });
    wait(cx, "the new commit", &|cx| subjects(cx) == ["third", "both", "base"]);

    // Shift: from the one chosen to the one clicked, summed up; a commit made meanwhile keeps them.
    let press = |cx: &mut TestAppContext, ix: usize, modifiers: gpui_kit::Modifiers| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let position = window.find(("version", ix)).bounds().center();
            let (button, click_count) = (gpui_kit::MouseButton::Left, 1);
            window.dispatch_event(gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent { button, position, modifiers, click_count, first_mouse: false }), cx);
            window.dispatch_event(gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent { button, position, modifiers, click_count }), cx);
        })
        .unwrap();
    };
    let span = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.selected, v.span.map(|s| (s.at, s.together))));
    let added = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.diff.read(cx).files().iter().map(|f| f.additions()).sum::<usize>());
    press(cx, 0, gpui_kit::Modifiers::default());
    press(cx, 2, gpui_kit::Modifiers::shift());
    assert_eq!(span(cx), (Some(0), Some((2, true))));
    wait(cx, "all three together", &|cx| added(cx) == 3);
    let secondary = cx.update(|cx| gpui_kit::Modifiers::secondary_key(cx));
    press(cx, 2, secondary);
    assert_eq!(span(cx), (Some(0), Some((2, false))));
    wait(cx, "the two compared", &|cx| added(cx) == 2);
    crate::testing::sh(&repo, "echo four >> f.txt; git commit -qam fourth");
    task.read_with(cx, |t, _| { let _ = t.refresh_tx.try_send(()); });
    wait(cx, "a commit more", &|cx| subjects(cx).len() == 4);
    assert_eq!(span(cx), (Some(1), Some((3, false))), "the same two");
    press(cx, 2, gpui_kit::Modifiers::default());
    assert_eq!(span(cx), (Some(2), None), "a click: that one alone");
    wait(cx, "its diff again", &|cx| added(cx) == 1);
    cx.update_window(handle.into(), |_, window, cx| window.click("version-commit", cx)).unwrap();
    let history = task.read_with(cx, |t, _| t.history.clone());
    wait(cx, "the whole commit in History", &|cx| history.read_with(cx, |h, cx| h.diff.read(cx).files().len() == 2));
    assert!(task.read_with(cx, |t, _| matches!(t.tabs[t.focused_ix().unwrap()].kind, TabKind::History)));

    // Asked for a commit the list has not, and the list read first: not its newest in place of the one asked for.
    let all = history.read_with(cx, |h, _| h.commits.to_vec());
    let both = all.iter().find(|c| c.subject == "both").unwrap().hash.clone();
    let subject = |cx: &mut TestAppContext| history.read_with(cx, |h, _| h.selected.map(|ix| h.commits[ix].subject.clone()));
    for listed in [all.clone(), all[..1].to_vec()] {
        history.update(cx, |h, cx| {
            // As before it was ever drawn.
            h.selected = None;
            h.show_commits(Vec::new(), cx);
            assert!(h.commits.is_empty());
            h.select_hash(&both, cx);
            h.show_commits(listed, cx);
        });
        wait(cx, "the commit asked for", &|cx| subject(cx).is_some());
        assert_eq!(subject(cx).as_deref(), Some("both"));
    }

    // Asked again: the same tab.
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.show_file_history("f.txt".into(), window, cx))).unwrap();
    assert_eq!(task.read_with(cx, |t, _| t.tabs.iter().filter(|t| matches!(t.kind, TabKind::Versions(_))).count()), 1);

    // A file git ignores: in none of the diffs, yet followed.
    crate::testing::sh(&repo, "echo secret.txt >> .git/info/exclude; echo a > secret.txt");
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.show_file_history("secret.txt".into(), window, cx))).unwrap();
    let secret = task.read_with(cx, |t, _| match &t.tabs[t.focused_ix().unwrap()].kind {
        TabKind::Versions(view) => view.clone(),
        _ => panic!("its history in front"),
    });
    let added = |cx: &mut TestAppContext| secret.read_with(cx, |v, cx| v.diff.read(cx).files().iter().map(|f| f.additions()).sum::<usize>());
    wait(cx, "all of it, not committed", &|cx| added(cx) == 1);
    crate::testing::sh(&repo, "echo b >> secret.txt");
    task.read_with(cx, |t, _| { let _ = t.refresh_tx.try_send(()); });
    wait(cx, "its new line", &|cx| added(cx) == 2);

    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}
