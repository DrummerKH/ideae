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

/// A question answered by Alt and its letter, whatever is being written; a
/// letter alone is text. Esc stops the turn.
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
            always: vec!["run git fetch *".into()],
            why: Some("The model asks you: it is a test".into()),
            until: None,
        }),
        ..Default::default()
    };
    view.update(cx, |v, cx| v.hear(vec![ToWindow::Hello { version: crate::acp::wire::VERSION, thread: Box::new(thread(Status::Asking, vec![Entry::User { text: "fix it".into() }, Entry::Tool(tool)])) }], cx));
    focus_prompt(cx, handle, &view);
    for letter in ["a", "l", "y"] {
        press(cx, handle, letter);
    }
    assert!(view.read_with(cx, |v, _| v.sent.borrow().is_empty()), "words begun answer nothing");
    press(cx, handle, "alt-y");
    let (sent, typed) = view.read_with(cx, |v, cx| (v.sent.borrow().clone(), v.input.read(cx).text().to_string()));
    assert!(sent.iter().any(|m| matches!(m, ToHost::Answer { request: 7, option: Some(o) } if o == "yes")), "{sent:?}");
    assert_eq!(typed, "aly", "what was being written stays");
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
    for key in ["/", "r", "e", "v"] {
        press(cx, handle, key);
    }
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

fn hello(cx: &mut TestAppContext, view: &Entity<ChatView>, thread: Thread) {
    view.update(cx, |v, cx| v.hear(vec![ToWindow::Hello { version: crate::acp::wire::VERSION, thread: Box::new(thread) }], cx));
}

fn draw(cx: &mut TestAppContext, handle: gpui_kit::AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx)).unwrap();
}

fn long_thread(status: Status) -> Thread {
    let mut entries = Vec::new();
    for n in 0..12 {
        entries.push(Entry::User { text: format!("question {n}") });
        entries.push(Entry::Agent { text: "An answer of some length.\n\n".repeat(12) });
    }
    thread(status, entries)
}

/// PgUp from the prompt turns the conversation's page, and what streams in
/// below leaves the place read where it is; ↓ Latest goes back to the end.
#[gpui_kit::test]
fn pages_turn_from_the_prompt(cx: &mut TestAppContext) {
    use crate::acp::thread::Op;
    let (handle, view) = chat(cx);
    hello(cx, &view, long_thread(Status::Working));
    focus_prompt(cx, handle, &view);
    let at = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.list.logical_scroll_top().item_ix, v.list.logical_scroll_top().offset_in_item, v.list.is_following_tail()));
    assert!(at(cx).2, "it follows its end");
    press(cx, handle, "pageup");
    draw(cx, handle);
    press(cx, handle, "pageup");
    draw(cx, handle);
    let read = at(cx);
    assert!(!read.2 && read.0 < 30, "{read:?}");
    // More of the last answer, and the one in view itself said anew.
    view.update(cx, |v, cx| v.hear(vec![ToWindow::Op { op: Op::Append { ix: 23, text: "more ".repeat(400) } }, ToWindow::Op { op: Op::Push { entry: Entry::Agent { text: "and more".into() } } }], cx));
    draw(cx, handle);
    assert_eq!(at(cx), read, "what is read stays in place");
    cx.update_window(handle, |_, window, cx| window.click("chat-latest", cx)).unwrap();
    draw(cx, handle);
    assert!(at(cx).2);
}

/// So do they once the conversation was clicked, in its text or beside it;
/// a letter goes to the prompt.
#[gpui_kit::test]
fn pages_turn_from_the_conversation(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    hello(cx, &view, long_thread(Status::Working));
    // Where the keyboard goes is told an active window alone.
    cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
    cx.run_until_parked();
    draw(cx, handle);
    for x in [3., 450.] {
        view.update(cx, |v, cx| v.to_end(cx));
        focus_prompt(cx, handle, &view);
        draw(cx, handle);
        let position = Point { x: px(x), y: px(200.) };
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent { button: gpui_kit::MouseButton::Left, position, click_count: 1, ..Default::default() }), cx);
            window.dispatch_event(gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent { button: gpui_kit::MouseButton::Left, position, click_count: 1, ..Default::default() }), cx);
        })
        .unwrap();
        cx.run_until_parked();
        draw(cx, handle);
        assert!(!cx.update_window(handle, |_, window, cx| view.read(cx).focus_handle(cx).is_focused(window)).unwrap(), "{x}");
        let top = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.list.logical_scroll_top().item_ix);
        let end = top(cx);
        press(cx, handle, "pageup");
        draw(cx, handle);
        press(cx, handle, "pageup");
        draw(cx, handle);
        assert!(top(cx) < end, "{x}: {} of {end}", top(cx));
        // By the wheel, the text clicked out of view: the keys are there still.
        view.update(cx, |v, cx| v.to_end(cx));
        draw(cx, handle);
        view.update(cx, |v, _| v.list.scroll_by(px(-3000.)));
        draw(cx, handle);
        press(cx, handle, "home");
        draw(cx, handle);
        assert_eq!(top(cx), 0, "{x}");
    }
    press(cx, handle, "a");
    assert_eq!(view.read_with(cx, |v, cx| v.input.read(cx).text().to_string()), "a");
}

/// What waits is listed over the prompt: sent now, taken back with its
/// text, dropped; a turn that failed can be asked again.
#[gpui_kit::test]
fn what_waits_and_what_failed(cx: &mut TestAppContext) {
    use crate::acp::thread::{Prompt, Turn};
    let (handle, view) = chat(cx);
    let mut t = thread(Status::Done, vec![Entry::User { text: "build it".into() }]);
    t.queued = vec![Prompt { text: "then this".into(), ..Default::default() }, Prompt { text: "and that".into(), ..Default::default() }];
    t.held = true;
    t.turns.insert(0, Turn { failed: true, files: vec!["/w/a.rs".into()], ..Default::default() });
    hello(cx, &view, t);
    draw(cx, handle);
    let click = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap()
    };
    click(cx, "chat-retry");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(("chat-queued-now", 1usize), cx);
        window.click(("chat-queued-change", 0usize), cx);
    })
    .unwrap();
    let sent = view.read_with(cx, |v, _| v.sent.borrow().clone());
    assert!(matches!(&sent[0], ToHost::Prompt { text, files, .. } if text == "build it" && files.len() == 1), "{sent:?}");
    assert!(matches!(&sent[1..], [ToHost::SendNow { at: 1 }, ToHost::Take { at: 0 }]), "{sent:?}");
    assert_eq!(view.read_with(cx, |v, cx| v.input.read(cx).text().to_string()), "then this");
}

/// Its host started again has what was chosen in this conversation, not
/// what the view was made with.
#[gpui_kit::test]
fn a_restart_keeps_what_was_chosen(cx: &mut TestAppContext) {
    use crate::acp::thread::ConfigOption;
    let (_, view) = chat(cx);
    let mut t = thread(Status::Done, vec![Entry::User { text: "hi".into() }]);
    t.policy = "all".into();
    t.options = vec![ConfigOption { id: "model".into(), current: "big".into(), ..Default::default() }];
    hello(cx, &view, t);
    let spec = view.update(cx, |v, _| {
        v.spec.policy = "rules".into();
        v.spec.options = vec![("model".into(), "small".into())];
        v.spec_now()
    });
    assert_eq!((spec.policy.as_str(), spec.options, spec.resume), ("all", vec![("model".to_string(), "big".to_string())], Some("s".to_string())));
}

fn step(id: &str, kind: &str, title: &str, status: &str) -> Entry {
    Entry::Tool(Tool { id: id.into(), kind: kind.into(), title: title.into(), status: status.into(), ..Default::default() })
}

/// A turn's steps are behind one line; while it works its last few are under
/// it. One that failed is behind it as the others are; what asks or is said
/// to you never is.
#[gpui_kit::test]
fn a_turn_s_steps_are_a_line(cx: &mut TestAppContext) {
    use super::Part;
    use crate::acp::thread::{Changed, FileChange, Op, Turn};
    let (handle, view) = chat(cx);
    let mut entries = vec![Entry::User { text: "fix it".into() }, Entry::Thought { text: "Hm.".into() }, Entry::Agent { text: "I look first.".into() }];
    entries.extend((0..6).map(|n| step(&format!("t{n}"), "execute", &format!("ls {n}"), if n == 0 { "failed" } else { "completed" })));
    let mut t = thread(Status::Working, entries);
    t.turns.insert(0, Turn { started: 1_000, ..Default::default() });
    hello(cx, &view, t);
    let rows = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.rows.iter().map(|r| (r.entry, r.part)).collect::<Vec<_>>(), v.list.item_count()));
    let told = |cx: &mut TestAppContext, op: Op| view.update(cx, |v, cx| v.hear(vec![ToWindow::Op { op }], cx));
    let base = vec![(0, Part::Entry), (0, Part::Head), (2, Part::Block)];
    let with = |more: &[(usize, Part)]| [base.clone(), more.to_vec()].concat();
    assert_eq!(rows(cx), (with(&[(6, Part::Entry), (7, Part::Entry), (8, Part::Entry)]), 6), "the last three, not what failed before them");
    told(cx, Op::Push { entry: step("t6", "edit", "a.rs", "in_progress") });
    assert_eq!(rows(cx), (with(&[(7, Part::Entry), (8, Part::Entry), (9, Part::Entry)]), 6));
    told(cx, Op::Push { entry: Entry::Agent { text: "Done.".into() } });
    told(cx, Op::Turn { ix: 0, turn: Turn { started: 1_000, ended: Some(844_000), changed: Some(Changed { files: vec![FileChange { status: 'M', file: "a.rs".into(), added: 2, removed: 1 }], more: 0 }), ..Default::default() } });
    told(cx, Op::Status { status: Status::Done });
    assert_eq!(rows(cx), (with(&[(10, Part::Block), (10, Part::Foot)]), 5), "over: what was said and what changed");
    let sum = view.read_with(cx, |v, _| v.sums[&0].clone());
    assert_eq!((sum.commands, sum.edits, sum.failed), (6, 1, 1));
    // Opened by its line, folded again.
    let click = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(("chat-steps", 0usize), cx);
            window.render_frame(cx);
        })
        .unwrap()
    };
    click(cx);
    assert_eq!(rows(cx).0.len(), 13, "every step: {:?}", rows(cx));
    click(cx);
    assert_eq!(rows(cx).0.len(), 5);
    // A question is shown whatever is folded, and one found by the search comes out.
    let asks = Entry::Tool(Tool { id: "q".into(), title: "rm x".into(), permission: Some(Permission { request: 1, options: Vec::new(), always: Vec::new(), why: None, until: None }), ..Default::default() });
    told(cx, Op::Push { entry: Entry::User { text: "and this".into() } });
    told(cx, Op::Push { entry: asks });
    assert_eq!(rows(cx).0.last(), Some(&(12, Part::Entry)));
    view.update(cx, |v, _| v.reveal(5));
    assert!(rows(cx).0.contains(&(5, Part::Entry)));
    assert_eq!(rows(cx).1, rows(cx).0.len());
}

/// A question with a deadline can be told to wait; a turn cut off in its
/// midst goes on, one that did nothing is only sent again.
#[gpui_kit::test]
fn a_question_waits_and_a_cut_turn_goes_on(cx: &mut TestAppContext) {
    use crate::acp::thread::Turn;
    let (handle, view) = chat(cx);
    let sent = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.sent.borrow().clone());
    let until = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64 + 150_000;
    let permission = Permission { request: 9, options: Vec::new(), always: Vec::new(), why: None, until: Some(until) };
    let asks = Entry::Tool(Tool { id: "q".into(), kind: "execute".into(), title: "rm x".into(), permission: Some(permission), ..Default::default() });
    hello(cx, &view, thread(Status::Asking, vec![Entry::User { text: "go".into() }, asks]));
    let click = |cx: &mut TestAppContext, id: gpui_kit::ElementId| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    click(cx, ("chat-answer-wait", 1usize).into());
    assert!(sent(cx).iter().any(|m| matches!(m, ToHost::Wait { request: 9 })));
    for (more, id, text) in [(vec![step("t", "execute", "ls", "failed")], "chat-continue", super::GO_ON), (Vec::new(), "chat-retry", "go")] {
        let mut t = thread(Status::Done, [vec![Entry::User { text: "go".into() }], more].concat());
        t.turns.insert(0, Turn { started: 1, ended: Some(2), failed: true, ..Default::default() });
        hello(cx, &view, t);
        click(cx, id.into());
        assert!(sent(cx).iter().any(|m| matches!(m, ToHost::Prompt { text: t, .. } if t == text)), "{id}: {:?}", sent(cx));
    }
}

/// A long output: its end, then all of it when asked.
#[gpui_kit::test]
fn an_output_is_its_end_until_asked_for(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let output = (0..40).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    let Entry::Tool(tool) = step("t", "execute", "seq", "completed") else { unreachable!() };
    hello(cx, &view, thread(Status::Done, vec![Entry::User { text: "count".into() }, Entry::Tool(Tool { output, ..tool })]));
    view.update(cx, |v, _| v.reveal(1));
    cx.update_window(handle, |_, window, cx| window.render_frame(cx)).unwrap();
    let shown = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.texts[&1].clone());
    assert!(shown(cx).starts_with("line 10\n") && shown(cx).ends_with("line 39"), "{}", shown(cx));
    cx.update_window(handle, |_, window, cx| {
        window.click(("chat-output-all", 1usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(shown(cx).starts_with("line 0\n"), "{}", shown(cx));
}

/// Everything one by one or all at once, the rows are the same.
#[gpui_kit::test]
fn rows_do_not_go_by_how_changes_come(cx: &mut TestAppContext) {
    use crate::acp::thread::Op;
    let (_, view) = chat(cx);
    let kinds = |n: usize| match n % 7 {
        0 => Entry::User { text: format!("q{n}") },
        1 | 4 => Entry::Thought { text: "t".into() },
        2 | 5 => step(&n.to_string(), "read", "a", if n % 3 == 0 { "failed" } else { "completed" }),
        3 => Entry::Agent { text: "said\n\n".repeat(400) },
        _ => Entry::Notice { text: "n".into() },
    };
    hello(cx, &view, thread(Status::Working, Vec::new()));
    for n in 0..40 {
        view.update(cx, |v, cx| v.hear(vec![ToWindow::Op { op: Op::Push { entry: kinds(n) } }], cx));
        let (one_by_one, count) = view.read_with(cx, |v, _| (v.rows.iter().map(|r| (r.entry, r.part, r.start, r.end)).collect::<Vec<_>>(), v.list.item_count()));
        view.update(cx, |v, _| v.rebuild_rows());
        let at_once = view.read_with(cx, |v, _| v.rows.iter().map(|r| (r.entry, r.part, r.start, r.end)).collect::<Vec<_>>());
        assert_eq!(one_by_one, at_once, "after {n}");
        assert_eq!(count, at_once.len());
    }
}

fn value(cx: &mut TestAppContext, view: &Entity<ChatView>) -> String {
    view.read_with(cx, |v, cx| v.input.read(cx).value().to_string())
}

/// Commands after `/`: gone through with ↑ and ↓, one taken by Enter, one
/// typed whole sent by it.
#[gpui_kit::test]
fn commands_are_offered_as_they_are_typed(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let command = |name: &str| SlashCommand { name: name.into(), description: String::new() };
    hello(cx, &view, Thread { commands: vec![command("review"), command("compact"), command("resume")], ..thread(Status::Done, Vec::new()) });
    focus_prompt(cx, handle, &view);
    for key in ["/", "r", "e"] {
        press(cx, handle, key);
    }
    draw(cx, handle);
    press(cx, handle, "down");
    press(cx, handle, "enter");
    assert_eq!(value(cx, &view), "/resume ");
    assert!(view.read_with(cx, |v, _| v.sent.borrow().is_empty() && v.suggest.is_none()), "taken, not sent");
    press(cx, handle, if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" });
    for key in ["/", "c"] {
        press(cx, handle, key);
    }
    press(cx, handle, "escape");
    assert!(view.read_with(cx, |v, _| v.suggest.is_none()), "Esc puts the list away");
    for key in ["o", "m", "p", "a", "c", "t", "enter"] {
        press(cx, handle, key);
    }
    assert!(view.read_with(cx, |v, _| v.sent.borrow().iter().any(|m| matches!(m, ToHost::Prompt { text, .. } if text == "/compact"))));
}

/// ↑ goes back through your prompts, ↓ forward; what is typed elsewhere in
/// the chat goes into the prompt.
#[gpui_kit::test]
fn prompts_of_before_come_back(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let user = |t: &str| Entry::User { text: t.into() };
    hello(cx, &view, thread(Status::Done, vec![user("first"), Entry::Agent { text: "ok".into() }, user("second")]));
    focus_prompt(cx, handle, &view);
    let mut said = Vec::new();
    for key in ["up", "up", "up", "down", "down"] {
        press(cx, handle, key);
        said.push(value(cx, &view));
    }
    assert_eq!(said, ["second", "first", "first", "second", ""]);
    press(cx, handle, "up");
    press(cx, handle, "x");
    press(cx, handle, "up");
    assert_eq!(value(cx, &view), "secondx", "changed, it is yours");
    // The search has the keyboard, then nothing in the chat but the chat.
    cx.update_window(handle, |_, window, cx| {
        let other = cx.focus_handle();
        view.update(cx, |v, cx| v.input.update(cx, |i, cx| i.set_value("", window, cx)));
        other.focus(window, cx);
        view.update(cx, |v, cx| {
            let stroke = Keystroke { key_char: Some("h".into()), ..Keystroke::parse("h").unwrap() };
            v.typed_elsewhere(&gpui_kit::KeyDownEvent { keystroke: stroke, is_held: false, prefer_character_input: false }, window, cx)
        });
    })
    .unwrap();
    assert_eq!(value(cx, &view), "h");
    assert!(cx.update_window(handle, |_, window, cx| view.read(cx).focus_handle(cx).is_focused(window)).unwrap());
}

/// Words found come out of the steps they are folded in, marked.
#[gpui_kit::test]
fn found_words_are_shown(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let Entry::Tool(tool) = step("t", "execute", "make", "completed") else { unreachable!() };
    let output = format!("needle here\n{}", "more\n".repeat(60));
    let said = Entry::Agent { text: "Look for the **Needle** in it.".into() };
    hello(cx, &view, thread(Status::Done, vec![Entry::User { text: "find".into() }, Entry::Tool(Tool { output, ..tool }), said]));
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.open_search(window, cx);
            let input = v.search.as_ref().unwrap().input.clone();
            input.update(cx, |i, cx| i.set_value("needle", window, cx));
            v.find(cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(view.read_with(cx, |v, _| v.search.as_ref().map(|s| (s.hits.clone(), s.at))), Some((vec![1, 2], 1)));
    view.update(cx, |v, cx| v.next_hit(-1, cx));
    draw(cx, handle);
    view.read_with(cx, |v, _| {
        assert!(v.rows.iter().any(|r| r.entry == 1), "its step is there");
        assert!(v.texts[&1].starts_with("needle"), "the part of its output that was cut too");
    });
}

/// Space presses a button of the conversation that has the keyboard; it scrolls only from its text.
#[gpui_kit::test]
fn space_is_a_focused_button_s(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    hello(cx, &view, long_thread(Status::Done));
    draw(cx, handle);
    let top = |cx: &mut TestAppContext| view.update(cx, |v, _| (v.list.logical_scroll_top().item_ix, v.list.logical_scroll_top().offset_in_item));
    cx.update_window(handle, |_, window, cx| {
        window.activate_window();
        let body = view.read(cx).body.clone();
        body.focus(window, cx);
    })
    .unwrap();
    press(cx, handle, "home");
    draw(cx, handle);
    let start = top(cx);
    // Past the body itself: the first thing in it Tab goes to.
    press(cx, handle, "tab");
    draw(cx, handle);
    let inside = cx.update_window(handle, |_, window, cx| { let v = view.read(cx); v.body.contains_focused(window, cx) && !v.body.is_focused(window) }).unwrap();
    assert!(inside, "a button of it");
    press(cx, handle, "space");
    draw(cx, handle);
    assert_eq!(top(cx), start, "left to the button");
    cx.update_window(handle, |_, window, cx| { let body = view.read(cx).body.clone(); body.focus(window, cx) }).unwrap();
    draw(cx, handle);
    press(cx, handle, "space");
    draw(cx, handle);
    assert_ne!(top(cx), start, "a page on");
}

/// What can be done with a prompt is inside its row, whose hover shows it, however long the prompt.
#[gpui_kit::test]
fn a_prompt_s_buttons_are_in_its_row(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let mut t = thread(Status::Done, vec![Entry::User { text: "words of a long prompt ".repeat(20) }, Entry::Agent { text: "Done.".into() }]);
    t.checkpoints.insert(0, "abc".into());
    hello(cx, &view, t);
    view.update(cx, |v, _| v.undo.insert(0, Some(11)));
    draw(cx, handle);
    let (row, buttons) = cx.update_window(handle, |_, window, _| (window.find(("chat-user-row", 0usize)).bounds(), window.find(("chat-user-actions", 0usize)).bounds())).unwrap();
    assert!(buttons.size.width > px(0.) && buttons.left() >= row.left() && buttons.right() <= row.right() && buttons.bottom() <= row.bottom(), "{buttons:?} in {row:?}");
}

/// An agent the step started is told in a turn folded to a line, a way to it.
#[gpui_kit::test]
fn an_agent_asked_is_seen(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let tool = |id: &str, title: &str, output: &str| Entry::Tool(Tool { id: id.into(), title: title.into(), about: Some("Review the change".into()), kind: "other".into(), status: "completed".into(), output: output.into(), ..Default::default() });
    let entries = vec![Entry::User { text: "q".into() }, tool("a", "ask agent", "Asked, as id 10. wait_for with id 10 gives its answer."), tool("b", "wait for", "Nothing wrong, as id 3 says."), tool("c", "mcp__ideae__ask_agent", "No question given."), Entry::Agent { text: "Done.".into() }];
    hello(cx, &view, thread(Status::Done, entries));
    draw(cx, handle);
    view.update(cx, |v, _| {
        let shown: Vec<usize> = v.rows.iter().filter(|r| r.part == super::Part::Entry && r.entry > 0).map(|r| r.entry).collect();
        assert_eq!(shown, [1], "the others are folded");
        let line = v.line(1).unwrap();
        assert_eq!((line.verb.as_deref(), line.what.as_ref()), (Some("Asked an agent"), "Review the change"));
    });
}

/// Of many files changed the first are listed, all of them on a click.
#[gpui_kit::test]
fn all_the_files_a_turn_changed_are_listed(cx: &mut TestAppContext) {
    use crate::acp::thread::{Changed, FileChange, Turn};
    let (handle, view) = chat(cx);
    let files = (0..10).map(|n| FileChange { status: 'M', file: format!("f{n}.rs"), added: 1, removed: 0 }).collect();
    let mut t = thread(Status::Done, vec![Entry::User { text: "q".into() }, Entry::Agent { text: "Done.".into() }]);
    t.turns = [(0, Turn { started: 1, ended: Some(2), changed: Some(Changed { files, more: 0 }), ..Default::default() })].into();
    hello(cx, &view, t);
    draw(cx, handle);
    let place = |cx: &mut TestAppContext| cx.update_window(handle, |_, window, _| window.find(("chat-changed-more", 0usize)).bounds().origin.y).unwrap();
    let click = |cx: &mut TestAppContext| {
        cx.update_window(handle, |_, window, cx| window.click(("chat-changed-more", 0usize), cx)).unwrap();
        cx.run_until_parked();
        draw(cx, handle);
    };
    let few = place(cx);
    click(cx);
    assert!(view.read_with(cx, |v, _| v.all_changed.contains(&0)) && place(cx) > few + px(40.), "four more lines over it");
    click(cx);
    assert_eq!(place(cx), few);
}

/// "↺" is offered where something differs from before the prompt.
#[gpui_kit::test]
fn files_go_back_only_where_some_changed(cx: &mut TestAppContext) {
    use crate::acp::thread::{Changed, FileChange, Turn};
    let (_, view) = chat(cx);
    let changed = |names: &[&str]| Turn { changed: Some(Changed { files: names.iter().map(|n| FileChange { status: 'M', file: n.to_string(), added: 1, removed: 0 }).collect(), more: 0 }), ..Default::default() };
    let user = || Entry::User { text: "q".into() };
    let mut t = thread(Status::Done, (0..4).map(|_| user()).collect());
    t.turns = [(0, Turn::default()), (1, changed(&["a", "b"])), (2, changed(&["b"])), (3, changed(&[]))].into();
    hello(cx, &view, t);
    let undo = view.read_with(cx, |v, _| (0..4).map(|ix| v.undo.get(&ix).copied()).collect::<Vec<_>>());
    assert_eq!(undo, [Some(None), Some(Some(2)), Some(Some(1)), None]);
}

/// "Always" answers once and is kept here, for the project; the agent's
/// own wider "always" is not offered.
#[gpui_kit::test]
fn always_is_kept_for_the_project(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let option = |id: &str, kind: &str| PermissionOption { id: id.into(), name: id.into(), kind: kind.into() };
    let options = vec![option("yes", "allow_once"), option("forever", "allow_always"), option("no", "reject_once")];
    let permission = Permission { request: 7, options, always: vec!["run git fetch *".into()], why: Some("The model asks you: it reaches the network".into()), until: None };
    let tool = Tool { id: "t1".into(), title: "git fetch".into(), kind: "execute".into(), status: "pending".into(), permission: Some(permission), ..Default::default() };
    view.update(cx, |v, cx| v.hear(vec![ToWindow::Hello { version: crate::acp::wire::VERSION, thread: Box::new(thread(Status::Asking, vec![Entry::User { text: "fix it".into() }, Entry::Tool(tool)])) }], cx));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find_all(("chat-answer", 17usize)).is_empty(), "the agent's always is not offered");
        window.click(("chat-always", 1usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let sent = view.read_with(cx, |v, _| v.sent.borrow().clone());
    assert!(sent.iter().any(|m| matches!(m, ToHost::Answer { request: 7, option: Some(o) } if o == "yes")), "told once: {sent:?}");
    assert!(sent.iter().any(|m| matches!(m, ToHost::Rules { always, .. } if always == &["run git fetch *"])), "and the host the rule: {sent:?}");
}

/// An agent that takes words in the midst of its turn, and goes back in
/// the conversation: a queued prompt told now, one changed in its place.
#[gpui_kit::test]
fn a_prompt_told_now_and_one_edited_in_place(cx: &mut TestAppContext) {
    let (handle, view) = chat(cx);
    let entries = || vec![Entry::User { text: "one".into() }, Entry::Agent { text: "1".into() }, Entry::User { text: "two".into() }, Entry::Agent { text: "2".into() }];
    let hello = |status, steers| {
        let queued = if status == Status::Working { vec![crate::acp::thread::Prompt { text: "and docs".into(), ..Default::default() }] } else { Vec::new() };
        ToWindow::Hello { version: crate::acp::wire::VERSION, thread: Box::new(Thread { steers, queued, ..thread(status, entries()) }) }
    };
    let frame = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            window.try_find((id, 0usize)).is_some()
        })
        .unwrap()
    };
    view.update(cx, |v, cx| v.hear(vec![hello(Status::Working, false)], cx));
    assert!(!frame(cx, "chat-queued-tell") && !frame(cx, "chat-instead"), "not of an agent that cannot");
    view.update(cx, |v, cx| v.hear(vec![hello(Status::Working, true)], cx));
    assert!(frame(cx, "chat-queued-tell") && !frame(cx, "chat-instead"), "nothing is changed under a turn");
    cx.update_window(handle, |_, window, cx| window.click(("chat-queued-tell", 0usize), cx)).unwrap();
    assert!(view.read_with(cx, |v, _| matches!(v.sent.borrow().last(), Some(ToHost::Tell { at: 0 }))));

    view.update(cx, |v, cx| v.hear(vec![hello(Status::Done, true)], cx));
    assert!(frame(cx, "chat-instead"));
    // What was being written waits aside, and is back when it is given up.
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.input.update(cx, |i, cx| i.set_value("a draft", window, cx));
            v.begin_instead(0, window, cx);
            let first = v.input.read(cx).value().to_string();
            v.begin_instead(0, window, cx);
            assert!(!first.contains("draft") && v.input.read(cx).value() == first, "one prompt, not two");
            assert!(v.escaped(window, cx) && v.instead.is_none() && v.input.read(cx).value() == "a draft");
            // What comes to the input from elsewhere meanwhile is not the edit's to lose.
            v.begin_instead(0, window, cx);
            v.put("a passage".into(), false, window, cx);
            assert!(v.input.read(cx).value().ends_with("a passage"));
            v.begin_instead(2, window, cx);
            assert_eq!(v.input.read(cx).value(), "two");
            v.take_up(crate::acp::thread::Prompt { text: "a queued one".into(), ..Default::default() }, window, cx);
            assert_eq!(v.input.read(cx).value(), "a draft\na passage\na queued one");
            v.input.update(cx, |i, cx| i.set_value("a draft", window, cx));
            // An edit whose prompt went away (a host started again) leaves the draft aside.
            v.begin_instead(0, window, cx);
            v.instead = None;
            v.begin_instead(0, window, cx);
            v.end_instead(window, cx);
            assert!(v.input.read(cx).value().starts_with("a draft\n"));
            v.input.update(cx, |i, cx| i.set_value("a draft", window, cx));
            v.begin_instead(0, window, cx);
            v.restoring = Some((0, None));
        })
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("chat-instead-cancel").is_some());
        view.update(cx, |v, cx| {
            v.input.update(cx, |i, cx| i.set_value("uno", window, cx));
            // Its turn begun by another window: kept, not sent.
            v.thread.status = Status::Working;
            v.submit(window, cx);
            assert_eq!(v.input.read(cx).text().to_string(), "uno");
            v.thread.status = Status::Done;
            // No host here: one is not started for it.
            v.asleep = false;
            v.submit(window, cx);
            assert_eq!(v.instead, None);
            assert_eq!(v.input.read(cx).value(), "a draft");
        });
    })
    .unwrap();
    let sent = view.read_with(cx, |v, _| v.sent.borrow().last().cloned());
    assert!(matches!(&sent, Some(ToHost::Instead { ix: 0, text, files_back: false, .. }) if text == "uno"), "{sent:?}");
    // The host cut it: what came after is drawn no more.
    view.update(cx, |v, cx| {
        v.hear(vec![ToWindow::Op { op: crate::acp::thread::Op::Cut { ix: 0 } }], cx);
        assert!(v.rows.is_empty() && v.prompts().is_empty() && v.restoring.is_none());
    });
}

/// A question's plan is over its chat, unfolded by a click; the task's own agent's is told to the task, which shows it.
#[gpui_kit::test]
fn a_plan_is_over_the_chat_or_the_task_s(cx: &mut TestAppContext) {
    use crate::acp::thread::PlanItem;
    let (handle, view) = chat(cx);
    let told = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let heard = told.clone();
    let _listening = cx.update(|cx| {
        cx.subscribe(&view, move |_, event: &super::ChatEvent, _| {
            if let super::ChatEvent::Plan(plan) = event {
                heard.borrow_mut().push(plan.len());
            }
        })
    });
    let item = |text: &str, status: &str| PlanItem { text: text.into(), status: status.into() };
    let entries = vec![Entry::User { text: "go".into() }, Entry::Plan { items: vec![item("one", "completed"), item("two", "in_progress")] }];
    hello(cx, &view, thread(Status::Working, entries));
    cx.run_until_parked();
    assert_eq!(*told.borrow(), [2], "one kept while no window listened is told");
    draw(cx, handle);
    cx.update_window(handle, |_, window, cx| window.click("plan-line", cx)).unwrap();
    draw(cx, handle);
    cx.update_window(handle, |_, window, _| assert!(window.try_find("plan-bar-steps").is_some(), "its steps under the line")).unwrap();
    view.update(cx, |v, cx| {
        v.of_task = true;
        cx.notify();
    });
    draw(cx, handle);
    cx.update_window(handle, |_, window, _| assert!(window.try_find("plan-line").is_none(), "the task's bar has it")).unwrap();
}
