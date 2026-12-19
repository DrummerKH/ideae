use super::ChatView;
use crate::acp::thread::{Entry, Permission, PermissionOption, SlashCommand, Status, Thread, Tool};
use crate::acp::wire::{HostSpec, ToHost, ToWindow};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, Entity, Keystroke, Point, TestAppContext, WeakEntity, WindowBounds, WindowOptions, px, size};

/// A chat with no host, in a window: what it is told, and what it sends.
fn chat(cx: &mut TestAppContext) -> (gpui_kit::AnyWindowHandle, Entity<ChatView>) {
    cx.update(gpui_kit::init);
    // In the app's root, its key bindings and all (Tab moves the focus).
    crate::testing::open_window(cx, |cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(900.), px(700.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| ChatView::unlinked("t".into(), HostSpec::default(), WeakEntity::new_invalid(), window, cx)))
    })
}

fn thread(status: Status, entries: Vec<Entry>) -> Thread {
    Thread { session: Some("s".into()), status, entries, commands: vec![SlashCommand { name: "review".into(), description: "Review".into() }], ..Default::default() }
}

fn press(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle, key: &'static str) {
    cx.update_window(handle, move |_, window, cx| {
        let mut stroke = Keystroke::parse(key).unwrap();
        if key.chars().count() == 1 {
            stroke.key_char = Some(key.to_string());
        }
        window.dispatch_keystroke(stroke, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn focus_prompt(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle, view: &Entity<ChatView>) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        view.read(cx).focus_handle(cx).focus(window, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// A question answered by its letter, the letter not typed; Esc stops
/// the turn.
#[gpui_kit::test]
fn a_question_is_answered_by_its_key(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let tool = Tool {
        id: "t1".into(),
        title: "Edit a.rs".into(),
        status: "pending".into(),
        permission: Some(Permission {
            request: 7,
            options: vec![PermissionOption { id: "yes".into(), name: "Allow".into(), kind: "allow_once".into() }, PermissionOption { id: "no".into(), name: "Reject".into(), kind: "reject_once".into() }],
        }),
        ..Default::default()
    };
    view.update(cx, |v, cx| v.hear(vec![ToWindow::Hello { version: crate::acp::wire::VERSION, thread: Box::new(thread(Status::Asking, vec![Entry::User { text: "fix it".into() }, Entry::Tool(tool)])) }], cx));
    focus_prompt(cx, handle, &view);
    press(cx, handle, "y");
    let (sent, typed) = view.read_with(cx, |v, cx| (v.sent.borrow().clone(), v.input.read(cx).text().to_string()));
    assert!(sent.iter().any(|m| matches!(m, ToHost::Answer { request: 7, option: Some(o) } if o == "yes")), "{sent:?}");
    assert_eq!(typed, "", "the letter answered, not typed");
    press(cx, handle, "escape");
    assert!(view.read_with(cx, |v, _| v.sent.borrow().iter().any(|m| matches!(m, ToHost::Cancel))), "Esc stops the turn");
}

/// Tab completes a command and the prompt keeps the keyboard; ↑ brings
/// the last prompt back; Ctrl+F opens the search, Esc closes it.
#[gpui_kit::test]
fn the_prompt_s_keys(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    view.update(cx, |v, cx| v.hear(vec![ToWindow::Hello { version: crate::acp::wire::VERSION, thread: Box::new(thread(Status::Done, vec![Entry::User { text: "fix it".into() }, Entry::Agent { text: "Fixed.".into() }])) }], cx));
    focus_prompt(cx, handle, &view);
    cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.input.update(cx, |i, cx| i.set_value("/rev", window, cx)))).unwrap();
    press(cx, handle, "tab");
    let (value, focused) = cx.update_window(handle, |_, window, cx| (view.read(cx).input.read(cx).text().to_string(), view.read(cx).focus_handle(cx).is_focused(window))).unwrap();
    assert_eq!((value.as_str(), focused), ("/review ", true));
    cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.input.update(cx, |i, cx| i.set_value("", window, cx)))).unwrap();
    press(cx, handle, "up");
    assert_eq!(view.read_with(cx, |v, cx| v.input.read(cx).text().to_string()), "fix it");
    press(cx, handle, if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" });
    assert!(view.read_with(cx, |v, _| v.search.is_some()), "the search opens");
    press(cx, handle, "escape");
    assert!(view.read_with(cx, |v, _| v.search.is_none()), "and closes");
}

/// Going back to a prompt's files: asked of the host, shown, confirmed.
#[gpui_kit::test]
fn files_go_back_once_confirmed(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let mut t = thread(Status::Done, vec![Entry::User { text: "fix it".into() }, Entry::Agent { text: "Fixed.".into() }]);
    t.checkpoints.insert(0, "abc".into());
    view.update(cx, |v, cx| {
        v.hear(vec![ToWindow::Hello { version: crate::acp::wire::VERSION, thread: Box::new(t) }], cx);
        v.ask_restore(0, cx);
        v.hear(vec![ToWindow::Restorable { ix: 0, files: Some(vec![('M', "a.rs".into())]) }], cx);
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("chat-restore-go", cx);
    })
    .unwrap();
    let sent = view.read_with(cx, |v, _| v.sent.borrow().clone());
    assert!(matches!(sent.as_slice(), [ToHost::Preview { ix: 0 }, ToHost::Restore { ix: 0 }]), "{sent:?}");
    assert!(view.read_with(cx, |v, _| v.restoring.is_none()));
}

/// Your prompts, listed for the Structure panel: their first lines, made
/// again when one comes, not as an answer streams; one gone to is the one in view.
#[gpui_kit::test]
fn prompts_are_listed_to_go_to(cx: &mut TestAppContext) {
    use crate::acp::thread::Op;
    let (handle, view) = chat(cx);
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    cx.update(|cx| {
        let told = told.clone();
        cx.subscribe(&view, move |_, event: &super::ChatEvent, _| {
            if matches!(event, super::ChatEvent::Prompts) {
                told.set(told.get() + 1);
            }
        })
        .detach();
    });
    let long = "An answer.\n\n".repeat(80);
    let entries = vec![Entry::User { text: "  first\nmore of it".into() }, Entry::Agent { text: long.clone() }, Entry::User { text: "second".into() }, Entry::Agent { text: long }];
    view.update(cx, |v, cx| v.hear(vec![ToWindow::Hello { version: crate::acp::wire::VERSION, thread: Box::new(thread(Status::Done, entries)) }], cx));
    let firsts = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.prompts().iter().map(|(ix, text)| (*ix, text.to_string())).collect::<Vec<_>>());
    assert_eq!(firsts(cx), vec![(0, "first".to_string()), (2, "second".to_string())]);
    assert_eq!(told.get(), 1);
    view.update(cx, |v, cx| v.hear(vec![ToWindow::Op { op: Op::Append { ix: 3, text: "more".into() } }], cx));
    assert_eq!(told.get(), 1, "an answer streaming is not a prompt");
    view.update(cx, |v, cx| v.hear(vec![ToWindow::Op { op: Op::Push { entry: Entry::User { text: "third".into() } } }], cx));
    assert_eq!(firsts(cx).last(), Some(&(4, "third".to_string())));
    assert_eq!(told.get(), 2);
    view.update(cx, |v, cx| v.show_entry(2, cx));
    cx.update_window(handle, |_, window, cx| window.render_frame(cx)).unwrap();
    assert_eq!(view.read_with(cx, |v, _| v.prompt_in_view()), Some(1));
}
