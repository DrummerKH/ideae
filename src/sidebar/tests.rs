use super::{branch_follows, own_clash_hidden};

#[core::prelude::v1::test]
fn a_branch_named_after_its_task_is_not_shown() {
    assert!(branch_follows("performance check", "performance-check-h3crnhm3"));
    assert!(branch_follows("Fix login!", "fix-login"));
    assert!(!branch_follows("Fix login", "DEV-123_fixLogin"), "named by hand, or from an issue");
    assert!(!branch_follows("Сборка приложения", "main"));
    assert!(!branch_follows("", "anything"));
}

/// A task's own conflict with its base goes unsaid only where its request knows better: the host says it merges, and
/// this copy is behind its branch there with nothing of its own.
#[core::prelude::v1::test]
fn a_task_s_own_conflict_where_its_request_cannot_tell() {
    // (the host's word, the request's commit, the upstream's where this copy is behind it, all pushed)
    assert!(own_clash_hidden(Some(false), "b2", "b2", true), "behind the request's branch, which took the base in: the host's word");
    assert!(!own_clash_hidden(None, "b2", "b2", true), "no request, or the host has not told yet: not that it merges");
    assert!(!own_clash_hidden(Some(true), "b2", "b2", true), "the host says so too");
    assert!(!own_clash_hidden(Some(false), "b2", "", true), "not behind: the host and this copy disagree, this copy told");
    assert!(!own_clash_hidden(Some(false), "c3", "b2", true), "the request is at another commit, or of another branch");
    assert!(!own_clash_hidden(Some(false), "", "b2", true), "the host told no commit");
    assert!(!own_clash_hidden(Some(false), "b2", "b2", false), "commits or edits here it has not seen");
}

/// A conflict its request's host tells is on the task's row in every look that has a second line: Classic's words,
/// Air's comfortable card's, a compact card's mark of the request; none where the host says it merges or has not
/// told yet.
#[gpui_kit::test]
fn a_request_s_conflict_is_on_its_row_in_every_look(cx: &mut gpui_kit::TestAppContext) {
    use crate::pr::{Checks, Pr, PrState};
    use crate::state::{ProjectState, State, TaskState};
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("ideae-request-conflict-test-{}", std::process::id()));
    // SAFETY: set before anything of the app reads them, one window at a time.
    unsafe {
        std::env::set_var("IDEAE_STATE", dir.join("state.json"));
        std::env::set_var("IDEAE_NO_DAEMON", "1");
    }
    let (repo, task) = (dir.join("repo"), dir.join("fix"));
    let fix = TaskState { record: crate::state::TaskRecord { path: task.clone(), branch: "fix".into(), title: "Fix the import".into(), ..Default::default() }, ..Default::default() };
    let saved = State { projects: vec![ProjectState { path: repo.clone(), tasks: vec![fix], ..Default::default() }], ..Default::default() };
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_cn::init(cx);
        crate::theme::init(cx);
    });
    let (handle, workspace) = crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(500.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    let url = "https://example.com/o/r/pull/7";
    let pr = |conflicts| Pr { number: 7, url: url.into(), state: PrState::Open, checks: Checks::None, open_feedback: 0, open_threads: 0, review: Default::default(), asks: Vec::new(), conflicts, target: "main".into(), head: String::new(), failed: Vec::new() };
    // The look, the host's word, a frame and what it shows at once: other tests change the settings meanwhile.
    // (the row's words, the compact card's mark of the request)
    let look = |style: &str, density: &str, conflicts: Option<bool>, cx: &mut gpui_kit::TestAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            let mut settings = crate::state::settings();
            // Pull request status on: tests before may have left it off.
            (settings.style, settings.sidebar_density, settings.pr_status) = (style.into(), density.into(), true);
            crate::state::set_settings(settings);
            workspace.update(cx, |w, cx| {
                w.resolve_projects(cx);
                w.projects[0].collapsed = false;
                w.sidebar.open_paused.insert(repo.clone());
                w.projects[0].tasks[0].live.pr = Some(pr(conflicts));
                cx.notify();
            });
            window.render_frame(cx);
            let words = window.try_find(gpui_kit::SharedString::from(format!("clash-{}", task.display()))).is_some();
            (words, window.try_find(gpui_kit::SharedString::from(format!("pr-conflict-{url}"))).is_some())
        })
        .unwrap()
    };
    assert_eq!(look("", "default", Some(true), cx), (true, false), "Classic: its words");
    assert_eq!(look("air", "comfortable", Some(true), cx), (true, false), "Air's comfortable card: its words");
    assert_eq!(look("air", "default", Some(true), cx), (false, true), "a compact card: the request's mark");
    for conflicts in [Some(false), None] {
        for (style, density) in [("", "default"), ("air", "comfortable"), ("air", "default")] {
            assert_eq!(look(style, density, conflicts, cx), (false, false), "{style} {density}, the host's word {conflicts:?}: no conflict told");
        }
    }
    // A base of a long name: cut within the row, not run off its edge.
    for (style, density) in [("", "default"), ("", "comfortable"), ("air", "comfortable")] {
        let (row, mark) = cx
            .update_window(handle.into(), |_, window, cx| {
                let mut settings = crate::state::settings();
                (settings.style, settings.sidebar_density, settings.pr_status) = (style.into(), density.into(), true);
                crate::state::set_settings(settings);
                workspace.update(cx, |w, cx| {
                    w.projects[0].tasks[0].live.pr = Some(Pr { target: "release/2026-december-with-a-long-name".into(), ..pr(Some(true)) });
                    cx.notify();
                });
                window.render_frame(cx);
                let mark = window.try_find(gpui_kit::SharedString::from(format!("clash-{}", task.display()))).expect("its words").bounds();
                (workspace.read(cx).sidebar.sidebar_width, mark)
            })
            .unwrap();
        assert!(mark.right() <= row && mark.size.width > px(60.), "{style} {density}: {mark:?} in a sidebar of {row:?}");
    }
    cx.quit();
    let _ = std::fs::remove_dir_all(&dir);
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
