use std::{cell::RefCell, rc::Rc};

use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
#[cfg_attr(not(unix), allow(unused_imports))]
use gpui_kit::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, Menu, Modifiers, MouseButton, ParentElement as _,
    Point, Render, Styled as _, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size,
};

use super::{OnTask, OpenMenuBar, Shown};
use crate::commands::{InHand, TaskCommand};

struct Root {
    bar: Entity<AppMenuBar>,
    focus: FocusHandle,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.focus).child(div().h(px(32.)).child(self.bar.clone()))
    }
}

type Sent = Rc<RefCell<Vec<TaskCommand>>>;

/// A window with the bar over the given state; the task items it sends, kept.
fn open(cx: &mut TestAppContext, shown: Shown, collapsed: bool) -> (gpui_kit::AnyWindowHandle, Entity<AppMenuBar>, Sent) {
    cx.update(gpui_kit::init);
    let sent: Sent = Rc::default();
    let (window, root) = crate::testing::open_window(cx, |cx| {
        let kept = sent.clone();
        cx.on_action(move |a: &OnTask, _| kept.borrow_mut().push(a.0));
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(700.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, move |window, cx| {
            let made = AppMenuBar::with_source(Rc::new(move |_, _| super::menus(shown.clone()).into_iter().map(Menu::owned).collect()), window, cx);
            made.update(cx, |b, cx| b.set_collapsed(collapsed, cx));
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                Root { bar: made, focus }
            })
        })
    });
    let bar = cx.read(|cx| root.read(cx).bar.clone());
    (window, bar, sent)
}

fn task() -> InHand {
    InHand { main: true, remote: false, side: false, chat: false, ready: true, grouped: false, starred: false, review: false, open: true, agent: true, agent_ended: false, closable: true, file: false, back: false, forward: false, reopen: false, servers: false, services: false, services_running: false, services_waiting: false, git: [true; 9], front: None, panels: [false; 8] }
}

fn click_label(window: &mut Window, label: &str, cx: &mut gpui_kit::App) {
    let at = window.find_by_label(label).bounds().center();
    window.pointer_move(at, None, cx);
    window.pointer_down(at, MouseButton::Left, cx);
    window.pointer_up(at, MouseButton::Left, cx);
}

/// ☰ opens the bar on its first menu; another name hovered opens that one;
/// an item sends its action and the bar is ☰ again; a grey one does nothing.
#[gpui_kit::test]
fn the_bar_opens_and_sends(cx: &mut TestAppContext) {
    let (handle, bar, sent) = open(cx, Shown { task: Some(task()), projects: true, ..Default::default() }, true);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("app-menu-bar").is_none(), "collapsed, only ☰");
        window.click("app-menu", cx);
        window.render_frame(cx);
        assert!(window.try_find("menu-Help").is_some(), "the names, in place of ☰");
        assert!(window.try_find_by_label("New Task…").is_some(), "File is open");

        window.hover("menu-Task", cx);
        window.render_frame(cx);
        assert!(window.try_find_by_label("New Task…").is_none() && window.try_find_by_label("Star Task").is_some(), "Task, by the pointer");

        // The main thread is not archived.
        click_label(window, "Archive Task", cx);
        window.render_frame(cx);
        assert!(sent.borrow().is_empty() && bar.read(cx).is_open(), "a grey item does nothing");

        click_label(window, "Star Task", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(*sent.borrow() == [TaskCommand::Star]);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(!bar.read(cx).is_open() && window.try_find("app-menu").is_some(), "back to ☰");
    })
    .unwrap();
}

/// Esc closes the menu; with the bar always shown, the names stay.
#[gpui_kit::test]
fn escape_closes_and_the_names_stay_when_shown(cx: &mut TestAppContext) {
    let (handle, bar, _) = open(cx, Shown::default(), false);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("app-menu").is_none() && window.try_find("menu-File").is_some(), "shown without a click");
        window.click("menu-Git", cx);
        window.render_frame(cx);
        // Nothing in hand: git has nothing to act on.
        click_label(window, "Push", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        assert!(bar.read(cx).is_open(), "a grey item leaves the menu open");
        window.press("right", cx);
        window.render_frame(cx);
        assert!(window.try_find_by_label("Minimize").is_some(), "Right moves to Window");
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(!bar.read(cx).is_open() && window.try_find("menu-File").is_some(), "closed, the names still there");
    })
    .unwrap();
}

/// Alt pressed and let go alone opens the bar; Alt with a key does not.
#[gpui_kit::test]
fn alt_alone_opens_it(cx: &mut TestAppContext) {
    let (handle, bar, _) = open(cx, Shown::default(), true);
    cx.update(|cx| {
        cx.bind_keys([super::alt_alone()]);
        cx.on_action(|_: &OpenMenuBar, cx| super::toggle_bar(cx));
        cx.set_global(super::Bar(bar.clone()));
        cx.set_global(super::Target { window: handle, workspace: gpui_kit::WeakEntity::new_invalid() });
    });
    let alt = Modifiers { alt: true, ..Default::default() };
    cx.update_window(handle, |_, window, cx| {
        window.change_modifiers(alt, cx);
        window.key_down("alt-j", false, cx);
        window.key_up("alt-j", cx);
        window.change_modifiers(Modifiers::default(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!cx.read(|cx| bar.read(cx).is_open()), "Alt+J is J's");
    cx.update_window(handle, |_, window, cx| {
        window.change_modifiers(alt, cx);
        window.change_modifiers(Modifiers::default(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| bar.read(cx).is_open()), "Alt alone opens it");
}
