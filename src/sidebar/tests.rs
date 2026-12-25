use super::branch_follows;

#[core::prelude::v1::test]
fn a_branch_named_after_its_task_is_not_shown() {
    assert!(branch_follows("performance check", "performance-check-h3crnhm3"));
    assert!(branch_follows("Fix login!", "fix-login"));
    assert!(!branch_follows("Fix login", "DEV-123_fixLogin"), "named by hand, or from an issue");
    assert!(!branch_follows("Сборка приложения", "main"));
    assert!(!branch_follows("", "anything"));
}

/// More tasks than the window is high: each row keeps its height and
/// the list scrolls, where a flex column would squeeze them into it.
#[gpui_kit::test]
fn many_tasks_scroll_and_are_not_squeezed(cx: &mut gpui_kit::TestAppContext) {
    use crate::state::{ProjectState, State, TaskState};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-many-tasks-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let tasks = (0..40)
        .map(|i| TaskState { record: crate::state::TaskRecord { path: dir.join(format!("t{i}")), branch: format!("t{i}"), title: format!("Task {i}"), ..Default::default() }, ..Default::default() })
        .collect();
    let saved = State { projects: vec![ProjectState { path: dir.join("repo"), tasks, ..Default::default() }], ..Default::default() };
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(400.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    // The agents' own worktrees, folded after the tasks: a line that truncates.
    // None of the tasks has run: they are under Paused, opened.
    let repo = dir.join("repo");
    workspace.update(cx, |w, _| {
        for t in &mut w.projects[0].tasks[35..] {
            t.live.side = Some(crate::workspace::side::Side { parent: None, ahead: 0, dirty: false, about: None, child: None });
        }
        w.sidebar.open_paused.insert(repo.clone());
    });
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let sides = window.find(gpui_kit::SharedString::from(format!("sides-{}", repo.display()))).bounds();
        assert!(sides.size.height >= px(16.), "the folded worktrees' line as high as its text: {:?}", sides.size.height);
        let row = |i: usize| window.find(gpui_kit::SharedString::from(format!("task-{}", dir.join(format!("t{i}")).display()))).bounds();
        let (first, last) = (row(0), row(34));
        assert!(first.size.height >= px(20.), "a row as high as its line: {:?}", first.size.height);
        assert_eq!(first.size.height, last.size.height, "the last row as high as the first");
        assert!(last.origin.y > px(400.), "the last row below the window, to scroll to: {:?}", last.origin.y);
    })
    .unwrap();
    // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
    // test, when the next one's IDEAE_STATE may be set.
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Air: a task's questions are under its row; a closed one is found by the
/// search, to open again; in Classic too.
#[gpui_kit::test]
fn questions_are_under_their_task_and_closed_ones_are_found(cx: &mut gpui_kit::TestAppContext) {
    use crate::state::{ProjectState, QuestionState, Settings, State, TaskState};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-air-questions-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let repo = dir.join("repo");
    let question = |id: u32, title: &str, closed: u64| QuestionState { id, title: title.into(), created: 1, closed, ..Default::default() };
    let main = TaskState {
        record: crate::state::TaskRecord {
            path: repo.clone(),
            branch: "main".into(),
            main: true,
            questions: vec![
                question(1, "Why does the import fail", 0),
                QuestionState { memo: "Acme, Jane".into(), prompt: "A letter: the key rotation broke our nightly job".into(), ..question(2, "Old talk about keys", 1) },
            ],
            ..Default::default()
        },
        ..Default::default()
    };
    let saved = State {
        settings: Settings { style: "air".into(), ..Default::default() },
        projects: vec![ProjectState { path: repo.clone(), tasks: vec![main], ..Default::default() }],
        ..Default::default()
    };
    std::fs::create_dir_all(&repo).unwrap();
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
    let row = |n: u32| gpui_kit::SharedString::from(format!("question-{}-{n}", repo.display()));
    // The style, the search, a frame and what it shows at once: other tests change the settings meanwhile.
    let look = |air: bool, text: &'static str, cx: &mut gpui_kit::TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            let mut settings = crate::state::settings();
            settings.style = if air { "air".into() } else { String::new() };
            crate::state::set_settings(settings);
            let input = workspace.update(cx, |w, _| {
                w.projects[0].collapsed = false;
                w.sidebar.search.clone()
            });
            input.update(cx, |s, cx| s.set_value(text, window, cx));
            window.render_frame(cx);
            (window.try_find(row(1)).is_some(), window.try_find(row(2)).is_some())
        })
        .unwrap()
    };
    assert_eq!(look(true, "", cx), (true, false), "the open question under its task, the closed one not");
    assert!(look(true, "old talk", cx).1, "a closed question found by its name");
    assert_eq!(look(false, "old talk", cx), (false, true), "Classic's search finds it too, and not the other");
    assert_eq!(look(true, "jane nightly", cx), (false, true), "by its note and what it was asked, each word anywhere");
    // An answer comes, nothing saved: what is searched follows it.
    assert!(!look(true, "rotated", cx).1);
    workspace.update(cx, |w, _| {
        let q = &mut w.projects[0].tasks[0].questions[1];
        (q.answer, q.active) = ("The key is rotated at midnight.".into(), 2);
    });
    assert!(look(true, "rotated", cx).1, "found by its new answer");
    assert_eq!(look(false, "", cx), (true, false), "Classic lists the open one alone");
    // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
    // test, when the next one's IDEAE_STATE may be set.
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Rows under heads of their kind is a setting of its own, the style's at first: grouped, a paused task's open
/// question is under Questions, there with the Paused line folded; not grouped, it is under its task, folded away.
#[gpui_kit::test]
fn grouping_is_a_setting_of_its_own(cx: &mut gpui_kit::TestAppContext) {
    use crate::state::{ProjectState, QuestionState, State, TaskState};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-grouping-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let repo = dir.join("repo");
    let paused = TaskState {
        record: crate::state::TaskRecord {
            path: dir.join("t1"),
            branch: "t1".into(),
            title: "Paused task".into(),
            questions: vec![QuestionState { id: 1, title: "Why is it slow".into(), created: 1, ..Default::default() }],
            ..Default::default()
        },
        ..Default::default()
    };
    let main = TaskState { record: crate::state::TaskRecord { path: repo.clone(), branch: "main".into(), main: true, ..Default::default() }, ..Default::default() };
    let saved = State { projects: vec![ProjectState { path: repo.clone(), tasks: vec![main, paused], ..Default::default() }], ..Default::default() };
    std::fs::create_dir_all(&repo).unwrap();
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
    let row = gpui_kit::SharedString::from(format!("question-{}-1", dir.join("t1").display()));
    // The style and the setting, and whether the question shows: other tests change the settings meanwhile.
    let shown = |style: &str, groups: Option<bool>, cx: &mut gpui_kit::TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            let mut settings = crate::state::settings();
            (settings.style, settings.sidebar_groups) = (style.into(), groups);
            crate::state::set_settings(settings);
            workspace.update(cx, |w, _| w.projects[0].collapsed = false);
            window.render_frame(cx);
            window.try_find(row.clone()).is_some()
        })
        .unwrap()
    };
    assert!(!shown("", None, cx), "Classic at first: not grouped, the question folded with its paused task");
    assert!(shown("air", None, cx), "Air at first: grouped");
    assert!(!shown("air", Some(false), cx), "Air, not grouped");
    assert!(shown("", Some(true), cx), "Classic, grouped");
    // Set back to what the style does at first, it is unset: a change of style brings the style's own.
    let mut settings = crate::state::Settings { style: "air".into(), ..Default::default() };
    super::set_grouped(&mut settings, false);
    assert_eq!(settings.sidebar_groups, Some(false));
    super::set_grouped(&mut settings, true);
    assert_eq!(settings.sidebar_groups, None);
    // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
    // test, when the next one's IDEAE_STATE may be set.
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Paused tasks are not in the list but under the project's Paused line,
/// folded till it is clicked, the latest first; a star leaves a task
/// where it is.
#[gpui_kit::test]
fn paused_tasks_wait_folded_latest_first(cx: &mut gpui_kit::TestAppContext) {
    use crate::state::{ProjectState, State, TaskState};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-paused-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let task = |i: usize, last_active: u64, starred: bool| TaskState {
        record: crate::state::TaskRecord {
            path: dir.join(format!("t{i}")),
            branch: format!("t{i}"),
            title: format!("Task {i}"),
            last_active,
            starred,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut tasks = vec![task(0, 10, false), task(1, 30, false), task(2, 20, true), task(3, 5, false), task(4, 5, false), task(5, 5, false), task(6, 25, false), task(7, 1, false)];
    tasks.extend([task(8, 2, false), task(9, 28, false), task(10, 4, false), task(11, 3, false), task(12, 3, false)]);
    let unread = |title: &str| vec![crate::state::QuestionState { id: 1, title: title.into(), unread: true, ..Default::default() }];
    // Paused all the same, these stay in the list: one whose question has answered unread, and a task
    // with one its agent started that waits so. A task and the one its agent started, both waiting, go
    // under the Paused line together.
    tasks[3].questions = unread("Why?");
    tasks[5].spawned_by = Some(tasks[4].path.clone());
    tasks[5].questions = unread("How?");
    tasks[7].spawned_by = Some(tasks[6].path.clone());
    // One started by a task last worked in long before it; one by the main checkout, one by a variant,
    // which never go under the Paused line themselves.
    tasks[9].spawned_by = Some(tasks[8].path.clone());
    tasks[10].spawned_by = Some(dir.join("repo"));
    tasks[12].group = "tries".into();
    tasks[11].spawned_by = Some(tasks[12].path.clone());
    tasks.insert(0, TaskState { record: crate::state::TaskRecord { path: dir.join("repo"), main: true, ..Default::default() }, ..Default::default() });
    let saved = State { projects: vec![ProjectState { path: dir.join("repo"), tasks, ..Default::default() }], ..Default::default() };
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(1200.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    let paused = gpui_kit::SharedString::from(format!("paused-{}", dir.join("repo").display()));
    let row = |i: usize| gpui_kit::SharedString::from(format!("task-{}", dir.join(format!("t{i}")).display()));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(paused.clone()).is_some(), "the Paused line");
        assert!(window.try_find(row(0)).is_none(), "folded, no paused task in the list");
        assert!([3, 4, 5].into_iter().all(|i| window.try_find(row(i)).is_some()), "an answer unread, a task and the one its agent started stay");
        assert!([6, 7].into_iter().all(|i| window.try_find(row(i)).is_none()), "a task and the one its agent started, both waiting, are folded together");
        assert!([10, 11].into_iter().all(|i| window.try_find(row(i)).is_none()), "started by the main checkout or a variant, folded on their own");
        window.click(paused.clone(), cx);
        window.render_frame(cx);
        let y = |i: usize| window.find(row(i)).bounds().origin.y;
        assert!(y(1) < y(2) && y(2) < y(0), "the latest first, the starred one too: {:?}", (y(0), y(1), y(2)));
        assert!(y(1) < y(6) && y(6) < y(7) && y(7) < y(2), "the one its agent started under it, older as it is: {:?}", (y(6), y(7)));
        assert!(y(1) < y(8) && y(8) < y(9) && y(9) < y(6), "as late as the one its agent started: {:?}", (y(8), y(9)));
        // The sidebar's size, as Ctrl+wheel over it sets it: the rows grow with their text.
        let height = window.find(row(0)).bounds().size.height;
        crate::zoom::set(crate::zoom::Kind::Sidebar, Some(crate::zoom::SIDEBAR * 2.), cx);
        window.render_frame(cx);
        let twice = window.find(row(0)).bounds().size.height;
        assert!(twice > height * 1.8, "a row twice as high: {height:?} → {twice:?}");
    })
    .unwrap();
    // The rail folds the same ones: a waiting task stays while the one its agent started does.
    workspace.update(cx, |w, _| {
        let folded = w.under_paused(0);
        let mut titles: Vec<String> = folded.iter().map(|&ti| w.projects[0].tasks[ti].title.replace("Task ", "")).collect();
        titles.sort_by_key(|t| t.parse::<u32>().unwrap());
        assert_eq!(titles, ["0", "1", "2", "6", "7", "8", "9", "10", "11"]);
        w.sidebar.open_paused.clear();
        w.sidebar.sidebar_rail = true;
    });
    let rail = |i: usize| gpui_kit::SharedString::from(format!("rail-project-{}", dir.join(format!("t{i}")).display()));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!([3, 4, 5].into_iter().all(|i| window.try_find(rail(i)).is_some()), "in the rail as in the list");
        assert!([6, 7, 10].into_iter().all(|i| window.try_find(rail(i)).is_none()), "folded in the rail too");
    })
    .unwrap();
    workspace.update(cx, |w, _| w.sidebar.sidebar_rail = false);
    // Fold: nothing is at work here, the project folds and its Paused line closes; again, unfolded, the line closed.
    let folded = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, _| (w.projects[0].collapsed, w.sidebar.open_paused.is_empty()));
    workspace.update(cx, |w, cx| w.fold_idle_projects(cx));
    assert_eq!(folded(cx), (true, true));
    workspace.update(cx, |w, cx| w.fold_idle_projects(cx));
    assert_eq!(folded(cx), (false, true));
    // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
    // test, when the next one's IDEAE_STATE may be set.
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Ticket lists are dragged by their heads as projects are: dropped on another's head, one goes just before it;
/// below the last, last. The order is Settings'.
#[gpui_kit::test]
fn ticket_lists_are_dragged_as_projects_are(cx: &mut gpui_kit::TestAppContext) {
    use crate::state::{ProjectState, State, TicketList};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, SharedString, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-list-drag-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let repo = dir.join("repo");
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::create_dir_all(&repo).unwrap();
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
    let names = || crate::state::with_settings(|s| s.ticket_lists.iter().map(|l| l.name.clone()).collect::<Vec<_>>());
    for style in ["air", ""] {
        // Set and dragged at once: other tests change the settings meanwhile.
        let (onto_first, to_the_end) = cx
            .update_window(handle.into(), |_, window, cx| {
                let mut settings = crate::state::settings();
                settings.style = style.into();
                settings.tickets = true;
                settings.default_ticket_list = false;
                settings.ticket_lists = ["Mine", "Review", "New"].map(|n| TicketList { name: n.into(), integration: "acme".into(), query: format!("labels = {n}"), ..Default::default() }).to_vec();
                crate::state::set_settings(settings);
                workspace.update(cx, |w, _| w.tickets.shown = true);
                window.render_frame(cx);
                let center = |window: &gpui_kit::Window, id: &str| window.find(SharedString::from(id.to_string())).bounds().center();
                let (from, to) = (center(window, "ticket-list-head-2"), center(window, "ticket-list-head-0"));
                window.drag(from, to, cx);
                let onto_first = names();
                window.render_frame(cx);
                let (from, to) = (center(window, "ticket-list-head-0"), center(window, "tickets-end"));
                window.drag(from, to, cx);
                (onto_first, names())
            })
            .unwrap();
        assert_eq!(onto_first, ["New", "Mine", "Review"], "{style}: the last onto the first's head");
        assert_eq!(to_the_end, ["Mine", "Review", "New"], "{style}: the first below the last");
    }
    // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
    // test, when the next one's IDEAE_STATE may be set.
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// What you folded of Tickets a search changes in nothing: while one is typed all is open, a head folds for it
/// alone, and cleared, yours is back.
#[gpui_kit::test]
fn a_search_leaves_your_folds_as_they_are(cx: &mut gpui_kit::TestAppContext) {
    use crate::state::{ProjectState, State, TicketList};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-ticket-folds-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let repo = dir.join("repo");
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::create_dir_all(&repo).unwrap();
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
    let folded = |w: &Workspace, cx: &gpui_kit::App| {
        let folds = w.ticket_folds(cx);
        (folds.lists.iter().cloned().collect::<Vec<_>>(), w.tickets.folds.lists.iter().cloned().collect::<Vec<_>>())
    };
    cx.update_window(handle.into(), |_, window, cx| {
        let mut settings = crate::state::settings();
        settings.tickets = true;
        settings.default_ticket_list = false;
        settings.ticket_lists = ["Mine", "Review"].map(|n| TicketList { name: n.into(), integration: "acme".into(), query: format!("labels = {n}"), ..Default::default() }).to_vec();
        crate::state::set_settings(settings);
        workspace.update(cx, |w, _| w.tickets.shown = true);
        window.render_frame(cx);
        window.click("ticket-list-head-0", cx);
        workspace.update(cx, |w, cx| w.sidebar.ticket_search.update(cx, |s, cx| s.focus(window, cx)));
    })
    .unwrap();
    cx.run_until_parked();
    cx.simulate_input(handle.into(), "dev");
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(workspace.read(cx).ticket_folds(cx).lists.len(), 0, "searched, all open");
        window.click("ticket-list-head-1", cx);
        window.render_frame(cx);
        assert_eq!(folded(workspace.read(cx), cx), (vec!["Review".to_string()], vec!["Mine".to_string()]), "folded for the search alone");
        workspace.update(cx, |w, cx| w.sidebar.ticket_search.update(cx, |s, cx| s.focus(window, cx)));
    })
    .unwrap();
    cx.simulate_keystrokes(handle.into(), "backspace backspace backspace");
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(folded(workspace.read(cx), cx), (vec!["Mine".to_string()], vec!["Mine".to_string()]), "cleared: yours, as it was");
        assert!(workspace.read(cx).tickets.searched == Default::default(), "the search's folds gone with it");
    })
    .unwrap();
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// In Tickets, what waits in Needs you lights Sessions' tab; in Sessions, where Needs you is in sight, nothing does.
#[gpui_kit::test]
fn sessions_light_up_while_tickets_hide_what_waits(cx: &mut gpui_kit::TestAppContext) {
    use crate::state::{State, TicketList};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-waiting-light-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    // The main thread's question has answered, not looked at: it waits for you.
    let saved: State = serde_json::from_value(serde_json::json!({"projects": [{"path": repo, "tasks": [{"path": repo, "title": "", "main": true,
        "questions": [{"id": 1, "title": "Who reads f.txt?", "profile": "claude", "created": 1, "active": 2, "unread": true}], "asked": 1}]}]}))
    .unwrap();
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
    for style in ["air", ""] {
        let (in_tickets, in_sessions) = cx
            .update_window(handle.into(), |_, window, cx| {
                let mut settings = crate::state::settings();
                settings.style = style.into();
                settings.tickets = true;
                settings.default_ticket_list = false;
                settings.ticket_lists = vec![TicketList { name: "Mine".into(), integration: "acme".into(), query: "assignee = currentUser()".into(), ..Default::default() }];
                crate::state::set_settings(settings);
                workspace.update(cx, |w, _| w.tickets.shown = true);
                window.render_frame(cx);
                let in_tickets = window.try_find("view-projects-waiting").is_some();
                workspace.update(cx, |w, _| w.tickets.shown = false);
                window.render_frame(cx);
                (in_tickets, window.try_find("view-projects-waiting").is_some())
            })
            .unwrap();
        assert!(in_tickets, "{style}: lit in Tickets");
        assert!(!in_sessions, "{style}: none in Sessions, Needs you in sight");
    }
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Tickets left out of the sidebar (Settings): Sessions alone, no switch; back on, the switch is there again.
#[gpui_kit::test]
fn tickets_can_be_left_out_of_the_sidebar(cx: &mut gpui_kit::TestAppContext) {
    use crate::state::{ProjectState, State, TicketList};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-tickets-view-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let repo = dir.join("repo");
    let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
    std::fs::create_dir_all(&repo).unwrap();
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
    let (on, off) = cx
        .update_window(handle.into(), |_, window, cx| {
            let set = |view: bool| {
                let mut settings = crate::state::settings();
                settings.tickets = true;
                settings.tickets_view = view;
                settings.default_ticket_list = false;
                settings.ticket_lists = vec![TicketList { name: "Mine".into(), integration: "acme".into(), query: "assignee = currentUser()".into(), ..Default::default() }];
                crate::state::set_settings(settings);
            };
            workspace.update(cx, |w, _| w.tickets.shown = true);
            set(true);
            window.render_frame(cx);
            let on = (window.try_find("view-tickets").is_some(), workspace.read(cx).showing_tickets());
            set(false);
            window.render_frame(cx);
            (on, (window.try_find("view-tickets").is_some(), workspace.read(cx).showing_tickets()))
        })
        .unwrap();
    assert_eq!(on, (true, true), "on: the switch, Tickets shown");
    assert_eq!(off, (false, false), "off: Sessions alone");
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A task Tickets puts under a ticket by its title or branch, no link of its own, has that ticket's mark in Sessions
/// too; one whose ticket Tickets does not hold has none; nothing is kept in the task.
#[gpui_kit::test]
fn a_session_under_a_ticket_has_its_mark_in_sessions(cx: &mut gpui_kit::TestAppContext) {
    use crate::integrations::search::Listed;
    use crate::state::{State, TicketList};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, SharedString, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-found-ticket-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let (repo, review, other) = (dir.join("repo"), dir.join("repo-review"), dir.join("repo-other"));
    for path in [&repo, &review, &other] {
        std::fs::create_dir_all(path).unwrap();
    }
    let saved: State = serde_json::from_value(serde_json::json!({"projects": [{"path": repo, "tasks": [
        {"path": repo, "title": "", "main": true},
        {"path": review, "title": "Review DEV-5", "branch": "DEV-5-fix", "review": true, "links": [{"what": "pr", "key": "#4", "url": "https://example.invalid/pull/4"}]},
        {"path": other, "title": "Other work", "branch": "DEV-7-other"}]}]}))
    .unwrap();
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
    let mark = |path: &std::path::Path| SharedString::from(format!("ticket-{}", path.display()));
    let row = |path: &std::path::Path| SharedString::from(format!("task-{}", path.display()));
    let paused = SharedString::from(format!("paused-{}", repo.display()));
    for style in ["air", ""] {
        let (review_marked, other_marked, links) = cx
            .update_window(handle.into(), |_, window, cx| {
                let mut settings = crate::state::settings();
                settings.style = style.into();
                settings.tickets = true;
                settings.tickets_view = true;
                settings.default_ticket_list = false;
                settings.ticket_lists = vec![TicketList { name: "Mine".into(), integration: "acme".into(), query: "assignee = currentUser()".into(), ..Default::default() }];
                crate::state::set_settings(settings);
                workspace.update(cx, |w, _| {
                    w.tickets.shown = false;
                    let read = Listed { key: "DEV-5".into(), title: "Fix the login".into(), status: "In review".into(), ..Default::default() };
                    w.tickets.keyed.insert("DEV-5".into(), (read, "acme".into()));
                });
                window.render_frame(cx);
                // Paused, they wait folded: the line opened once.
                if window.try_find(row(&review)).is_none() {
                    window.click(paused.clone(), cx);
                    window.render_frame(cx);
                }
                let links = workspace.read(cx).entry(&review).map(|t| t.links.len());
                assert!(window.try_find(row(&review)).is_some() && window.try_find(row(&other)).is_some(), "{style}: both rows shown");
                (window.try_find(mark(&review)).is_some(), window.try_find(mark(&other)).is_some(), links)
            })
            .unwrap();
        assert!(review_marked, "{style}: the review has its ticket's mark, its branch the key");
        assert!(!other_marked, "{style}: a key Tickets does not hold is no mark");
        assert_eq!(links, Some(1), "{style}: its links as they were");
    }
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
}
