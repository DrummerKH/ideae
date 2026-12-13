use super::{TabKind, TaskView};
use crate::state::{ProjectState, State};
use crate::workspace::Workspace;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

/// Ctrl+Tab: the tab in front before, and back again; held, further back,
/// the tabs passed over keeping their place. Ctrl+Shift+Tab: each in turn.
#[gpui_kit::test]
fn ctrl_tab_goes_to_the_tab_in_front_before(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("switched");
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
    let front = |cx: &mut TestAppContext| {
        task.read_with(cx, |t, _| {
            t.focused_ix().map(|ix| match &t.tabs[ix].kind {
                TabKind::Changes => "changes".to_string(),
                TabKind::History => "history".to_string(),
                _ => t.tabs[ix].id.to_string(),
            })
        })
    };
    let first = front(cx).expect("a tab in front");
    for kind in [|k: &TabKind| matches!(k, TabKind::Changes), |k: &TabKind| matches!(k, TabKind::History)] {
        cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.show_tab(kind, window, cx))).unwrap();
        cx.run_until_parked();
    }
    assert_eq!(front(cx).as_deref(), Some("history"));
    let recent = |cx: &mut TestAppContext| cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.recent_tab(window, cx))).unwrap();
    let let_go = |cx: &mut TestAppContext| task.update(cx, |t, _| t.end_switch());

    recent(cx);
    assert_eq!(front(cx).as_deref(), Some("changes"), "the one in front before");
    let_go(cx);
    recent(cx);
    assert_eq!(front(cx).as_deref(), Some("history"), "and back");
    let_go(cx);

    recent(cx);
    recent(cx);
    assert_eq!(front(cx), Some(first.clone()), "held, one further back");
    let_go(cx);
    recent(cx);
    assert_eq!(front(cx).as_deref(), Some("history"), "the one passed over kept its place");
    let_go(cx);

    recent(cx);
    assert_eq!(front(cx), Some(first.clone()));
    cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.show_tab(|k| matches!(k, TabKind::History), window, cx))).unwrap();
    recent(cx);
    assert_eq!(front(cx), Some(first.clone()), "a tab chosen otherwise, Ctrl still held: from it again");
    let_go(cx);

    let order: Vec<String> = (0..3)
        .map(|_| {
            cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.cycle_all_tabs(window, cx))).unwrap();
            front(cx).unwrap()
        })
        .collect();
    let mut seen = order.clone();
    seen.sort();
    seen.dedup();
    assert!(seen.len() >= 2, "each in turn: {order:?}");

    let before = front(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press(&crate::keys::key("ctrl-tab"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_ne!(front(cx), before, "Ctrl+Tab is bound");
    let _ = std::fs::remove_dir_all(&dir);
}
