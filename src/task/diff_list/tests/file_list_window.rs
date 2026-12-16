use super::super::{TabKind, TaskView};
use super::{FILE_ROW, FOLLOWED};
use crate::state::{ProjectState, State};
use crate::workspace::Workspace;
use gpui_kit::component::diff::{DiffLineRange, DiffSide};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

/// Sixty changed files, more than the list shows: going to one far down
/// the diff brings its row into the list's middle third (as far as the
/// list scrolls); the file lit is the cursor's while it is in view; a
/// click on a row goes to its file, lit, and leaves the list where it is.
#[gpui_kit::test]
fn the_file_list_follows_the_file_read(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("file-list-follows");
    crate::testing::new_repo(&dir, "for i in $(seq -w 0 59); do echo one > f$i.txt; done; git add .; git commit -qm base
            for i in $(seq -w 0 59); do echo two >> f$i.txt; done");
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    crate::state::set_settings(crate::state::Settings { notifications: false, pr_status: false, diff_files: true, changes_flat: true, ..Default::default() });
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
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.show_tab(|k| matches!(k, TabKind::Changes), window, cx))).unwrap();
    let diff = task.read_with(cx, |t, cx| t.changes.read(cx).diff.clone());
    for _ in 0..1000 {
        cx.run_until_parked();
        if diff.read_with(cx, |d, _| d.files().len()) == 60 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.executor().advance_clock(std::time::Duration::from_millis(10));
    }
    assert_eq!(diff.read_with(cx, |d, _| d.files().len()), 60, "the changes read");
    // Each file's start on the scrollbar, in order, the first at the top; a folded one marked so.
    let marks = diff.read_with(cx, |d, _| d.file_marks());
    assert_eq!(marks.len(), 60);
    assert!(marks[0].start == 0. && marks.windows(2).all(|w| w[0].start < w[1].start && w[0].end == w[1].start && w[1].start < 1.), "{marks:?}");
    assert_eq!(marks.last().map(|mark| mark.end), Some(1.), "the last ends with the rows");
    let second = diff.read_with(cx, |d, _| d.files()[1].path().clone());
    diff.update(cx, |d, cx| d.set_file_collapsed(&second, true, cx));
    assert!(diff.read_with(cx, |d, _| d.file_marks()[1].folded), "folded");
    assert!(diff.read_with(cx, |d, _| d.file_marks().iter().all(|mark| !mark.marked)), "none marked in a tab of its own");
    diff.update(cx, |d, cx| d.set_file_collapsed(&second, false, cx));
    let frames = |cx: &mut TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap()
    };
    frames(cx);
    // Where a row is in the list's view, and how tall that is.
    let place = |row: usize| {
        FOLLOWED.with_borrow(|all| {
            let (_, f) = all.iter().find(|((id, _), _)| *id == "changes-file-list").expect("the list's scroll");
            let base = f.list.0.borrow().base_handle.clone();
            (row as f32 * FILE_ROW + f32::from(base.offset().y), f32::from(base.bounds().size.height))
        })
    };
    let (_, view) = place(0);
    assert!(view > 0. && view < 60. * FILE_ROW, "a list longer than its view: {view}");

    // Far enough from the end for the list to scroll that far.
    diff.update(cx, |d, cx| d.scroll_to_file("f40.txt", cx));
    frames(cx);
    let (y, view) = place(40);
    assert!(y >= view / 3. - 0.5 && y + FILE_ROW <= view * 2. / 3. + 0.5, "f40 in the middle third: {y} of {view}");

    // A change of the next file but one moved to (J), the top still f40's: that file is the one lit.
    diff.update(cx, |d, cx| d.set_current_lines(Some(DiffLineRange::new("f42.txt", DiffSide::Modified, 2, 2)), cx));
    frames(cx);
    assert_eq!(diff.read_with(cx, |d, _| d.top_file()).as_deref(), Some("f40.txt"));
    assert_eq!(diff.read_with(cx, |d, _| d.file_at_hand()).as_deref(), Some("f42.txt"), "the cursor's file");
    assert_eq!(FOLLOWED.with_borrow(|all| all.values().find_map(|f| f.top.clone())).as_deref(), Some("f42.txt"), "lit in the list");

    // A row out of that third, still in view: clicked, the diff goes there, the list stays.
    let clicked = (0..60).find(|&r| place(r).0 > view * 2. / 3. && place(r).0 + FILE_ROW <= view).expect("a row low in the list");
    let before = place(0).0;
    cx.update_window(handle.into(), |_, window, cx| window.click(clicked, cx)).unwrap();
    frames(cx);
    assert_eq!(diff.read_with(cx, |d, _| d.file_at_hand()).as_deref(), Some(format!("f{clicked:02}.txt").as_str()), "the diff at the file clicked, lit");
    assert_eq!(place(0).0, before, "the list where it was");

    // Later the diff goes on (as a key or a scroll moves it): the list follows again.
    FOLLOWED.with_borrow_mut(|all| all.values_mut().for_each(|f| f.picked = None));
    diff.update(cx, |d, cx| d.scroll_to_file("f20.txt", cx));
    frames(cx);
    let (y, view) = place(20);
    assert!(y >= view / 3. - 0.5 && y + FILE_ROW <= view * 2. / 3. + 0.5, "f20 in the middle third: {y} of {view}");

    // The cursor's file scrolled out of view: the one at the top is lit again.
    diff.update(cx, |d, cx| d.set_current_lines(Some(DiffLineRange::new("f21.txt", DiffSide::Modified, 2, 2)), cx));
    frames(cx);
    assert_eq!(diff.read_with(cx, |d, _| d.file_at_hand()).as_deref(), Some("f21.txt"));
    diff.update(cx, |d, cx| d.scroll_by(px(2400.), cx));
    frames(cx);
    let (top, at_hand) = diff.read_with(cx, |d, _| (d.top_file(), d.file_at_hand()));
    assert!(top.as_deref() != Some("f21.txt") && at_hand == top, "{top:?} lit, not f21");

    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Tests in Changes and in lists of places, drawn in Classic and in Air: a test file (by the built-in rules and
/// the team's `[project] tests`) has its mark in the list beside the diff, in the Git panel and in its header;
/// with Tests apart its files come last under their heading, the diff in that order; translations apart after
/// them under theirs; a heading folded leaves its files out of both lists, not out of the diff; places in tests
/// are a section of their own, Find in files' under a title.
#[gpui_kit::test]
fn tests_are_marked_and_apart(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("tests-apart");
    crate::testing::new_repo(&dir, "mkdir -p src tests qa res/values-de; printf '[project]\\ntests = [\"qa/**\"]\\n' > .ideae.toml
            echo 'one Cart' > README.md; echo 'Cart' > src/Cart.php; echo 'Cart' > tests/CartTest.php; echo 'Cart' > qa/smoke.sh; echo 'Cart' > res/values-de/strings.xml
            git add .; git commit -qm base
            for f in README.md src/Cart.php tests/CartTest.php qa/smoke.sh res/values-de/strings.xml; do echo 'two Cart' >> $f; done");
    let repo = dir.join("repo").canonicalize().unwrap();
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    let settings = |style: &str, apart: bool| crate::state::Settings { notifications: false, pr_status: false, diff_files: true, changes_flat: false, changes_tests_apart: apart, style: style.into(), ..Default::default() };
    let both = |style: &str, folded: &[&str]| crate::state::Settings { changes_translations_apart: true, changes_folded_apart: folded.iter().map(|k| k.to_string()).collect(), ..settings(style, true) };
    crate::state::set_settings(settings("classic", false));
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
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.show_tab(|k| matches!(k, TabKind::Changes), window, cx))).unwrap();
    task.update(cx, |t, cx| t.open_panel(super::super::RightPane::Changes, cx));
    let diff = task.read_with(cx, |t, cx| t.changes.read(cx).diff.clone());
    let shown = |cx: &mut TestAppContext| diff.read_with(cx, |d, _| d.files().iter().map(|f| (f.path().to_string(), f.is_test())).collect::<Vec<_>>());
    let named = |files: &[(&str, bool)]| files.iter().map(|&(p, t)| (p.to_string(), t)).collect::<Vec<_>>();
    let tree = named(&[("qa/smoke.sh", true), ("res/values-de/strings.xml", false), ("src/Cart.php", false), ("tests/CartTest.php", true), ("README.md", false)]);
    for _ in 0..1000 {
        cx.run_until_parked();
        if shown(cx) == tree {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.executor().advance_clock(std::time::Duration::from_millis(10));
    }
    assert_eq!(shown(cx), tree, "the usual order, qa/ a test's by the team's file");
    let frames = |cx: &mut TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap()
    };
    let ys = |cx: &mut TestAppContext, scope: &'static str, id: &'static str| {
        cx.update_window(handle.into(), |_, window, _| window.within(scope).find_all(id).iter().map(|e| f32::from(e.bounds().origin.y)).collect::<Vec<_>>()).unwrap()
    };
    for style in ["classic", "air"] {
        crate::state::set_settings(settings(style, false));
        task.update(cx, |t, cx| t.reorder_diffs(cx));
        cx.run_until_parked();
        frames(cx);
        assert_eq!(shown(cx), tree, "{style}: Tests apart off");
        assert_eq!(ys(cx, "changes-file-list", "test-mark").len(), 2, "{style}: the two tests marked beside the diff");
        assert_eq!(ys(cx, "changed-files-list", "test-mark").len(), 2, "{style}: and in the Git panel");
        assert!(ys(cx, "changes-file-list", "tests-heading").is_empty(), "{style}: no heading while off");
        assert!(cx.update_window(handle.into(), |_, window, _| window.try_find("changes-view").is_some()).unwrap(), "{style}: Tests apart in the list's ⋯");
        let all = cx.update_window(handle.into(), |_, window, _| window.find_all("test-mark").len()).unwrap();
        assert_eq!(all, 6, "{style}: and in the diff's headers");

        crate::state::set_settings(settings(style, true));
        task.update(cx, |t, cx| t.reorder_diffs(cx));
        cx.run_until_parked();
        frames(cx);
        assert_eq!(shown(cx), named(&[("res/values-de/strings.xml", false), ("src/Cart.php", false), ("README.md", false), ("qa/smoke.sh", true), ("tests/CartTest.php", true)]), "{style}: the diff in the list's order");
        for scope in ["changes-file-list", "changed-files-list"] {
            let heading = ys(cx, scope, "tests-heading");
            let marks = ys(cx, scope, "test-mark");
            assert_eq!(heading.len(), 1, "{style}: {scope} has the heading");
            assert!(marks.len() == 2 && marks.iter().all(|&y| y > heading[0]), "{style}: {scope}'s tests under it: {marks:?} {heading:?}");
            let translation = ys(cx, scope, "translation-mark");
            assert!(translation.len() == 1 && translation[0] < heading[0], "{style}: {scope}'s translation marked, among the rest");
        }

        crate::state::set_settings(both(style, &[]));
        task.update(cx, |t, cx| t.reorder_diffs(cx));
        cx.run_until_parked();
        frames(cx);
        assert_eq!(shown(cx), named(&[("src/Cart.php", false), ("README.md", false), ("qa/smoke.sh", true), ("tests/CartTest.php", true), ("res/values-de/strings.xml", false)]), "{style}: translations after the tests");
        for scope in ["changes-file-list", "changed-files-list"] {
            let (tests, translations) = (ys(cx, scope, "tests-heading"), ys(cx, scope, "translations-heading"));
            let mark = ys(cx, scope, "translation-mark");
            assert!(tests.len() == 1 && translations.len() == 1 && tests[0] < translations[0], "{style}: {scope}: {tests:?} {translations:?}");
            assert!(mark.len() == 1 && mark[0] > translations[0], "{style}: {scope}'s translation under its heading");
        }

        // Folded: the files under a heading out of both lists, the heading and the diff as they were.
        crate::state::set_settings(both(style, &["tests"]));
        cx.update(|cx| cx.refresh_windows());
        cx.run_until_parked();
        frames(cx);
        for scope in ["changes-file-list", "changed-files-list"] {
            assert_eq!((ys(cx, scope, "tests-heading").len(), ys(cx, scope, "test-mark").len(), ys(cx, scope, "translation-mark").len()), (1, 0, 1), "{style}: {scope}, tests folded");
        }
        assert_eq!(cx.update_window(handle.into(), |_, window, _| window.find_all("test-mark").len()).unwrap(), 2, "{style}: the diff's headers keep theirs");
        // A click on the heading opens it again.
        cx.update_window(handle.into(), |_, window, cx| window.within("changed-files-list").click("tests-heading", cx)).unwrap();
        cx.run_until_parked();
        frames(cx);
        assert!(crate::state::with_settings(|s| s.changes_folded_apart.is_empty()), "{style}: opened by a click");
        assert_eq!(ys(cx, "changes-file-list", "test-mark").len(), 2, "{style}: and in the other list too");
    }

    // Places: the tests' a section of their own, with its button; Find in files' under a title.
    let hit = |path: &str| crate::finder::Hit { path: path.into(), line: 1, col: 0, text: "Cart".into(), ranges: vec![0..4] };
    let sections = vec![crate::finder::Section::code("Usages".into(), vec![hit("src/Cart.php")]), crate::finder::Section::tests("Usages in tests".into(), vec![hit("tests/CartTest.php")])];
    let weak = task.downgrade();
    cx.update_window(handle.into(), |_, window, cx| crate::finder::Finder::open_places(repo.clone(), "Usages of Cart…".into(), sections, weak.clone(), window, cx)).unwrap();
    cx.run_until_parked();
    frames(cx);
    assert!(cx.update_window(handle.into(), |_, window, _| window.try_find("places-tests").is_some()).unwrap(), "Tests under the list");
    cx.update_window(handle.into(), |_, window, cx| gpui_kit::component::WindowExt::close_all_dialogs(window, cx)).unwrap();
    let files = std::sync::Arc::new(vec!["README.md".to_string(), "src/Cart.php".into(), "tests/CartTest.php".into(), "qa/smoke.sh".into()]);
    cx.update_window(handle.into(), |_, window, cx| crate::finder::Finder::open_grep(repo.clone(), files, "Cart".into(), weak, window, cx)).unwrap();
    let mut titled = 0;
    for _ in 0..500 {
        cx.executor().advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
        frames(cx);
        titled = cx.update_window(handle.into(), |_, window, _| window.find_all(("command-title", 0usize)).len() + (1..12usize).map(|r| window.find_all(("command-title", r)).len()).sum::<usize>()).unwrap();
        if titled > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(titled, 1, "Matches in tests under a title");

    task.update(cx, |t, cx| t.shut_down(cx));
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).ok();
    let _ = std::fs::remove_dir_all(&dir);
}
