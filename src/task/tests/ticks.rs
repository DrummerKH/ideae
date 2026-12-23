use super::{RightPane, TaskView, Tick, strip};
use crate::state::{ProjectState, State};
use crate::workspace::Workspace;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, ElementId, Entity, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

/// The Changes panel's boxes: each file once, what is staged in part with a dash, a folder's box of all in it; a file
/// ticked here is committed as it is by then, one change of it left out stays out; two lists where asked for.
#[gpui_kit::test]
fn a_box_before_each_changed_file(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("ticks");
    crate::testing::new_repo(&dir, "mkdir src; seq 1 30 > src/a.txt; seq 1 30 > src/b.txt; echo z > z.txt; git add .; git commit -qm base
            echo staged >> src/a.txt; git add src/a.txt; echo since >> src/a.txt; echo b >> src/b.txt; echo z >> z.txt");
    let repo = dir.join("repo").canonicalize().unwrap();
    let sh = |script: &str| crate::testing::sh(&repo, script);
    let said = |args: &[&str]| String::from_utf8(std::process::Command::new("git").args(args).current_dir(&repo).output().unwrap().stdout).unwrap();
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
    let ticks = |cx: &mut TestAppContext| task.read_with(cx, |t, _| t.diffs.files.iter().map(|f| (f.path.to_string(), t.tick_of(&f.path))).collect::<Vec<_>>());
    let is = |cx: &mut TestAppContext, want: [Tick; 3]| ticks(cx).iter().map(|(_, tick)| *tick).eq(want);
    let is_all = |cx: &mut TestAppContext, want: Tick| ticks(cx).iter().all(|(_, tick)| *tick == want);
    // Git has them all, and was read since.
    let settled = |cx: &mut TestAppContext| task.read_with(cx, |t, _| !t.job.tick_runs && t.job.ticking.is_empty() && t.job.busy.is_none());
    let click = |cx: &mut TestAppContext, id: ElementId| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    };
    cx.update_window(handle.into(), |_, _, cx| task.update(cx, |t, cx| t.reveal_side_panel(strip::PANES.iter().position(|p| *p == RightPane::Changes).unwrap(), cx))).unwrap();
    use Tick::{No, Partly, Whole};
    wait(cx, "the changes", &|cx| ticks(cx).len() == 3);
    assert_eq!(ticks(cx), [("src/a.txt".to_string(), Partly), ("src/b.txt".to_string(), No), ("z.txt".to_string(), No)]);
    let partly = task.read_with(cx, |t, _| t.diffs.partly["src/a.txt"]);
    assert_eq!((partly.staged.added, partly.unstaged.added), (1, 1));
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(("file", 0usize)).visible() && window.try_find(("file", 1usize)).is_none(), "once, not as staged too");
        assert_eq!(window.find(("tick", 0usize)).bounds().origin.x, window.find(("tick", 2usize)).bounds().origin.x, "one column at any depth");
    })
    .unwrap();

    // Two in a row, the second not waiting for git to have the first.
    click(cx, "tick-dir-changes:src".into());
    click(cx, ("tick", 2usize).into());
    assert!(is(cx, [Whole, Whole, Whole]), "shown at once");
    wait(cx, "git to have them", &settled);
    assert!(is(cx, [Whole, Whole, Whole]) && said(&["diff", "--name-only"]).is_empty());
    click(cx, ("tick", 2usize).into());
    wait(cx, "z.txt out", &settled);
    assert!(is(cx, [Whole, Whole, No]));

    // Written on after it was ticked: still whole, and committed so.
    sh("echo later >> src/a.txt; sed -i.bak 's/^2$/two/' src/b.txt; rm src/b.txt.bak");
    let _ = task.update(cx, |t, _| t.refresh_tx.try_send(()));
    wait(cx, "the new lines", &|cx| task.read_with(cx, |t, _| t.diffs.files[0].additions == 3 && t.diffs.files[1].additions == 2));
    assert!(is(cx, [Whole, Whole, No]) && said(&["diff", "--name-only"]).lines().count() == 3);

    // One change of a ticked file left out, one git was not told of yet: only that one.
    let hunk = task.read_with(cx, |t, _| t.diffs.uncommitted.hunks.iter().find(|h| h.path == "src/b.txt" && h.changes.contains("two")).cloned().unwrap());
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.stage_hunk(hunk, false, window, cx))).unwrap();
    wait(cx, "a dash", &|cx| settled(cx) && is(cx, [Whole, Partly, No]));
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.commit_for_test("Some", window, cx))).unwrap();
    wait(cx, "the commit", &|cx| settled(cx) && ticks(cx).len() == 2);
    assert_eq!(said(&["show", "HEAD:src/a.txt"]).lines().skip(30).collect::<Vec<_>>(), ["staged", "since", "later"]);
    let b = said(&["show", "HEAD:src/b.txt"]);
    assert!(b.ends_with("30\nb\n") && !b.contains("two"), "{b}");
    assert!(ticks(cx).iter().all(|(_, tick)| *tick == No), "{:?}", ticks(cx));

    // Every file, from the title, and out again.
    click(cx, "tick-all".into());
    wait(cx, "all ticked", &|cx| settled(cx) && is_all(cx, Whole));
    click(cx, "tick-all".into());
    wait(cx, "none ticked", &|cx| settled(cx) && is_all(cx, No));

    // A tick, and Commit before git has it.
    click(cx, ("tick", 1usize).into());
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.commit_for_test("Z", window, cx))).unwrap();
    wait(cx, "the second commit", &|cx| settled(cx) && ticks(cx).len() == 1);
    assert_eq!(said(&["show", "--format=", "--name-only", "HEAD"]).trim(), "z.txt");
    assert!(task.read_with(cx, |t, _| t.seen.ticked.is_empty()));

    // Renamed, unticked and ticked again: with the name it had, not beside it. A discard's Undo asked for while a
    // box is told to git waits for it.
    sh("git checkout -q src/b.txt; git mv src/b.txt src/c.txt; echo z >> z.txt");
    let reread = |cx: &mut TestAppContext| _ = task.update(cx, |t, _| t.refresh_tx.try_send(()));
    reread(cx);
    wait(cx, "the rename", &|cx| settled(cx) && ticks(cx) == [("src/c.txt".to_string(), Whole), ("z.txt".to_string(), No)]);
    click(cx, ("tick", 0usize).into());
    wait(cx, "two files", &|cx| settled(cx) && ticks(cx).len() == 3);
    let new = ticks(cx).iter().position(|(path, _)| path == "src/c.txt").unwrap();
    click(cx, ("tick", new).into());
    wait(cx, "one again", &|cx| settled(cx) && ticks(cx).len() == 2);
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.confirm_discard("z.txt".into(), window, cx))).unwrap();
    wait(cx, "z.txt discarded", &|cx| settled(cx) && ticks(cx).len() == 1);
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |t, cx| {
            t.tick(vec!["src/c.txt".into()], true, window, cx);
            t.undo_discard(window, cx);
        })
    })
    .unwrap();
    wait(cx, "z.txt back", &|cx| settled(cx) && ticks(cx).len() == 2);
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.commit_for_test("Renamed", window, cx))).unwrap();
    wait(cx, "the rename in", &|cx| settled(cx) && ticks(cx) == [("z.txt".to_string(), No)]);
    assert_eq!(said(&["ls-files"]).lines().collect::<Vec<_>>(), ["src/a.txt", "src/c.txt", "z.txt"]);

    // A conflict is no file in part, and the box of all leaves it be.
    sh("git checkout -q z.txt; git checkout -q -b other; echo o > z.txt; git commit -qam o; git checkout -q main; echo m > z.txt; git commit -qam m; git merge -q other >/dev/null || true; echo a >> src/a.txt");
    reread(cx);
    wait(cx, "the conflict", &|cx| settled(cx) && ticks(cx) == [("src/a.txt".to_string(), No), ("z.txt".to_string(), No)]);
    click(cx, "tick-all".into());
    wait(cx, "the other one ticked", &|cx| settled(cx) && ticks(cx)[0].1 == Whole);
    assert!(said(&["status", "--porcelain"]).contains("UU z.txt"));
    sh("git reset -q --hard; echo b >> src/c.txt");
    reread(cx);
    wait(cx, "src/c.txt changed", &|cx| settled(cx) && ticks(cx) == [("src/c.txt".to_string(), No)]);

    // As two lists, a file staged in part is in both.
    sh("git add src/c.txt; echo more >> src/c.txt");
    let _ = task.update(cx, |t, _| t.refresh_tx.try_send(()));
    wait(cx, "staged in part", &|cx| ticks(cx) == [("src/c.txt".to_string(), Partly)]);
    crate::state::set_settings(crate::state::Settings { changes_staged_lists: true, ..crate::state::settings() });
    cx.update_window(handle.into(), |_, window, cx| {
        task.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        assert!(window.find(("file", 0usize)).visible() && window.find(("file", 1usize)).visible() && window.try_find(("tick", 0usize)).is_none());
    })
    .unwrap();
    crate::state::set_settings(crate::state::Settings::default());
    let _ = std::fs::remove_dir_all(&dir);
}
