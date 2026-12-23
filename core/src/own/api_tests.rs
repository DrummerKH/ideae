use super::super::Connection;
use super::super::fake::{self, Reply};
use super::*;

fn link(wire: Wire, base: &str, provider: &str) -> Link {
    let mut link = Link::new(&Connection { provider: provider.into(), base: base.into(), key: "k".into(), ..Default::default() }).unwrap();
    link.wire = wire;
    link
}

fn spec() -> Vec<Spec> {
    vec![Spec { name: "shell".into(), about: "runs".into(), takes: json!({ "type": "object" }) }]
}

fn user(text: &str) -> Msg {
    Msg::User { text: text.into(), images: Vec::new() }
}

fn result(id: &str, text: &str) -> Msg {
    Msg::Results(vec![CallResult { id: id.into(), text: text.into(), ..Default::default() }])
}

/// What it said, and the pieces as they came: words, `~thoughts`, `!calls`.
fn talked(link: &Link, model: &str, msgs: &[Msg], without: &Without) -> Result<(Said, End, String), Failure> {
    let info = Model { efforts: vec!["low".into()], price: Some([1.0, 2.0, 0.1, 0.0]), ..Default::default() };
    let specs = spec();
    let ask = Ask { link, model, info: &info, effort: "low", system: "SYS", tools: &specs, msgs, most: 1000, session: "s" };
    let mut shown = String::new();
    let (said, end) = talk(&ask, without, &Stop::default(), &mut |p| match p {
        Piece::Text(t) => shown.push_str(t),
        Piece::Thought(t) => shown.push_str(&format!("~{t}")),
        Piece::Call(t) => shown.push_str(&format!("!{t}")),
    })?;
    Ok((said, end, shown))
}

#[test]
fn a_chat_is_read_and_sent_back_as_it_was_said() {
    let api = fake::start(|_, n| match n {
        0 => Reply::events(vec![
            json!({ "choices": [{ "delta": { "role": "assistant", "content": "", "reasoning_content": "hm" } }] }),
            json!({ "choices": [{ "delta": { "content": "Look" } }] }),
            json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "a", "function": { "name": "shell", "arguments": "{\"command\":" }, "extra_content": { "google": { "thought_signature": "S" } } }] } }] }),
            json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "arguments": "\"ls\"}" } }, { "index": 1, "id": "a", "function": { "name": "shell", "arguments": "{bad" } }] } }] }),
            fake::end("tool_calls"),
        ]),
        _ => Reply::says("ok"),
    });
    let deepseek = link(Wire::Chat, &api.base, "deepseek");
    let (said, end, shown) = talked(&deepseek, "m", &[user("a"), user("b")], &Without::default()).unwrap();
    assert_eq!((end, shown.as_str()), (End::Calls, "~hmLook!shell!shell"));
    assert_eq!(said.calls[0].args, "{\"command\":\"ls\"}");
    assert_ne!(said.calls[0].id, said.calls[1].id, "two calls of one id are told apart");
    assert_eq!(said.used, Used { input: 40, cached: 60, kept: 0, output: 10, cost: Some((40.0 + 60.0 * 0.1 + 20.0) / 1e6) });

    let msgs = [user("a"), Msg::Said(said.clone()), result("a", "files")];
    talked(&deepseek, "m", &msgs, &Without::default()).unwrap();
    talked(&deepseek, "other", &msgs, &Without::default()).unwrap();
    let asked = api.bodies();
    assert_eq!(asked[0]["messages"][1], json!({ "role": "user", "content": "a\n\nb" }), "two of yours in a row are one");
    assert_eq!(asked[0]["reasoning_effort"], "low");
    let same = &asked[1]["messages"][2];
    assert_eq!((&same["reasoning_content"], &same["tool_calls"][0]["extra_content"]["google"]["thought_signature"]), (&json!("hm"), &json!("S")));
    assert!(same["tool_calls"][1]["function"]["arguments"].as_str().unwrap().contains("INVALID_JSON"));
    let foreign = &asked[2]["messages"][2];
    assert_eq!((&foreign["reasoning_content"], &foreign["tool_calls"][0]["extra_content"]), (&json!(""), &Value::Null), "another model is not given its thoughts");
}

#[test]
fn thoughts_in_tags_are_told_from_words() {
    let read = |pieces: &[&str]| {
        let (mut tags, mut words, mut thought) = (Tags::default(), String::new(), String::new());
        for p in pieces {
            tags.feed(p, &mut words, &mut |p| {
                if let Piece::Thought(t) = p {
                    thought.push_str(t)
                }
            });
        }
        tags.end(&mut words);
        (thought, words)
    };
    assert_eq!(read(&["<thi", "nk>дума", "ю</th", "ink>\n\nОт", "вет"]), ("думаю".into(), "Ответ".into()));
    assert_eq!(read(&["a <think> b"]), (String::new(), "a <think> b".into()));
    assert_eq!(read(&["<th"]), (String::new(), "<th".into()));
}

#[test]
fn claude_is_asked_in_its_own_form() {
    let api = fake::start(|_, n| match n {
        0 => Reply::events(vec![
            json!({ "type": "message_start", "message": { "usage": { "input_tokens": 5, "cache_read_input_tokens": 7, "cache_creation_input_tokens": 3, "output_tokens": 1 } } }),
            json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "", "signature": "" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": "hm" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "signature_delta", "signature": "SIG" } }),
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } }),
            json!({ "type": "content_block_start", "index": 2, "content_block": { "type": "tool_use", "id": "tu", "name": "shell", "input": {} } }),
            json!({ "type": "content_block_delta", "index": 2, "delta": { "type": "input_json_delta", "partial_json": "{\"command\":" } }),
            json!({ "type": "content_block_delta", "index": 2, "delta": { "type": "input_json_delta", "partial_json": "\"ls\"}" } }),
            json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 9 } }),
            json!({ "type": "message_stop" }),
        ]),
        _ => Reply::events(vec![json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": {} })]),
    });
    let claude = link(Wire::Messages, &api.base, "anthropic");
    let (said, end, shown) = talked(&claude, "m", &[user("a")], &Without::default()).unwrap();
    assert_eq!((end, shown.as_str(), said.used.held()), (End::Calls, "~hm!shell", 24));
    assert_eq!(said.raw, json!([{ "type": "thinking", "thinking": "hm", "signature": "SIG" }, { "type": "tool_use", "id": "tu", "name": "shell", "input": { "command": "ls" } }]), "an empty text is not taken back");

    let failed = Msg::Results(vec![CallResult { id: "tu".into(), text: String::new(), failed: true, images: Vec::new() }]);
    let msgs = [user("a"), Msg::Said(said.clone()), failed];
    talked(&claude, "m", &msgs, &Without::default()).unwrap();
    talked(&claude, "other", &msgs, &Without::default()).unwrap();
    let asked = api.asked();
    assert_eq!(asked[0].path, "/v1/messages");
    assert!(asked[0].headers.contains("x-api-key: k") && asked[0].headers.contains("anthropic-version: 2026-10-21"));
    let body = &asked[0].body;
    assert_eq!((&body["thinking"]["type"], &body["output_config"]["effort"], &body["temperature"]), (&json!("adaptive"), &json!("low"), &Value::Null));
    assert!(body["system"][0]["cache_control"].is_object() && body["tools"][0]["eager_input_streaming"] == true);
    let again = &asked[1].body["messages"];
    assert_eq!(again[1]["content"], said.raw);
    assert_eq!((&again[2]["content"][0]["is_error"], &again[2]["content"][0]["content"][0]["text"]), (&json!(true), &json!("(empty)")));
    assert_eq!(asked[2].body["messages"][1]["content"].as_array().unwrap().len(), 1, "another model's thinking is left out");
}

#[test]
fn gpt_is_asked_in_its_own_form() {
    let call = json!({ "type": "function_call", "id": "fc", "call_id": "c1", "name": "shell", "arguments": "{\"command\":\"ls\"}" });
    let thought = json!({ "type": "reasoning", "id": "rs", "encrypted_content": "E", "summary": [] });
    let items = [thought.clone(), call.clone()];
    let api = fake::start(move |_, n| match n {
        0 => Reply::events(vec![
            json!({ "type": "response.reasoning_summary_text.delta", "delta": "hm" }),
            json!({ "type": "response.output_item.added", "output_index": 1, "item": { "type": "function_call", "name": "shell" } }),
            json!({ "type": "response.output_item.done", "output_index": 0, "item": items[0] }),
            json!({ "type": "response.output_item.done", "output_index": 1, "item": items[1] }),
            json!({ "type": "response.completed", "response": { "usage": { "input_tokens": 100, "input_tokens_details": { "cached_tokens": 60 }, "output_tokens": 10 } } }),
        ]),
        1 => Reply::events(vec![json!({ "type": "response.failed", "response": { "error": { "code": "server_error", "message": "oops" } } })]),
        _ => Reply::json(400, json!({ "error": { "message": "Unsupported parameter: 'reasoning.summary'", "code": "unsupported_parameter" } })),
    });
    let gpt = link(Wire::Responses, &api.base, "openai");
    let (said, end, shown) = talked(&gpt, "m", &[user("a")], &Without::default()).unwrap();
    assert_eq!((end, shown.as_str(), said.used.input, said.used.cached), (End::Calls, "~hm!shell", 40, 60));
    let msgs = [user("a"), Msg::Said(said), result("c1", "files")];
    assert_eq!(talked(&gpt, "m", &msgs, &Without::default()).unwrap_err().kind, Kind::Busy);
    let mut without = Without::default();
    let refused = talked(&gpt, "m", &msgs, &without).unwrap_err();
    assert!(without.learn(&refused).is_some() && without.learn(&refused).is_none(), "a field refused is left out, once");
    let _ = talked(&gpt, "m", &msgs, &without);
    let asked = api.bodies();
    assert_eq!((&asked[1]["input"][1], &asked[1]["input"][2]), (&thought, &call));
    assert_eq!(asked[1]["input"][3], json!({ "type": "function_call_output", "call_id": "c1", "output": "files" }));
    assert_eq!((&asked[0]["store"], &asked[0]["reasoning"]["summary"], &asked[3]["reasoning"]["summary"]), (&json!(false), &json!("auto"), &Value::Null));
}

/// Servers of one's own: an answer whole though a stream was asked for,
/// one number for two calls, no word of what was used.
#[test]
fn servers_that_do_it_their_way() {
    let call = |id: &str, name: &str, args: &str| json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": id, "function": { "name": name, "arguments": args } }] } }] });
    let more = |args: &str| json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "arguments": args } }] } }] });
    let calls = vec![call("a", "read", "{\"path\":"), more("\"x\"}"), call("b", "shell", "{"), more("}"), json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] })];
    let api = fake::start(move |_, n| match n {
        0 => Reply::json(200, json!({ "choices": [{ "message": { "role": "assistant", "content": "whole" }, "finish_reason": "stop" }], "usage": { "prompt_tokens": 7, "completion_tokens": 1 } })),
        1 => Reply::events(calls.clone()),
        2 => Reply::json(200, json!({ "choices": [{ "message": { "tool_calls": [{ "function": { "name": "read", "arguments": "{}" } }, { "function": { "name": "shell", "arguments": "{}" } }] }, "finish_reason": "tool_calls" }] })),
        _ => Reply::json(200, json!({ "detail": "no such thing" })),
    });
    let custom = link(Wire::Chat, &api.base, "custom");
    let (said, end, shown) = talked(&custom, "m", &[user("a")], &Without::default()).unwrap();
    assert_eq!((said.text.as_str(), end, shown.contains("whole"), said.used.held()), ("whole", End::Done, true, 8));
    let (said, ..) = talked(&custom, "m", &[user("a")], &Without::default()).unwrap();
    let made: Vec<(&str, &str)> = said.calls.iter().map(|c| (c.name.as_str(), c.args.as_str())).collect();
    assert_eq!(made, [("read", "{\"path\":\"x\"}"), ("shell", "{}")]);
    let priced = Model { price: Some([1.0; 4]), ..Default::default() };
    assert_eq!((said.used.priced(&priced).cost, Used { input: 1_000_000, ..Default::default() }.priced(&priced).cost), (None, Some(1.0)), "not known is not free");
    let (said, ..) = talked(&custom, "m", &[user("a")], &Without::default()).unwrap();
    assert_eq!(said.calls.iter().map(|c| (c.name.as_str(), c.args.as_str())).collect::<Vec<_>>(), [("read", "{}"), ("shell", "{}")], "neither numbered nor named");
    assert!(talked(&custom, "m", &[user("a")], &Without::default()).is_err());
}

#[test]
fn an_answer_cut_off_is_no_answer() {
    let api = fake::start(|_, n| match n {
        0 => Reply { status: 200, events: vec![json!({ "choices": [{ "delta": { "content": "Hal" } }] })], broken: true, ..Default::default() },
        1 => Reply::events(vec![json!({ "choices": [{ "delta": { "content": "Hal" } }] })]),
        _ => Reply::events(vec![json!({ "error": { "code": 502, "message": "upstream" } })]),
    });
    let custom = link(Wire::Chat, &api.base, "custom");
    for kind in [Kind::Network, Kind::Network, Kind::Busy] {
        assert_eq!(talked(&custom, "m", &[user("a")], &Without::default()).unwrap_err().kind, kind);
    }
}
