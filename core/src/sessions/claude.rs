//! A Claude Code transcript (`<config>/projects/<folder>/<id>.jsonl`, and a
//! subagent's in `<id>/subagents/`) read into [`Event`]s: its tool calls
//! paired with their results, the files it changed, skills loaded, your
//! prompts, what each answer used, compactions. Its format is the
//! program's own and changes from version to version: what is not
//! understood is skipped.

use serde_json::Value;

use super::{Call, Event, Open, Reading, ToolCall, Tokens};

/// A tool that answers at once: its result coming this many seconds after
/// the call means it waited for your permission.
const ASKED_WAIT: u64 = 15;
const INSTANT: [&str; 8] = ["Edit", "Write", "MultiEdit", "NotebookEdit", "Read", "Glob", "Grep", "LS"];

/// One line of the transcript, its events to `out`.
pub fn line(text: &str, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };
    if let Some(cwd) = v["cwd"].as_str() {
        reading.cwd = cwd.to_string();
    }
    if let Some(id) = v["sessionId"].as_str().filter(|_| reading.session.is_empty()) {
        reading.session = id.to_string();
    }
    let at = v["timestamp"].as_str().and_then(super::epoch).unwrap_or(0);
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "compact_boundary" => out(Event::Compact),
        Some("assistant") => assistant(&v, at, reading, out),
        Some("user") => user(&v, at, reading, out),
        _ => {}
    }
}

fn assistant(v: &Value, at: u64, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    let message = &v["message"];
    // Each part of an answer is a line of its own, all with the answer's usage.
    let usage = &message["usage"];
    let id = message["id"].as_str().unwrap_or_default();
    if usage.is_object() && (id.is_empty() || id != reading.message) {
        reading.message = id.to_string();
        let n = |key: &str| usage[key].as_u64().unwrap_or(0);
        let tokens = Tokens { input: n("input_tokens"), output: n("output_tokens"), cache_read: n("cache_read_input_tokens"), cache_write: n("cache_creation_input_tokens") };
        out(Event::Usage { tokens, cost: None });
    }
    let Some(items) = message["content"].as_array() else { return };
    for item in items.iter().filter(|i| i["type"] == "tool_use") {
        let (Some(id), Some(name)) = (item["id"].as_str(), item["name"].as_str()) else { continue };
        let input = &item["input"];
        if name == "Skill" {
            if let Some(skill) = input["skill"].as_str().or_else(|| input["command"].as_str()) {
                out(Event::Skill { name: skill.trim_start_matches('/').to_string() });
            }
        }
        if let Some(skill) = input["file_path"].as_str().filter(|_| name == "Read").and_then(super::skill_of_path) {
            out(Event::Skill { name: skill });
        }
        let call = Call::of(name, input, &reading.cwd);
        let edits = edited(name, input).into_iter().collect();
        reading.opened(id.to_string(), Open { call, at, edits });
    }
}

fn user(v: &Value, at: u64, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    let content = &v["message"]["content"];
    // What Claude Code put in (a command's output, a summary), or a
    // subagent's task in a transcript of before: not yours.
    let yours = !(v["isMeta"] == true || v["isCompactSummary"] == true || v["isSidechain"] == true);
    if let Some(text) = content.as_str() {
        if yours {
            prompt(text, at, out);
        }
        return;
    }
    let Some(items) = content.as_array() else { return };
    let results: Vec<&Value> = items.iter().filter(|i| i["type"] == "tool_result").collect();
    if results.is_empty() {
        let text: Vec<&str> = items.iter().filter(|i| i["type"] == "text").filter_map(|i| i["text"].as_str()).collect();
        if yours && !text.is_empty() {
            prompt(&text.join("\n"), at, out);
        }
        return;
    }
    for item in results {
        let Some(open) = item["tool_use_id"].as_str().and_then(|id| reading.open.remove(id)) else { continue };
        let output = result_text(&item["content"]);
        let start = output.trim_start();
        let by_you = ["The user doesn't want to proceed", "The user doesn't want to take this action"].iter().any(|p| start.starts_with(p));
        // Refused by a rule, a check or a mistake in the call: it never ran.
        let refused = by_you || ["Permission for this", "Permission to use", "[Request interrupted", "<tool_use_error>", "This agent is isolated in the worktree"].iter().any(|p| start.starts_with(p));
        let waited = INSTANT.contains(&open.call.tool.as_str()) && open.at > 0 && at >= open.at + ASKED_WAIT;
        let failed = item["is_error"].as_bool().unwrap_or(false);
        let mut call = ToolCall::of(open.call, !failed, None, &output);
        call.refused = refused;
        call.asked = by_you || (waited && !refused);
        if call.asked && open.at > 0 && at > open.at {
            call.waited = at - open.at;
        }
        let done = call.ok && !refused;
        out(Event::ToolCall(call));
        if done {
            for path in open.edits {
                out(Event::Edit { path: super::relative(&path, &reading.cwd) });
            }
        }
    }
}

/// A prompt you typed: a slash command loads what it names, what Claude
/// Code wrote around it is not yours.
fn prompt(text: &str, at: u64, out: &mut dyn FnMut(Event)) {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("<command-name>") {
        if let Some((name, _)) = rest.split_once("</command-name>") {
            out(Event::Skill { name: name.trim().trim_start_matches('/').to_string() });
        }
        return;
    }
    if text.is_empty() || text.starts_with('<') || text.starts_with("Caveat:") || text.starts_with("[Request interrupted") {
        return;
    }
    out(Event::Prompt { text: text.to_string(), at });
}

/// The file a tool call changes.
fn edited(name: &str, input: &Value) -> Option<String> {
    match name {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => input["file_path"].as_str().or_else(|| input["notebook_path"].as_str()).map(str::to_string),
        _ => None,
    }
}

/// A result's text: a string, or the text parts of a list.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{Digest, Kind, read_line};
    use serde_json::json;

    fn read(lines: &[Value]) -> (Vec<Event>, Reading) {
        let mut reading = Reading::default();
        let mut events = Vec::new();
        for l in lines {
            read_line(Kind::Claude, &l.to_string(), &mut reading, &mut |e| events.push(e));
        }
        (events, reading)
    }

    fn tool_use(id: &str, name: &str, input: Value, at: &str) -> Value {
        json!({ "type": "assistant", "cwd": "/w/t", "sessionId": "s-1", "timestamp": at, "message": { "id": format!("m-{id}"), "usage": { "input_tokens": 10, "output_tokens": 5, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 20 }, "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } })
    }

    fn result(id: &str, error: bool, text: &str, at: &str) -> Value {
        json!({ "type": "user", "timestamp": at, "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": error, "content": text }] } })
    }

    /// Calls paired with their results, exit codes, edits once done,
    /// refusals, a wait for permission, skills, prompts and usage.
    #[test]
    fn a_claude_transcript_is_events() {
        let t0 = "2026-12-01T10:00:00.000Z";
        let (events, reading) = read(&[
            json!({ "type": "user", "cwd": "/w/t", "sessionId": "s-1", "timestamp": t0, "message": { "content": "Please fix the login form so that it keeps the email after an error" } }),
            json!({ "type": "user", "isMeta": true, "message": { "content": "Caveat: the messages below were generated by the user while running local commands" } }),
            json!({ "type": "user", "message": { "content": "<command-name>/deploy</command-name>\n<command-args></command-args>" } }),
            tool_use("a", "Bash", json!({ "command": "cargo test --lib" }), t0),
            result("a", true, "Exit code 101\nerror[E0425]: cannot find value `x`", "2026-12-01T10:00:30.000Z"),
            tool_use("b", "Edit", json!({ "file_path": "/w/t/src/form.rs" }), t0),
            result("b", false, "ok", "2026-12-01T10:00:40.000Z"),
            tool_use("c", "Edit", json!({ "file_path": "/w/t/src/other.rs" }), t0),
            result("c", true, "The user doesn't want to proceed with this tool use.", t0),
            tool_use("d", "Skill", json!({ "skill": "review" }), t0),
            tool_use("e", "Read", json!({ "file_path": "/w/t/.claude/skills/deploy-docs/SKILL.md" }), t0),
            json!({ "type": "system", "subtype": "compact_boundary", "content": "Conversation compacted" }),
            json!({ "not": "a line of Claude Code's" }),
        ]);
        assert_eq!((reading.cwd.as_str(), reading.session.as_str()), ("/w/t", "s-1"));
        let prompts: Vec<&Event> = events.iter().filter(|e| matches!(e, Event::Prompt { .. })).collect();
        assert_eq!(prompts.len(), 1, "{prompts:?}");
        let skills: Vec<String> = events.iter().filter_map(|e| if let Event::Skill { name } = e { Some(name.clone()) } else { None }).collect();
        assert_eq!(skills, ["deploy", "review", "deploy-docs"]);
        let calls: Vec<&ToolCall> = events.iter().filter_map(|e| if let Event::ToolCall(c) = e { Some(c) } else { None }).collect();
        assert_eq!((calls[0].ok, calls[0].exit, calls[0].call.head.as_str()), (false, Some(101), "cargo test"));
        assert!(calls[0].error.as_deref().unwrap().contains("E0425"));
        assert!(calls[1].ok && calls[1].asked && !calls[1].refused, "an edit's result 40 s after it: asked");
        assert!(calls[2].refused && calls[2].asked);
        let edits: Vec<&Event> = events.iter().filter(|e| matches!(e, Event::Edit { .. })).collect();
        assert_eq!(edits, [&Event::Edit { path: "src/form.rs".into() }], "the refused edit is none");
        assert!(events.contains(&Event::Compact));
        let usage = events.iter().filter(|e| matches!(e, Event::Usage { .. })).count();
        assert_eq!(usage, 5, "one per answer");
        let mut digest = Digest::default();
        for e in events {
            digest.take(e);
        }
        assert_eq!(digest.tokens.cache_read, 500);
        assert_eq!(digest.asked["Edit"].asked, 2);
        assert_eq!(digest.asked["Edit"].refused, 1);
        assert!(digest.untested && digest.commands["cargo test"].exits[&101] == 1);
    }

    #[test]
    fn parts_of_one_answer_count_its_usage_once() {
        let part = |n: u32| json!({ "type": "assistant", "message": { "id": "m-1", "usage": { "input_tokens": 7, "output_tokens": 1 }, "content": [{ "type": "text", "text": format!("part {n}") }] } });
        let (events, _) = read(&[part(1), part(2), part(3)]);
        assert_eq!(events.len(), 1);
    }
}
