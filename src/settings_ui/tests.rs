#[test]
fn a_key_typed_takes_its_line_in_the_environment() {
    let text = "CLAUDE_CONFIG_DIR=~/.c\nexport ANTHROPIC_API_KEY=••••••••";
    assert_eq!(super::with_env_line(text, "ANTHROPIC_API_KEY", "sk-new"), "CLAUDE_CONFIG_DIR=~/.c\nANTHROPIC_API_KEY=sk-new");
    assert_eq!(super::with_env_line("", "OPENAI_API_KEY", "x"), "OPENAI_API_KEY=x");
    assert_eq!(super::api_key_var(crate::agents::Kind::Generic, "gemini --acp", true).map(|k| k.0), Some("GEMINI_API_KEY"));
    assert_eq!(super::api_key_var(crate::agents::Kind::OpenCode, "opencode acp", true), None);
    assert_eq!(super::api_key_var(crate::agents::Kind::Claude, "claude", false), None, "a terminal signs in its own way");
    assert_eq!(super::api_key_var(crate::agents::Kind::Glm, "claude", false).map(|k| k.0), Some("ANTHROPIC_AUTH_TOKEN"));
}

/// The pages' list names a page's groups: one without a title among
/// titled ones is in none of its rows, and is passed by.
#[gpui_kit::test]
fn no_group_hides_among_titled_ones(cx: &mut gpui_kit::TestAppContext) {
    let draft: super::Draft = Rc::new(RefCell::new(state::Settings::default()));
    let layers: crate::layers_ui::LayersDraft = Rc::default();
    let fill = cx.update(|cx| cx.new(|_| super::SliderState::new()));
    let pages = super::pages(&draft, &layers, &Rc::new(std::cell::Cell::new(Appearance::Auto)), false, &Rc::default(), &Rc::default(), &Rc::default(), Vec::new(), 14., &fill);
    let names: Vec<String> = pages.iter().map(|page| page.titles().0.to_string()).collect();
    let layer = crate::layers_ui::page(&draft, &layers, crate::layers_ui::Scope::Project(0));
    for page in pages.iter().chain([&layer]) {
        let (name, groups) = page.titles();
        if groups.len() > 1 {
            assert!(groups.iter().all(Option::is_some), "{name} has a group without a title among titled ones");
        }
    }
    for (name, at) in [("Agents", super::AGENTS_PAGE), ("Browser", super::BROWSER_PAGE), ("Language servers", super::LSP_PAGE), ("Keys", super::KEYS_PAGE), ("Integrations", super::INTEGRATIONS_PAGE)] {
        assert_eq!(names.get(at).map(String::as_str), Some(name), "{names:?}");
    }
}

use crate::theme::Appearance;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, Empty, Point, ScrollDelta, TestAppContext, WindowBounds, WindowOptions, point, px, size};

use super::{Rc, RefCell, open, state};

fn window(cx: &mut TestAppContext) -> gpui_kit::AnyWindowHandle {
    crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1200.), px(1000.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Empty))
    })
    .0
}

#[gpui_kit::test]
fn every_page_draws(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for page in 0..=super::INTEGRATIONS_PAGE {
        let handle = window(cx);
        cx.update_window(handle, |_, window, cx| {
            open(state::Settings::default(), Appearance::Auto, page, window, cx, |_, _, _, _| {});
            window.render_frame(cx);
            assert_eq!(window.try_find("key-row-quit").is_some(), page == super::KEYS_PAGE, "page {page}");
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn keys_scroll_and_save(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = window(cx);
    let saved: Rc<RefCell<Option<state::Settings>>> = Rc::default();
    cx.update_window(handle, |_, window, cx| {
        let mut current = state::Settings::default();
        current.agents[0].command = "mine".into();
        current.keys.insert("quit".into(), "ctrl-alt-q".into());
        let saved = saved.clone();
        open(current, Appearance::Auto, super::KEYS_PAGE, window, cx, move |settings, _, _, _| *saved.borrow_mut() = Some(settings));
        window.render_frame(cx);
        assert!(window.try_find("key-reset-quit").is_some() && window.try_find("reset-here").is_none(), "a shortcut's own ↺ alone");
        let before = window.find("key-row-recent").bounds();
        assert!(window.try_find("key-row-comment").is_none_or(|row| !row.visible()), "the last keys start below the fold");
        window.scroll("key-row-recent", ScrollDelta::Pixels(point(px(0.), px(-300.))), cx);
        let after = window.try_find("key-row-recent").map(|row| row.bounds());
        assert!(after.is_none_or(|after| after.top() < before.top()), "the page scrolled");
        window.click("settings-save", cx);
    })
    .unwrap();
    assert_eq!(saved.borrow().as_ref().map(|s| s.agent.as_str()), Some("mine"), "the older field follows the default profile");
}

/// A page chosen in the list shows its top again, where a group may be
/// that no row of the list names, however far it was scrolled.
#[gpui_kit::test]
fn a_page_chosen_shows_its_top(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = window(cx);
    cx.update_window(handle, |_, window, cx| {
        open(state::Settings::default(), Appearance::Auto, super::KEYS_PAGE, window, cx, |_, _, _, _| {});
        window.render_frame(cx);
        let learn = |window: &gpui_kit::Window| window.find_all("check").into_iter().any(|s| s.label() == Some("Learn the keys") && s.visible());
        assert!(learn(window), "at the top at first");
        window.scroll("key-row-recent", ScrollDelta::Pixels(point(px(0.), px(-600.))), cx);
        window.render_frame(cx);
        assert!(!learn(window), "scrolled past it");
        // The list's rows are "0-" and the page's place in it.
        window.scroll("0-0", ScrollDelta::Pixels(point(px(0.), px(-1000.))), cx);
        window.render_frame(cx);
        // Its title, not the center: the rows of its groups are under it.
        let row = window.find(format!("0-{}", super::KEYS_PAGE)).bounds();
        let at = point(row.center().x, row.top() + px(14.));
        {
            use gpui_kit::test::TestEventExt as _;
            window.pointer_move(at, None, cx);
            window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
            window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
        }
        window.render_frame(cx);
        window.render_frame(cx);
        assert!(learn(window), "back at the top");
    })
    .unwrap();
}

/// Agents on other machines reach Chrome here only when asked: the switch
/// is on the Browser page, off at first, and on once turned on and saved.
#[gpui_kit::test]
fn chrome_for_remote_agents_is_off_until_turned_on(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = window(cx);
    let saved: Rc<RefCell<Option<state::Settings>>> = Rc::default();
    cx.update_window(handle, |_, window, cx| {
        let saved = saved.clone();
        // The Browser page at the task's browser: only the groups in view are drawn.
        let at = super::SelectIndex { page_ix: super::BROWSER_PAGE, group_ix: Some(2) };
        super::open_layered(state::Settings::default(), Appearance::Auto, at, Default::default(), super::Scope::Global, Default::default(), window, cx, move |settings, _, _, _, _| *saved.borrow_mut() = Some(settings));
        window.render_frame(cx);
        window.render_frame(cx);
        let title = "Agents on other machines drive Chrome here";
        let switch = window.find_all("check").into_iter().find(|s| s.label() == Some(title) && s.visible()).unwrap_or_else(|| panic!("{:?}", window.find_all("check").iter().map(|s| (s.label().map(str::to_string), s.visible(), s.bounds().origin.y)).collect::<Vec<_>>()));
        assert_eq!(switch.checked(), Some(false), "off at first");
        // Every switch of the page is "check": this one by its whole path.
        fn click_path(scoped: &mut gpui_kit::test::ScopedWindow, path: &[gpui_kit::ElementId], cx: &mut gpui_kit::App) {
            match path {
                [last] => scoped.click(last.clone(), cx),
                [first, rest @ ..] => click_path(&mut scoped.within(first.clone()), rest, cx),
                [] => {}
            }
        }
        let path = switch.path().to_vec();
        click_path(&mut window.within(path[0].clone()), &path[1..], cx);
        window.render_frame(cx);
        window.click("settings-save", cx);
    })
    .unwrap();
    assert_eq!(saved.borrow().as_ref().map(|s| (s.remote_browser, s.is_chosen("remote_browser"))), Some((true, true)));
}

/// A setting chosen at its default has its ↺ all the same, and one
/// changed has it at once; ↺ makes it follow the default again.
#[gpui_kit::test]
fn a_setting_chosen_is_reset(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = window(cx);
    let saved: Rc<RefCell<Option<state::Settings>>> = Rc::default();
    cx.update_window(handle, |_, window, cx| {
        let saved = saved.clone();
        let mut current = state::Settings::default();
        current.chosen.insert("remote_browser".into());
        let at = super::SelectIndex { page_ix: super::BROWSER_PAGE, group_ix: Some(2) };
        super::open_layered(current, Appearance::Auto, at, Default::default(), super::Scope::Global, Default::default(), window, cx, move |settings, _, _, _, _| *saved.borrow_mut() = Some(settings));
        window.render_frame(cx);
        window.render_frame(cx);
        let resets = |window: &gpui_kit::Window| window.find_all("reset-here").into_iter().filter(|r| r.visible()).count();
        assert_eq!(resets(window), 1, "chosen, though as by default");
        window.click("reset-here", cx);
        window.render_frame(cx);
        assert_eq!(resets(window), 0);
        window.click("settings-save", cx);
    })
    .unwrap();
    let saved = saved.borrow();
    let saved = saved.as_ref().expect("saved");
    assert!(saved.chosen.is_empty() && !saved.remote_browser);
}

/// The Agents page lists the profiles; one removed is gone on Save,
/// and the default moves to one still there.
#[gpui_kit::test]
fn agents_are_listed_and_removed(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = window(cx);
    let saved: Rc<RefCell<Option<state::Settings>>> = Rc::default();
    cx.update_window(handle, |_, window, cx| {
        let mut current = state::Settings::default();
        current.agents.push(crate::agents::Profile { id: "codex".into(), name: "Codex".into(), kind: crate::agents::Kind::Codex, command: "codex".into(), ..Default::default() });
        let saved = saved.clone();
        open(current, Appearance::Auto, super::AGENTS_PAGE, window, cx, move |settings, _, _, _| *saved.borrow_mut() = Some(settings));
        window.render_frame(cx);
        assert!(window.try_find("agent-profile-1").is_some(), "both listed");
        window.click("agent-remove-0", cx);
        window.render_frame(cx);
        window.click("settings-save", cx);
    })
    .unwrap();
    let saved = saved.borrow();
    let saved = saved.as_ref().unwrap();
    assert_eq!(saved.agents.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["codex"]);
    assert_eq!((saved.default_agent.as_str(), saved.agent.as_str()), ("codex", "codex"));
}

/// A key typed and not saved yet outlives a second look at its profile.
#[gpui_kit::test]
fn a_typed_key_outlives_another_edit(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = window(cx);
    let saved: Rc<RefCell<Option<state::Settings>>> = Rc::default();
    cx.update_window(handle, |_, window, cx| {
        let mut current = state::Settings::default();
        current.agents[0].set_env_text("SOME_API_KEY=typed-now");
        let saved = saved.clone();
        open(current, Appearance::Auto, super::AGENTS_PAGE, window, cx, move |settings, _, _, _| *saved.borrow_mut() = Some(settings));
        for id in ["agent-edit-0", "agent-save", "settings-save"] {
            window.render_frame(cx);
            window.click(id, cx);
        }
    })
    .unwrap();
    let saved = saved.borrow();
    let agent = &saved.as_ref().unwrap().agents[0];
    assert!(agent.secrets.contains("SOME_API_KEY"));
    assert_eq!(agent.typed.get("SOME_API_KEY"), Some(&Some("typed-now".to_string())));
}

/// Integrations: Global's listed with Edit and Remove; one removed is
/// gone on Save.
#[gpui_kit::test]
fn integrations_are_listed_and_removed(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = window(cx);
    let saved: Rc<RefCell<Option<state::Settings>>> = Rc::default();
    cx.update_window(handle, |_, window, cx| {
        let mut current = state::Settings::default();
        let entry = |id: &str, kind: &str, url: &str| crate::layers::Entry { id: id.into(), kind: Some(kind.into()), url: Some(url.into()), keys: Some(vec!["DEV".into()]), ..Default::default() };
        current.integrations = vec![entry("acme", "jira", "https://example.atlassian.net"), entry("gl", "gitlab", "https://gitlab.example.com")];
        let saved = saved.clone();
        open(current, Appearance::Auto, super::INTEGRATIONS_PAGE, window, cx, move |settings, _, _, _| *saved.borrow_mut() = Some(settings));
        window.render_frame(cx);
        // Under the ticket lists.
        window.scroll("ticket-list-add", ScrollDelta::Pixels(point(px(0.), px(-300.))), cx);
        window.render_frame(cx);
        assert!(window.find("integration-row-1").visible(), "both listed");
        window.click("integration-remove-0", cx);
        window.render_frame(cx);
        window.click("settings-save", cx);
    })
    .unwrap();
    let saved = saved.borrow();
    assert_eq!(saved.as_ref().unwrap().integrations.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["gl"]);
}

/// Ticket lists: listed in their order, dragged as in the sidebar (onto another's row: just before it; below the
/// last: last) and removed; one added by its dialog asks the one Jira there is. Kept on Save.
#[gpui_kit::test]
fn ticket_lists_are_added_moved_and_removed(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let handle = window(cx);
    let saved: Rc<RefCell<Option<state::Settings>>> = Rc::default();
    cx.update_window(handle, |_, window, cx| {
        let mut current = state::Settings::default();
        current.integrations = vec![crate::layers::Entry { id: "acme".into(), kind: Some("jira".into()), url: Some("https://example.atlassian.net".into()), keys: Some(vec!["DEV".into()]), ..Default::default() }];
        let list = |name: &str| state::TicketList { name: name.into(), integration: "acme".into(), query: format!("assignee = currentUser() AND labels = {name}"), ..Default::default() };
        current.ticket_lists = vec![list("a"), list("b"), list("c")];
        let saved = saved.clone();
        open(current, Appearance::Auto, super::INTEGRATIONS_PAGE, window, cx, move |settings, _, _, _| *saved.borrow_mut() = Some(settings));
        window.render_frame(cx);
        window.scroll("ticket-list-row-0", ScrollDelta::Pixels(point(px(0.), px(-300.))), cx);
        window.render_frame(cx);
        assert!(window.find("ticket-list-row-2").visible(), "all listed");
        let center = |window: &gpui_kit::Window, id: &str| window.find(gpui_kit::SharedString::from(id.to_string())).bounds().center();
        let (from, to) = (center(window, "ticket-list-row-0"), center(window, "ticket-list-row-2"));
        window.drag(from, to, cx);
        window.render_frame(cx);
        let (from, to) = (center(window, "ticket-list-row-0"), center(window, "ticket-list-end"));
        window.drag(from, to, cx);
        window.render_frame(cx);
        window.click("ticket-list-remove-1", cx);
        window.render_frame(cx);
        window.click("ticket-list-add", cx);
        window.render_frame(cx);
        window.click("ticket-list-name", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.simulate_input(handle, "Mine");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ticket-list-query", cx);
    })
    .unwrap();
    cx.simulate_input(handle, "assignee = currentUser()");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("ticket-list-save", cx);
        window.render_frame(cx);
        assert!(window.find("ticket-list-row-2").visible(), "the new one, last");
        window.click("settings-save", cx);
    })
    .unwrap();
    let saved = saved.borrow();
    let lists = &saved.as_ref().unwrap().ticket_lists;
    assert_eq!(lists.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["a", "b", "Mine"], "a before c, b last, c removed");
    assert_eq!((lists[2].integration.as_str(), lists[2].query.as_str()), ("acme", "assignee = currentUser()"));
}

/// Over a project's layer: its settings alone, the one it sets with ↺,
/// which gives it back to the layer under it; Save hands the layers on.
#[gpui_kit::test]
fn a_project_s_layer_is_set_and_reset(cx: &mut TestAppContext) {
    use crate::layers::Overrides;
    use crate::layers_ui::{Layers, ProjectDraft, Scope, SpaceDraft};
    cx.update(gpui_kit::init);
    let handle = window(cx);
    let saved: Rc<RefCell<Option<Layers>>> = Rc::default();
    let layers = Layers {
        spaces: vec![SpaceDraft { id: "w".into(), name: "Work".into(), settings: Overrides { language_servers: Some(false), ..Default::default() } }],
        projects: vec![ProjectDraft {
            path: "/w/api".into(),
            name: "api".into(),
            space: Some("w".into()),
            settings: Overrides { pull_requests: Some(false), ..Default::default() },
            team: Overrides::default(),
            chats: false,
        }],
    };
    cx.update_window(handle, |_, window, cx| {
        let saved = saved.clone();
        super::open_layered(state::Settings::default(), Appearance::Auto, super::SelectIndex { page_ix: 0, group_ix: None }, layers, Scope::Project(0), Default::default(), window, cx, move |_, _, layers, _, _| *saved.borrow_mut() = Some(layers));
        window.render_frame(cx);
        assert!(window.find("settings-layer").visible(), "the layer switch");
        assert!(window.try_find("key-row-quit").is_none(), "Global's pages are not over a project");
        window.click("reset-here", cx);
        window.render_frame(cx);
        assert!(window.try_find("reset-here").is_none(), "nothing set here any more");
        window.click("settings-save", cx);
    })
    .unwrap();
    let saved = saved.borrow();
    let saved = saved.as_ref().expect("saved");
    assert_eq!(saved.projects[0].settings, Overrides::default());
    assert_eq!(saved.spaces[0].settings.language_servers, Some(false), "the space's own untouched");
    let under = saved.under(&state::Settings::default(), Scope::Project(0));
    assert_eq!((under.values.language_servers, under.from.language_servers), (false, crate::layers::Layer::Space));
}
