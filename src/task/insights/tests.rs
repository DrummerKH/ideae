use super::{Action, InsightsView, Read};
use crate::insights::{Card, tokens};
use gpui_kit::{AppContext as _, WeakEntity};
use std::path::PathBuf;
use gpui_kit::test::TestWindowExt as _;
use ideae_core::sessions::Finding;

fn finding(key: &str, actions: Vec<Action>, heuristic: bool) -> Finding {
    Finding { key: key.into(), title: format!("Title of {key}"), lines: vec!["Failed 4 of 9 runs — ошибка 🎉".into()], actions, weight: 1, heuristic }
}

/// Cards with a button for each thing to do, a guess marked so, the
/// tasks as links; Hide takes one away and keeps it hidden; the charts
/// under them.
#[gpui_kit::test]
fn cards_and_charts_are_drawn_and_a_card_hides(cx: &mut gpui_kit::TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = std::env::temp_dir().join(format!("ideae-insights-tab-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let index = tokens::Index::default();
    let charts = tokens::charts(&index, |_| tokens::Billing::Tokens, &[(20_000, "Gemini".into(), 1.5)], &[], 20_001, 7);
    let read = Read {
        cards: vec![
            Card { finding: finding("skill:x", vec![Action::Rule { text: "Load the skill".into() }, Action::Task { title: "t".into(), prompt: "p".into() }], true), cost: Default::default(), tasks: Vec::new() },
            Card { finding: finding("allow:Bash(ls:*)", vec![Action::Allow { rule: "Bash(ls:*)".into() }], false), cost: Default::default(), tasks: vec![(PathBuf::from("/w/a"), "Fix login".into())] },
        ],
        sessions: 12,
        lost: crate::insights::events::Cost { tokens: 120_000, minutes: 4, ..Default::default() },
        charts,
        remote: false,
    };
    let window = cx.add_window(|_, _| {
        let mut view = InsightsView::new(PathBuf::from("/w/app"), "app".into(), WeakEntity::new_invalid());
        view.hidden_file = dir.join("app.hidden");
        view
    });
    window.update(cx, |v, _, cx| v.loaded(read, cx)).unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("insight-0").is_some() && window.try_find("insight-1").is_some());
        assert!(window.try_find("insight-0-guessed").is_some() && window.try_find("insight-1-guessed").is_none(), "a guess is marked");
        assert!(window.try_find("insight-0-act-1").is_some() && window.try_find("insight-1-act-1").is_none(), "a button for each thing to do");
        assert!(window.try_find("insights-lost").is_some() && window.try_find("insight-0-fix").is_some(), "what was lost, and the fix as it would be applied");
        assert!(window.try_find("insight-1-task-0").is_none() && window.try_find("insight-0-evidence").is_none(), "the evidence folded, none for a card without");
        window.click("insight-1-evidence", cx);
        window.render_frame(cx);
        assert!(window.try_find("insight-1-task-0").is_some(), "its task, a link");
        assert!(window.try_find("insights-tokens").is_some() && window.try_find("insights-money-day-6").is_some(), "the charts, a bar a day");
        window.click("insight-0-hide", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let left: Vec<String> = window.update(cx, |v, _, _| v.read.as_ref().unwrap().cards.iter().map(|c| c.finding.key.clone()).collect()).unwrap();
    assert_eq!(left, ["allow:Bash(ls:*)"]);
    assert_eq!(crate::insights::keys(&dir.join("app.hidden")).into_iter().collect::<Vec<_>>(), ["skill:x"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Read again, clicked in a real window: the tab is marked reading by
/// the workspace from outside its own update, not in it (that ended the
/// app).
#[cfg(unix)]
#[gpui_kit::test]
fn read_again_is_clicked_in_a_real_window(cx: &mut gpui_kit::TestAppContext) {
    use crate::state::{ProjectState, State};
    use gpui_kit::{Bounds, Point, WindowBounds, WindowOptions, px, size};
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    cx.executor().allow_parking();
    let dir = crate::testing::fresh("insights-again");
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(&repo).status().unwrap().success());
    git(&["init", "-q", "-b", "main"]);
    git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "base"]);
    let repo = repo.canonicalize().unwrap();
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
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| crate::workspace::Workspace::new(Vec::new(), Some(None), None, window, cx)))
    });
    cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.insights(0, window, cx))).unwrap();
    let loaded = |cx: &mut gpui_kit::TestAppContext| {
        workspace.read_with(cx, |w, cx| w.active_view().and_then(|v| v.read(cx).insights_tab()).is_some_and(|t| t.read(cx).read.is_some() && !t.read(cx).reading))
    };
    let wait = |cx: &mut gpui_kit::TestAppContext| {
        for _ in 0..1000 {
            cx.run_until_parked();
            if loaded(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the tab read");
    };
    wait(cx);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("insights-refresh", cx);
    })
    .unwrap();
    cx.run_until_parked();
    wait(cx);
    cx.update_window(handle.into(), |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Many cards are more than a window: the page scrolls down to its charts.
#[gpui_kit::test]
fn the_page_scrolls(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{ScrollDelta, point, px};
    cx.update(gpui_kit::init);
    let charts = tokens::charts(&tokens::Index::default(), |_| tokens::Billing::Tokens, &[], &[], 20_001, 7);
    let cards = (0..20).map(|n| Card { finding: finding(&format!("k{n}"), vec![Action::Rule { text: "A rule".into() }], false), cost: Default::default(), tasks: Vec::new() }).collect();
    let read = Read { cards, sessions: 3, lost: Default::default(), charts, remote: false };
    let window = cx.add_window(|_, _| InsightsView::new(PathBuf::from("/w/app"), "app".into(), WeakEntity::new_invalid()));
    window.update(cx, |v, _, cx| v.loaded(read, cx)).unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let top = window.find("insight-0").bounds().top();
        window.scroll("insight-0", ScrollDelta::Pixels(point(px(0.), px(-800.))), cx);
        window.render_frame(cx);
        assert!(window.try_find("insight-0").is_none_or(|c| c.bounds().top() < top), "the page scrolled");
    })
    .unwrap();
}
