use super::{Choosing, Connect, Done};
use crate::agents::{Kind, Profile, own};
use crate::testing::model_api::{self, Reply};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, Context, TestAppContext, Window};
use ideae_core::own::providers;
use std::{cell::RefCell, rc::Rc};

/// A server of yours connected: its models listed, one chosen, the profile
/// made with its key sealed; then another provider, which never has that key.
#[gpui_kit::test]
fn a_model_is_connected(cx: &mut TestAppContext) {
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = crate::testing::fresh("own-ui");
    // SAFETY: one window's test at a time, under the lock.
    unsafe { std::env::set_var("IDEAE_STATE", dir.join("state.json")) };
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let api = model_api::start(|asked, _| {
        if asked.headers.contains("sk-right") { Reply::json(200, serde_json::json!({ "data": [{ "id": "big" }, { "id": "small" }] })) } else { Reply::json(401, serde_json::json!({ "error": { "message": "no such key" } })) }
    });
    let made: Rc<RefCell<Option<Profile>>> = Rc::default();
    let done = |made: &Rc<RefCell<Option<Profile>>>| {
        let made = made.clone();
        Box::new(move |p: Profile, _: &mut Window, _: &mut App| *made.borrow_mut() = Some(p)) as Done
    };
    let done_now = done(&made);
    let (handle, view) = crate::testing::open_window(cx, move |cx| gpui_kit::open_window(Default::default(), cx, move |window, cx| cx.new(|cx| Connect::new(None, Vec::new(), done_now, window, cx))));
    let wait = |cx: &mut TestAppContext| {
        for _ in 0..500 {
            cx.run_until_parked();
            if view.read_with(cx, |v, _| v.checking.is_none() && !v.providers.is_empty()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("no answer");
    };
    wait(cx);
    let step = |cx: &mut TestAppContext, act: &dyn Fn(&mut Connect, &mut Window, &mut Context<Connect>)| {
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |v, cx| act(v, window, cx));
            window.render_frame(cx);
        })
        .unwrap();
    };
    step(cx, &|v, window, cx| v.save(window, cx));
    assert!(view.read_with(cx, |v, _| matches!(&v.said, Some(Err(e)) if e.contains("provider"))));
    step(cx, &|v, window, cx| {
        v.set_provider(providers::CUSTOM.into(), window, cx);
        v.base.update(cx, |i, cx| i.set_value(api.base.clone(), window, cx));
        v.key.update(cx, |i, cx| i.set_value("sk-wrong", window, cx));
        v.enter(window, cx);
    });
    wait(cx);
    assert!(view.read_with(cx, |v, _| matches!(&v.said, Some(Err(_))) && v.models.is_empty()));
    step(cx, &|v, window, cx| {
        v.key.update(cx, |i, cx| i.set_value("sk-right", window, cx));
        v.enter(window, cx);
    });
    wait(cx);
    assert!(view.read_with(cx, |v, _| v.models.len() == 2 && v.choosing == Choosing::Model), "several: one is asked for");
    // One the server does not list is taken as it is typed where they are looked for.
    step(cx, &|v, window, cx| v.list.update(cx, |list, cx| list.set_query("big:cloud", window, cx)));
    cx.run_until_parked();
    step(cx, &|v, window, cx| v.look(window, cx));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| (v.model.read(cx).value().to_string(), v.choosing == Choosing::Nothing)), ("big:cloud".to_string(), true));
    step(cx, &|v, window, cx| {
        v.choosing = Choosing::Nothing;
        v.model.update(cx, |i, cx| i.set_value("small", window, cx));
        v.enter(window, cx);
    });
    let profile = made.borrow_mut().take().expect("made");
    assert_eq!((profile.kind, profile.acp, profile.name.as_str(), profile.id.as_str()), (Kind::Own, true, "ideae · my model", "ideae-my-model"));
    assert_eq!(profile.letter(), "M");
    assert!(profile.secrets.contains(own::KEY) && !serde_json::to_string(&profile).unwrap().contains("sk-right"));
    assert_eq!(profile.offered[0].values.len(), 2);
    let conn = own::connection(&profile);
    assert_eq!((conn.base.as_str(), conn.key.as_str(), conn.model.as_str()), (api.base.as_str(), "sk-right", "small"));

    let done_now = done(&made);
    let (handle, view) = crate::testing::open_window(cx, move |cx| gpui_kit::open_window(Default::default(), cx, move |window, cx| cx.new(|cx| Connect::new(Some(profile), Vec::new(), done_now, window, cx))));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |v, cx| {
            assert_eq!(v.connection(cx).key, "sk-right", "kept while nothing is typed");
            let base = v.connection(cx).base;
            v.base.update(cx, |i, cx| i.set_value("https://elsewhere.example/v1", window, cx));
            assert_eq!(v.connection(cx).key, "", "not for another address");
            v.base.update(cx, |i, cx| i.set_value(format!("{base}/chat/completions"), window, cx));
            assert_eq!(v.connection(cx).key, "sk-right");
            v.set_provider("alibaba".into(), window, cx);
            assert_eq!(v.name.read(cx).value(), "ideae · Alibaba Cloud (Qwen)", "the usual name goes with its provider");
            v.name.update(cx, |i, cx| i.set_value("Mine", window, cx));
            v.mark.update(cx, |i, cx| i.set_value("Q9", window, cx));
            v.color = 2;
            v.set_provider("deepseek".into(), window, cx);
            assert_eq!((v.connection(cx).key.as_str(), v.connection(cx).base.as_str()), ("", ""));
            v.model.update(cx, |i, cx| i.set_value("deepseek-chat", window, cx));
            v.save(window, cx);
        });
    })
    .unwrap();
    let mut profile = made.borrow_mut().take().expect("changed");
    assert_eq!(profile.name, "Mine", "a name of yours stays");
    assert_eq!((profile.letter().as_str(), profile.color), ("Q9", 2));
    assert!(profile.secrets.is_empty() && profile.offered.is_empty() && own::connection(&profile).key.is_empty());

    // A command that prints a key is given for an address as a key is.
    profile.set_env_text(&format!("{}=deepseek\n{}=$(pass show x)", own::PROVIDER, own::KEY));
    let done_now = done(&made);
    let (handle, view) = crate::testing::open_window(cx, move |cx| gpui_kit::open_window(Default::default(), cx, move |window, cx| cx.new(|cx| Connect::new(Some(profile), Vec::new(), done_now, window, cx))));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |v, cx| {
            assert!(!v.strays(cx));
            v.model.update(cx, |i, cx| i.set_value("deepseek-chat", window, cx));
            v.base.update(cx, |i, cx| i.set_value("https://elsewhere.example/v1", window, cx));
            v.check(window, cx);
            v.save(window, cx);
            assert!(v.strays(cx) && v.checking.is_none() && matches!(&v.said, Some(Err(e)) if e.contains("another address")));
        });
        assert!(made.borrow().is_none());
        // The same typed again is given for the new one.
        view.update(cx, |v, cx| v.key.update(cx, |_, cx| cx.emit(gpui_kit::component::input::InputEvent::Change)));
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.save(window, cx))).unwrap();
    assert!(made.borrow_mut().take().is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
