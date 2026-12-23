//! One conversation asked for in three forms: chat completions, Anthropic's
//! messages, OpenAI's responses. What a model said is kept as its API gave
//! it (`raw`) and sent back so to the same model, its thinking with it;
//! another model is given its words and calls alone.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::catalogue::Model;
use super::http::{Failure, Kind, Stop};
use super::providers::{self, Link, Thinks};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Wire {
    #[default]
    Chat,
    Messages,
    Responses,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Spec {
    pub name: String,
    pub about: String,
    pub takes: Value,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Picture {
    pub mime: String,
    /// The file it is kept in.
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// As the model wrote it: JSON, if it did so well.
    pub args: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct CallResult {
    pub id: String,
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Picture>,
}

/// What a model said in one answer.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Said {
    /// The model that said it, as [`by`] names it; empty: cut off, its raw form is not whole.
    pub by: String,
    pub text: String,
    pub calls: Vec<Call>,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub raw: Value,
    pub used: Used,
}

/// Tokens of one answer; `cost` in dollars, where it is known.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Used {
    /// Read anew, neither from the cache nor put there.
    pub input: u64,
    pub cached: u64,
    pub kept: u64,
    pub output: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<f64>,
}

impl Used {
    /// What the conversation takes of the model after it.
    pub fn held(&self) -> u64 {
        self.input + self.cached + self.kept + self.output
    }

    /// Its cost by the model's price; none when no tokens were told: an
    /// answer nothing is known of was not free.
    pub(super) fn priced(mut self, model: &Model) -> Used {
        if self.held() == 0 {
            return Used::default();
        }
        if let (None, Some([input, output, cached, kept])) = (self.cost, model.price) {
            let of = |n: u64, price: f64| n as f64 * price / 1e6;
            self.cost = Some(of(self.input, input) + of(self.output, output) + of(self.cached, cached) + of(self.kept, kept));
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    User { text: String, images: Vec<Picture> },
    Said(Said),
    Results(Vec<CallResult>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Done,
    Calls,
    /// Cut at the most it may write.
    Length,
    Refused,
}

pub enum Piece<'a> {
    Text(&'a str),
    Thought(&'a str),
    /// A call begun: what it is for is not known yet.
    Call(&'a str),
}

pub struct Ask<'a> {
    pub link: &'a Link,
    pub model: &'a str,
    pub info: &'a Model,
    pub effort: &'a str,
    pub system: &'a str,
    pub tools: &'a [Spec],
    pub msgs: &'a [Msg],
    /// The most it may write.
    pub most: u64,
    /// The conversation, for a cache that goes by its name.
    pub session: &'a str,
}

/// A model as one's own words are known by.
pub fn by(link: &Link, model: &str) -> String {
    // An address of your own may be told to speak another API: that one's words are not this one's.
    format!("{}/{:?}/{model}", link.provider, link.wire)
}

/// What a server did not take, left out from then on.
#[derive(Default, Debug)]
pub struct Without(Vec<&'static str>);

/// Fields a server may not know, with what its refusal says of them.
const OPTIONAL: &[(&str, &[&str])] = &[
    ("reasoning_effort", &["reasoning_effort", "reasoning effort", "output_config", "effort"]),
    ("summary", &["reasoning.summary", "reasoning summar"]),
    ("thinking_back", &["thinking block", "thinking` block", "signature", "encrypted content", "encrypted_content", "reasoning item", "type 'reasoning'"]),
    ("thinking", &["thinking"]),
    ("reasoning_back", &["reasoning_content", "reasoning_details", "'reasoning'", "\"reasoning\"", "extra_content"]),
    ("stream_options", &["stream_options"]),
    ("max", &["max_tokens", "max_completion_tokens", "max_output_tokens"]),
    ("eager", &["eager_input_streaming"]),
    ("cache", &["cache_control", "prompt_cache_key"]),
    ("tool_stream", &["tool_stream"]),
    ("images", &["image"]),
];

impl Without {
    fn has(&self, what: &str) -> bool {
        self.0.contains(&what)
    }

    /// Learns from a refusal what to leave out; None: it says nothing that could be.
    pub fn learn(&mut self, failure: &Failure) -> Option<&'static str> {
        if failure.kind != Kind::Bad {
            return None;
        }
        let said = failure.said.to_lowercase();
        // A thought that must come back is no reason to leave thoughts out.
        if said.contains("must be passed back") || said.contains("is missing") {
            return None;
        }
        let found = OPTIONAL.iter().find(|(what, words)| !self.has(what) && words.iter().any(|w| said.contains(w)));
        let (what, _) = found?;
        self.0.push(what);
        Some(what)
    }
}

/// Asks, and tells each piece as it comes.
pub fn talk(ask: &Ask, without: &Without, stop: &Stop, on: &mut dyn FnMut(Piece)) -> Result<(Said, End), Failure> {
    let (path, body) = match ask.link.wire {
        Wire::Chat => ("chat/completions", chat_body(ask, without)),
        Wire::Messages => ("messages", messages_body(ask, without)),
        Wire::Responses => ("responses", responses_body(ask, without)),
    };
    let mut answer: Box<dyn Reads> = match ask.link.wire {
        Wire::Chat => Box::new(ChatRead::default()),
        Wire::Messages => Box::new(MessagesRead::default()),
        Wire::Responses => Box::new(ResponsesRead::default()),
    };
    let mut got = false;
    ask.link.client.stream(&format!("{}/{path}", ask.link.base), &ask.link.headers(), &body, stop, &mut |event| {
        got = true;
        answer.event(event, on)
    })?;
    if !got || !answer.whole() {
        return Err(if stop.stopped() { Failure::new(Kind::Stopped, "stopped") } else { Failure::new(Kind::Network, "the answer broke off") });
    }
    let (mut said, end) = answer.end();
    said.by = by(ask.link, ask.model);
    said.used = said.used.priced(ask.info);
    // Some end "stop" with calls made all the same.
    let end = if end == End::Done && !said.calls.is_empty() { End::Calls } else { end };
    Ok((said, end))
}

/// Reads an answer's events into what was said.
trait Reads {
    fn event(&mut self, event: &Value, on: &mut dyn FnMut(Piece)) -> Result<bool, Failure>;
    /// Its end was told, not only its connection closed.
    fn whole(&self) -> bool;
    fn end(self: Box<Self>) -> (Said, End);
}

fn failed(event: &Value) -> Option<Failure> {
    event.get("error").filter(|e| !e.is_null()).map(|_| super::http::refused(200, &event.to_string(), None))
}

fn text<'a>(v: &'a Value, at: &str) -> &'a str {
    v.pointer(at).and_then(Value::as_str).unwrap_or_default()
}

fn text_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn number(v: &Value, at: &str) -> u64 {
    v.pointer(at).and_then(Value::as_u64).unwrap_or(0)
}

/// Arguments as an object: what is not one is told as it was written, so
/// that what is sent back is JSON whatever the model wrote.
pub fn object(args: &str) -> Value {
    if args.trim().is_empty() {
        return json!({});
    }
    match serde_json::from_str::<Value>(args) {
        Ok(v @ Value::Object(_)) => v,
        _ => json!({ "INVALID_JSON": args }),
    }
}

fn valid(args: &str) -> String {
    match serde_json::from_str::<Value>(args) {
        Ok(Value::Object(_)) => args.to_string(),
        _ => object(args).to_string(),
    }
}

/// A call's id as another API takes it.
fn foreign_id(link: &Link, id: &str) -> String {
    if link.provider == "mistral" {
        // Nine letters and digits, no other.
        return format!("{:016x}", crate::paths::stable_hash(id.as_bytes())).chars().take(9).collect();
    }
    let plain: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).take(64).collect();
    if plain.is_empty() { "call".into() } else { plain }
}

fn picture(picture: &Picture) -> Option<String> {
    use base64::Engine as _;
    Some(base64::engine::general_purpose::STANDARD.encode(std::fs::read(&picture.path).ok()?))
}

fn data_url(p: &Picture) -> Option<String> {
    Some(format!("data:{};base64,{}", p.mime, picture(p)?))
}

const NO_PICTURES: &str = "[a picture was here; this model takes none]";

// ------------------------------------------------------ chat completions

fn chat_body(ask: &Ask, without: &Without) -> Value {
    let me = by(ask.link, ask.model);
    let pictures = ask.info.images && !without.has("images");
    let mut messages = vec![json!({ "role": "system", "content": ask.system })];
    let user = |messages: &mut Vec<Value>, text: &str, images: &[Picture]| {
        // Two of yours in a row are one: some templates take turns strictly.
        if let Some(last) = messages.last_mut().filter(|m| m["role"] == "user" && m["content"].is_string() && images.is_empty()) {
            last["content"] = json!(format!("{}\n\n{text}", last["content"].as_str().unwrap_or_default()));
            return;
        }
        let content = if images.is_empty() {
            json!(text)
        } else if !pictures {
            json!(format!("{text}\n{NO_PICTURES}"))
        } else {
            let shown = images.iter().filter_map(|i| Some(json!({ "type": "image_url", "image_url": { "url": data_url(i)? } })));
            Value::Array(std::iter::once(json!({ "type": "text", "text": text })).chain(shown).collect())
        };
        messages.push(json!({ "role": "user", "content": content }));
    };
    let mut foreign = false;
    for msg in ask.msgs {
        match msg {
            Msg::User { text, images } => user(&mut messages, text, images),
            Msg::Said(said) => {
                foreign = said.by != me || said.raw.is_null();
                let mut message = if foreign {
                    let mut m = json!({ "role": "assistant", "content": said.text });
                    if !said.calls.is_empty() {
                        m["tool_calls"] = said.calls.iter().map(|c| json!({ "id": foreign_id(ask.link, &c.id), "type": "function", "function": { "name": c.name, "arguments": valid(&c.args) } })).collect();
                    }
                    m
                } else {
                    said.raw.clone()
                };
                if without.has("reasoning_back") {
                    if let Some(m) = message.as_object_mut() {
                        ["reasoning_content", "reasoning", "reasoning_details"].iter().for_each(|k| {
                            m.remove(*k);
                        });
                    }
                } else if matches!(ask.link.thinks, Thinks::DeepSeek | Thinks::Kimi) && message.get("reasoning_content").is_none() && !ask.tools.is_empty() {
                    // With tools they refuse a conversation in which one of its answers has none.
                    message["reasoning_content"] = json!("");
                }
                messages.push(message);
            }
            Msg::Results(results) => {
                for r in results {
                    let id = if foreign { foreign_id(ask.link, &r.id) } else { r.id.clone() };
                    messages.push(json!({ "role": "tool", "tool_call_id": id, "content": r.text }));
                }
                let images: Vec<Picture> = results.iter().flat_map(|r| r.images.clone()).collect();
                if !images.is_empty() && pictures {
                    // A tool's result is text alone here: what it showed comes after it.
                    user(&mut messages, "The pictures read:", &images);
                }
            }
        }
    }
    let mut body = json!({ "model": ask.model, "messages": messages, "stream": true });
    if !without.has("stream_options") {
        body["stream_options"] = json!({ "include_usage": true });
    }
    if !without.has("max") {
        body["max_tokens"] = json!(ask.most);
    }
    if !ask.tools.is_empty() {
        body["tools"] = ask.tools.iter().map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.about, "parameters": t.takes } })).collect();
    }
    let effort = if without.has("reasoning_effort") { "" } else { ask.effort };
    providers::dress(&mut body, ask.link, ask.info, ask.model, effort);
    if let Some(body) = body.as_object_mut() {
        for (field, what) in [("thinking", "thinking"), ("tool_stream", "tool_stream")] {
            if without.has(what) || (field == "tool_stream" && ask.tools.is_empty()) {
                body.remove(field);
            }
        }
    }
    body
}

#[derive(Default)]
struct ChatRead {
    text: String,
    /// What was thought, by the field it came in.
    thought: BTreeMap<&'static str, String>,
    details: Vec<Value>,
    calls: BTreeMap<u64, (Call, Option<Value>)>,
    /// Where the calls of a number go, when a server gives one number to two.
    moved: BTreeMap<u64, u64>,
    used: Used,
    end: Option<String>,
    tags: Tags,
}

impl Reads for ChatRead {
    fn event(&mut self, event: &Value, on: &mut dyn FnMut(Piece)) -> Result<bool, Failure> {
        if let Some(failure) = failed(event) {
            return Err(failure);
        }
        let usage = event.get("usage").filter(|u| u.is_object()).or_else(|| event.pointer("/choices/0/usage").filter(|u| u.is_object())).or_else(|| event.pointer("/x_groq/usage"));
        if let Some(u) = usage {
            let all = number(u, "/prompt_tokens");
            let cached = number(u, "/prompt_tokens_details/cached_tokens").max(number(u, "/prompt_cache_hit_tokens")).max(number(u, "/cached_tokens")).min(all);
            let kept = number(u, "/prompt_tokens_details/cache_write_tokens").max(number(u, "/prompt_tokens_details/cache_creation_input_tokens")).min(all - cached);
            // Google counts what was thought beside what was written.
            let output = number(u, "/completion_tokens").max(number(u, "/total_tokens").saturating_sub(all));
            self.used = Used { input: all - cached - kept, cached, kept, output, cost: u.get("cost").and_then(Value::as_f64) };
        }
        let Some(choice) = event.pointer("/choices/0") else { return Ok(true) };
        // Whole at once, from a server that does not stream.
        let delta = choice.get("delta").or_else(|| choice.get("message")).unwrap_or(&Value::Null);
        for field in ["reasoning_content", "reasoning"] {
            if let Some(t) = delta.get(field).and_then(Value::as_str).filter(|t| !t.is_empty()) {
                // OpenRouter tells the same in both.
                if field == "reasoning" && self.thought.contains_key("reasoning_content") {
                    continue;
                }
                self.thought.entry(field).or_default().push_str(t);
                on(Piece::Thought(t));
            }
        }
        for detail in delta.get("reasoning_details").and_then(Value::as_array).into_iter().flatten() {
            merge_detail(&mut self.details, detail);
        }
        match delta.get("content") {
            Some(Value::String(t)) => self.tags.feed(t, &mut self.text, on),
            // Mistral's: what it thought and what it says, in parts.
            Some(Value::Array(parts)) => {
                for part in parts {
                    for t in part.get("thinking").and_then(Value::as_array).into_iter().flatten() {
                        on(Piece::Thought(text(t, "/text")));
                    }
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        self.tags.feed(t, &mut self.text, on);
                    }
                }
            }
            _ => {}
        }
        let calls = delta.get("tool_calls").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        for (n, call) in calls.iter().enumerate() {
            let id = text(call, "/id");
            // Google's come without a number, each whole.
            let at = call.get("index").and_then(Value::as_u64).unwrap_or_else(|| match self.calls.iter().find(|(_, (c, _))| !id.is_empty() && c.id == id) {
                Some((at, _)) => *at,
                None if id.is_empty() && calls.len() == 1 => self.calls.len().saturating_sub(1) as u64,
                None => (self.calls.len().max(n)) as u64,
            });
            let name = text(call, "/function/name");
            let mut at = self.moved.get(&at).copied().map_or((at, at), |to| (at, to));
            // Another call under the same number: its id and its name are new.
            if self.calls.get(&at.1).is_some_and(|(c, _)| !c.id.is_empty() && !id.is_empty() && c.id != id && !c.name.is_empty() && !name.is_empty()) {
                let next = self.calls.keys().last().map_or(0, |last| last + 1);
                self.moved.insert(at.0, next);
                at.1 = next;
            }
            let (known, extra) = self.calls.entry(at.1).or_default();
            if known.id.is_empty() {
                known.id = id.to_string();
            }
            if known.name.is_empty() && !name.is_empty() {
                known.name = name.to_string();
                on(Piece::Call(name));
            }
            match call.pointer("/function/arguments") {
                Some(Value::String(more)) => known.args.push_str(more),
                Some(whole @ Value::Object(_)) => known.args = whole.to_string(),
                _ => {}
            }
            if let Some(more) = call.get("extra_content").filter(|e| !e.is_null()) {
                *extra = Some(more.clone());
            }
        }
        if let Some(end) = choice.get("finish_reason").and_then(Value::as_str) {
            self.end = Some(end.to_string());
        }
        Ok(true)
    }

    fn whole(&self) -> bool {
        self.end.is_some()
    }

    fn end(mut self: Box<Self>) -> (Said, End) {
        self.tags.end(&mut self.text);
        let mut calls: Vec<(Call, Option<Value>)> = std::mem::take(&mut self.calls).into_values().filter(|(c, _)| !c.name.is_empty()).collect();
        for n in 0..calls.len() {
            // No id, or one id for two: some servers of one's own.
            if calls[n].0.id.is_empty() || calls[..n].iter().any(|(c, _)| c.id == calls[n].0.id) {
                calls[n].0.id = format!("call_{:08x}_{n}", crate::paths::stable_hash(format!("{:?}{}", std::time::SystemTime::now(), calls[n].0.args).as_bytes()) as u32);
            }
        }
        let mut raw = Map::new();
        raw.insert("role".into(), json!("assistant"));
        raw.insert("content".into(), if self.text.is_empty() && !calls.is_empty() { Value::Null } else { json!(self.text) });
        if self.details.is_empty() {
            for (field, t) in &self.thought {
                raw.insert((*field).into(), json!(t));
            }
        } else {
            raw.insert("reasoning_details".into(), Value::Array(std::mem::take(&mut self.details)));
        }
        if !calls.is_empty() {
            let made = calls.iter().map(|(c, extra)| {
                let mut call = json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": valid(&c.args) } });
                if let Some(extra) = extra {
                    call["extra_content"] = extra.clone();
                }
                call
            });
            raw.insert("tool_calls".into(), made.collect());
        }
        let end = match self.end.as_deref() {
            Some("length" | "max_tokens" | "model_length") => End::Length,
            Some("content_filter" | "sensitive" | "refusal") => End::Refused,
            _ => End::Done,
        };
        (Said { by: String::new(), text: self.text, calls: calls.into_iter().map(|(c, _)| c).collect(), raw: Value::Object(raw), used: self.used }, end)
    }
}

/// OpenRouter's parts of a thought come in pieces, by their number.
fn merge_detail(details: &mut Vec<Value>, new: &Value) {
    let same = |d: &Value| d.get("index") == new.get("index") && d.get("type") == new.get("type");
    let Some(known) = details.last_mut().filter(|d| same(d)).and_then(Value::as_object_mut) else { return details.push(new.clone()) };
    for (key, value) in new.as_object().into_iter().flatten() {
        match (known.get_mut(key), value) {
            (Some(Value::String(old)), Value::String(more)) if matches!(key.as_str(), "text" | "summary" | "data") => old.push_str(more),
            (_, Value::Null) => {}
            _ => {
                known.insert(key.clone(), value.clone());
            }
        }
    }
}

/// `<think>…</think>` at an answer's start, from a server that does not
/// tell thoughts from words.
#[derive(Default)]
struct Tags {
    held: String,
    state: TagState,
}

#[derive(Default, PartialEq)]
enum TagState {
    #[default]
    Start,
    Thinking,
    Words,
}

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

impl Tags {
    fn feed(&mut self, more: &str, words: &mut String, on: &mut dyn FnMut(Piece)) {
        if self.state == TagState::Words {
            words.push_str(more);
            if !more.is_empty() {
                on(Piece::Text(more));
            }
            return;
        }
        self.held.push_str(more);
        if self.state == TagState::Start {
            let begun = self.held.trim_start();
            if let Some(rest) = begun.strip_prefix(OPEN) {
                self.held = rest.to_string();
                self.state = TagState::Thinking;
            } else if OPEN.starts_with(begun) {
                return;
            } else {
                self.state = TagState::Words;
                let held = std::mem::take(&mut self.held);
                return self.feed(&held, words, on);
            }
        }
        if let Some((thought, rest)) = self.held.split_once(CLOSE) {
            on(Piece::Thought(thought));
            let rest = rest.trim_start().to_string();
            self.held.clear();
            self.state = TagState::Words;
            return self.feed(&rest, words, on);
        }
        // All but what may be the start of the closing mark.
        let keep = (1..CLOSE.len()).rev().find(|n| self.held.ends_with(CLOSE.get(..*n).unwrap_or_default())).unwrap_or(0);
        let kept = self.held.split_off(self.held.len() - keep);
        if !self.held.is_empty() {
            on(Piece::Thought(&self.held));
        }
        self.held = kept;
    }

    fn end(&mut self, words: &mut String) {
        if self.state == TagState::Start {
            words.push_str(&std::mem::take(&mut self.held));
        }
    }
}

// ---------------------------------------------------- Anthropic's messages

fn messages_body(ask: &Ask, without: &Without) -> Value {
    let me = by(ask.link, ask.model);
    let theirs = ask.link.provider == "anthropic";
    let pictures = ask.info.images && !without.has("images");
    let image = |p: &Picture| Some(json!({ "type": "image", "source": { "type": "base64", "media_type": p.mime, "data": picture(p)? } }));
    let words = |t: &str| json!({ "type": "text", "text": if t.trim().is_empty() { "(empty)" } else { t } });
    let mut messages: Vec<Value> = Vec::new();
    let mut foreign = false;
    for msg in ask.msgs {
        let (role, content) = match msg {
            Msg::User { text, images } => {
                let mut content = vec![words(text)];
                match pictures {
                    true => content.extend(images.iter().filter_map(image)),
                    false if !images.is_empty() => content.push(words(NO_PICTURES)),
                    false => {}
                }
                ("user", content)
            }
            Msg::Said(said) => {
                foreign = said.by != me || said.raw.is_null() || without.has("thinking_back");
                let content = match said.raw.as_array().filter(|_| !foreign) {
                    Some(raw) => raw.clone(),
                    None => {
                        let mut content: Vec<Value> = Some(&said.text).filter(|t| !t.trim().is_empty()).map(|t| words(t)).into_iter().collect();
                        content.extend(said.calls.iter().map(|c| json!({ "type": "tool_use", "id": foreign_id(ask.link, &c.id), "name": c.name, "input": object(&c.args) })));
                        content
                    }
                };
                if content.is_empty() {
                    continue;
                }
                ("assistant", content)
            }
            Msg::Results(results) => {
                let content = results.iter().map(|r| {
                    let mut told = vec![words(&r.text)];
                    if pictures {
                        told.extend(r.images.iter().filter_map(image));
                    }
                    let id = if foreign { foreign_id(ask.link, &r.id) } else { r.id.clone() };
                    let mut result = json!({ "type": "tool_result", "tool_use_id": id, "content": told });
                    if r.failed {
                        result["is_error"] = json!(true);
                    }
                    result
                });
                ("user", content.collect())
            }
        };
        messages.push(json!({ "role": role, "content": content }));
    }
    let mut system = json!({ "type": "text", "text": ask.system });
    let mut body = json!({ "model": ask.model, "max_tokens": ask.most, "stream": true });
    if !without.has("cache") {
        // The rules and the tools hold for every conversation; what was said, for this one.
        system["cache_control"] = json!({ "type": "ephemeral" });
        if theirs {
            body["cache_control"] = json!({ "type": "ephemeral" });
        } else if let Some(last) = messages.last_mut().and_then(|m| m["content"].as_array_mut()).and_then(|c| c.last_mut()) {
            last["cache_control"] = json!({ "type": "ephemeral" });
        }
    }
    body["system"] = json!([system]);
    body["messages"] = Value::Array(messages);
    if !ask.tools.is_empty() {
        let eager = theirs && !without.has("eager");
        body["tools"] = ask
            .tools
            .iter()
            .map(|t| {
                let mut tool = json!({ "name": t.name, "description": t.about, "input_schema": t.takes });
                if eager {
                    // Else an edit comes in one piece, after a long silence.
                    tool["eager_input_streaming"] = json!(true);
                }
                tool
            })
            .collect();
    }
    // Models told by effort think as they see fit; those before them are not told to.
    if theirs && !ask.info.efforts.is_empty() && !without.has("thinking") {
        body["thinking"] = json!({ "type": "adaptive", "display": "summarized" });
    }
    if !ask.effort.is_empty() && !without.has("reasoning_effort") {
        body["output_config"] = json!({ "effort": ask.effort });
    }
    body
}

#[derive(Default)]
struct MessagesRead {
    blocks: BTreeMap<u64, (Value, String)>,
    used: Used,
    end: Option<String>,
}

impl Reads for MessagesRead {
    fn event(&mut self, event: &Value, on: &mut dyn FnMut(Piece)) -> Result<bool, Failure> {
        if let Some(failure) = failed(event) {
            return Err(failure);
        }
        let at = number(event, "/index");
        match text(event, "/type") {
            "message_start" => self.count(event.pointer("/message/usage")),
            "content_block_start" => {
                let block = event.get("content_block").cloned().unwrap_or_default();
                match text(&block, "/type") {
                    "text" if !text(&block, "/text").is_empty() => on(Piece::Text(text(&block, "/text"))),
                    "tool_use" => on(Piece::Call(text(&block, "/name"))),
                    _ => {}
                }
                self.blocks.insert(at, (block, String::new()));
            }
            "content_block_delta" => {
                let Some((block, input)) = self.blocks.get_mut(&at) else { return Ok(true) };
                let mut grow = |key: &str, more: &str| {
                    let grown = format!("{}{more}", block.get(key).and_then(Value::as_str).unwrap_or_default());
                    block[key] = json!(grown);
                };
                match text(event, "/delta/type") {
                    "text_delta" => {
                        grow("text", text(event, "/delta/text"));
                        on(Piece::Text(text(event, "/delta/text")));
                    }
                    "thinking_delta" => {
                        grow("thinking", text(event, "/delta/thinking"));
                        on(Piece::Thought(text(event, "/delta/thinking")));
                    }
                    "signature_delta" => grow("signature", text(event, "/delta/signature")),
                    "input_json_delta" => input.push_str(text(event, "/delta/partial_json")),
                    _ => {}
                }
            }
            "message_delta" => {
                self.count(event.get("usage"));
                if let Some(end) = event.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.end = Some(end.to_string());
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn whole(&self) -> bool {
        self.end.is_some()
    }

    fn end(self: Box<Self>) -> (Said, End) {
        let mut said = Said { used: self.used, ..Default::default() };
        let mut raw = Vec::new();
        for (mut block, input) in self.blocks.into_values() {
            match text(&block, "/type") {
                "text" => {
                    // An empty one is not taken back.
                    if text(&block, "/text").is_empty() {
                        continue;
                    }
                    said.text.push_str(text(&block, "/text"));
                }
                "tool_use" => {
                    let args = if input.is_empty() { block.get("input").filter(|i| i.is_object()).map_or("{}".into(), Value::to_string) } else { input };
                    block["input"] = object(&args);
                    said.calls.push(Call { id: text(&block, "/id").into(), name: text(&block, "/name").into(), args });
                }
                _ => {}
            }
            raw.push(block);
        }
        said.raw = Value::Array(raw);
        let end = match self.end.as_deref() {
            Some("max_tokens" | "model_context_window_exceeded") => End::Length,
            Some("refusal") => End::Refused,
            Some("tool_use") => End::Calls,
            _ => End::Done,
        };
        (said, end)
    }
}

impl MessagesRead {
    fn count(&mut self, usage: Option<&Value>) {
        let Some(u) = usage else { return };
        let of = |key: &str, was: u64| u.get(key).and_then(Value::as_u64).unwrap_or(was);
        self.used.input = of("input_tokens", self.used.input);
        self.used.cached = of("cache_read_input_tokens", self.used.cached);
        self.used.kept = of("cache_creation_input_tokens", self.used.kept);
        self.used.output = of("output_tokens", self.used.output);
    }
}

// ------------------------------------------------------ OpenAI's responses

fn responses_body(ask: &Ask, without: &Without) -> Value {
    let me = by(ask.link, ask.model);
    let pictures = ask.info.images && !without.has("images");
    let image = |p: &Picture| Some(json!({ "type": "input_image", "image_url": data_url(p)? }));
    let mut input: Vec<Value> = Vec::new();
    let mut foreign = false;
    for msg in ask.msgs {
        match msg {
            Msg::User { text, images } => {
                let mut content = vec![json!({ "type": "input_text", "text": text })];
                match pictures {
                    true => content.extend(images.iter().filter_map(image)),
                    false if !images.is_empty() => content.push(json!({ "type": "input_text", "text": NO_PICTURES })),
                    false => {}
                }
                input.push(json!({ "role": "user", "content": content }));
            }
            Msg::Said(said) => {
                foreign = said.by != me || said.raw.is_null() || without.has("thinking_back");
                match said.raw.as_array().filter(|_| !foreign) {
                    // A thought neither sealed nor kept there would be asked for by its number, and not
                    // found; and by its own number, what followed it would ask for the thought.
                    Some(raw) => {
                        let lost = |i: &&Value| text_of(i, "type") == "reasoning" && i.get("encrypted_content").is_none_or(Value::is_null);
                        let any = raw.iter().any(|i| lost(&i));
                        input.extend(raw.iter().filter(|i| !lost(i)).cloned().map(|mut item| {
                            if let Some(item) = item.as_object_mut().filter(|_| any) {
                                item.remove("id");
                            }
                            item
                        }));
                    }
                    None => {
                        if !said.text.is_empty() {
                            input.push(json!({ "role": "assistant", "content": said.text }));
                        }
                        input.extend(said.calls.iter().map(|c| json!({ "type": "function_call", "call_id": foreign_id(ask.link, &c.id), "name": c.name, "arguments": valid(&c.args) })));
                    }
                }
            }
            Msg::Results(results) => {
                for r in results {
                    let output = if r.images.is_empty() || !pictures {
                        json!(r.text)
                    } else {
                        Value::Array(std::iter::once(json!({ "type": "input_text", "text": r.text })).chain(r.images.iter().filter_map(image)).collect())
                    };
                    let id = if foreign { foreign_id(ask.link, &r.id) } else { r.id.clone() };
                    input.push(json!({ "type": "function_call_output", "call_id": id, "output": output }));
                }
            }
        }
    }
    let mut body = json!({ "model": ask.model, "store": false, "stream": true, "instructions": ask.system, "input": input });
    if !without.has("max") {
        body["max_output_tokens"] = json!(ask.most);
    }
    if !ask.tools.is_empty() {
        body["tools"] = ask.tools.iter().map(|t| json!({ "type": "function", "name": t.name, "description": t.about, "parameters": t.takes, "strict": false })).collect();
    }
    if ask.info.thinks || !ask.info.efforts.is_empty() {
        // Nothing is kept there: what it thought comes back with the conversation, sealed.
        body["include"] = json!(["reasoning.encrypted_content"]);
        let mut reasoning = Map::new();
        if !without.has("summary") {
            reasoning.insert("summary".into(), json!("auto"));
        }
        if !ask.effort.is_empty() && !without.has("reasoning_effort") {
            reasoning.insert("effort".into(), json!(ask.effort));
        }
        body["reasoning"] = Value::Object(reasoning);
    }
    if !ask.session.is_empty() && !without.has("cache") {
        body["prompt_cache_key"] = json!(ask.session);
    }
    body
}

#[derive(Default)]
struct ResponsesRead {
    items: BTreeMap<u64, Value>,
    used: Used,
    end: Option<End>,
}

impl Reads for ResponsesRead {
    fn event(&mut self, event: &Value, on: &mut dyn FnMut(Piece)) -> Result<bool, Failure> {
        match text(event, "/type") {
            "response.output_text.delta" | "response.refusal.delta" => on(Piece::Text(text(event, "/delta"))),
            "response.reasoning_summary_text.delta" => on(Piece::Thought(text(event, "/delta"))),
            "response.reasoning_summary_part.added" if number(event, "/summary_index") > 0 => on(Piece::Thought("\n\n")),
            "response.output_item.added" if text(event, "/item/type") == "function_call" => on(Piece::Call(text(event, "/item/name"))),
            "response.output_item.done" => {
                if let Some(item) = event.get("item") {
                    self.items.insert(number(event, "/output_index"), item.clone());
                }
            }
            kind @ ("response.completed" | "response.incomplete") => {
                let u = event.pointer("/response/usage").cloned().unwrap_or_default();
                let all = number(&u, "/input_tokens");
                let cached = number(&u, "/input_tokens_details/cached_tokens").min(all);
                let kept = number(&u, "/input_tokens_details/cache_write_tokens").min(all - cached);
                self.used = Used { input: all - cached - kept, cached, kept, output: number(&u, "/output_tokens"), cost: None };
                self.end = Some(match (kind, text(event, "/response/incomplete_details/reason")) {
                    ("response.completed", _) => End::Done,
                    (_, "content_filter") => End::Refused,
                    _ => End::Length,
                });
                return Ok(false);
            }
            "response.failed" => {
                let error = event.pointer("/response/error").cloned().unwrap_or_default();
                return Err(super::http::refused(200, &json!({ "error": error }).to_string(), None));
            }
            "error" => {
                let error = event.get("error").filter(|e| e.is_object()).unwrap_or(event);
                return Err(super::http::refused(200, &json!({ "error": error }).to_string(), None));
            }
            _ => {}
        }
        Ok(true)
    }

    fn whole(&self) -> bool {
        self.end.is_some()
    }

    fn end(self: Box<Self>) -> (Said, End) {
        let mut said = Said { used: self.used, ..Default::default() };
        let mut refused = false;
        for item in self.items.values() {
            match text(item, "/type") {
                "message" => {
                    for part in item.get("content").and_then(Value::as_array).into_iter().flatten() {
                        refused |= text(part, "/type") == "refusal";
                        said.text.push_str(part.get("text").or_else(|| part.get("refusal")).and_then(Value::as_str).unwrap_or_default());
                    }
                }
                "function_call" => said.calls.push(Call { id: text(item, "/call_id").into(), name: text(item, "/name").into(), args: text(item, "/arguments").into() }),
                _ => {}
            }
        }
        let raw = self.items.into_values().map(|mut item| {
            if text(&item, "/type") == "function_call" {
                item["arguments"] = json!(valid(text(&item, "/arguments")));
            }
            item
        });
        said.raw = Value::Array(raw.collect());
        let end = self.end.unwrap_or(End::Done);
        (said, if refused && end == End::Done { End::Refused } else { end })
    }
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
