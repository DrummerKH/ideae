//! A Codex rollout (`$CODEX_HOME/sessions/YYYY/MM/DD/rollout-….jsonl`)
//! read into [`Event`]s, from its source (codex-rs/protocol, rollout):
//! lines of `{timestamp, type, payload}`, a `session_meta` first; calls are
//! `response_item`s (`function_call`, `custom_tool_call`, `local_shell_call`)
//! with their outputs by `call_id`; your prompts are `event_msg`s of
//! `user_message`, what it used `token_count`s with the session's totals.
//! Rollouts of before had no `payload`: the item was the line. What is
//! not understood is skipped.

use serde_json::Value;

use super::{Call, Event, Open, Reading, ToolCall, Tokens};

/// One line of the rollout, its events to `out`.
pub fn line(text: &str, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };
    let at = v["timestamp"].as_str().and_then(super::epoch).unwrap_or(0);
    let payload = &v["payload"];
    match v["type"].as_str() {
        Some("session_meta") => {
            if let Some(id) = payload["id"].as_str() {
                reading.session = id.to_string();
            }
            if let Some(cwd) = payload["cwd"].as_str() {
                reading.cwd = cwd.to_string();
            }
        }
        Some("turn_context") => {
            if let Some(cwd) = payload["cwd"].as_str() {
                reading.cwd = cwd.to_string();
            }
        }
        Some("compacted") => out(Event::Compact),
        Some("event_msg") => event(payload, at, reading, out),
        Some("response_item") => item(payload, at, reading, out),
        // A rollout of before: the item itself, your words among them.
        Some(_) if payload.is_null() => {
            if v["type"] == "message" && v["role"] == "user" {
                let text: Vec<&str> = v["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
                let text = text.join("\n");
                if !text.trim_start().starts_with('<') && !text.trim().is_empty() {
                    out(Event::Prompt { text, at });
                }
            } else {
                item(&v, at, reading, out);
            }
        }
        _ => {}
    }
}

fn event(payload: &Value, at: u64, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    match payload["type"].as_str() {
        Some("user_message") => {
            if let Some(text) = payload["message"].as_str().filter(|t| !t.trim().is_empty()) {
                out(Event::Prompt { text: text.to_string(), at });
            }
        }
        Some("token_count") => {
            let total = &payload["info"]["total_token_usage"];
            if !total.is_object() {
                return;
            }
            let n = |key: &str| total[key].as_u64().unwrap_or(0);
            let cached = n("cached_input_tokens");
            let now = Tokens { input: n("input_tokens").saturating_sub(cached), output: n("output_tokens"), cache_read: cached, cache_write: 0 };
            let before = reading.totals;
            // Totals that went down are another count's: taken whole.
            let since = if now.input < before.input || now.output < before.output || now.cache_read < before.cache_read {
                now
            } else {
                Tokens { input: now.input - before.input, output: now.output - before.output, cache_read: now.cache_read - before.cache_read, cache_write: 0 }
            };
            reading.totals = now;
            if since != Tokens::default() {
                out(Event::Usage { tokens: since, cost: None });
            }
        }
        _ => {}
    }
}

fn item(item: &Value, at: u64, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    let id = item["call_id"].as_str().or_else(|| item["id"].as_str()).unwrap_or_default().to_string();
    match item["type"].as_str() {
        Some("function_call") => {
            let name = item["name"].as_str().unwrap_or_default();
            let arguments = item["arguments"].as_str().unwrap_or_default();
            let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
            let open = match name {
                "apply_patch" => patch(args["input"].as_str().unwrap_or(arguments)),
                _ => match command(&args) {
                    Some(command) => shell(&command, out),
                    None => Open { call: Call { tool: name.to_string(), print: super::hash(format!("{name}\n{arguments}").as_bytes()), args: super::args_of(&args), ..Call::default() }, ..Open::default() },
                },
            };
            reading.opened(id, Open { at, ..open });
        }
        Some("custom_tool_call") => {
            let name = item["name"].as_str().unwrap_or_default();
            let input = item["input"].as_str().unwrap_or_default();
            let open = if name == "apply_patch" {
                patch(input)
            } else {
                Open { call: Call { tool: name.to_string(), print: super::hash(format!("{name}\n{input}").as_bytes()), ..Call::default() }, ..Open::default() }
            };
            reading.opened(id, Open { at, ..open });
        }
        Some("local_shell_call") => {
            let Some(command) = command(&item["action"]) else { return };
            let open = shell(&command, out);
            reading.opened(id, Open { at, ..open });
        }
        Some("function_call_output") | Some("custom_tool_call_output") => {
            let Some(open) = reading.open.remove(&id) else { return };
            let (text, exit, success) = output(&item["output"]);
            let ok = success.unwrap_or(true);
            let call = ToolCall::of(open.call, ok, exit, &text);
            let done = call.ok;
            out(Event::ToolCall(call));
            if done {
                for path in open.edits {
                    out(Event::Edit { path: super::relative(&path, &reading.cwd) });
                }
            }
        }
        _ => {}
    }
}

/// The command a shell call runs: `["bash", "-lc", "cargo test"]` is
/// `cargo test`; `cmd` or `command` as text.
fn command(args: &Value) -> Option<String> {
    let value = if args["command"].is_null() { &args["cmd"] } else { &args["command"] };
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => {
            let parts: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
            match parts.as_slice() {
                [shell, flag, script, ..] if shell.ends_with("sh") && matches!(*flag, "-c" | "-lc" | "-ic") => Some(script.to_string()),
                [] => None,
                _ => Some(parts.join(" ")),
            }
        }
        _ => None,
    }
}

/// A command's call: a patch applied through the shell changes its files,
/// a skill's SKILL.md read loads it.
fn shell(command: &str, out: &mut dyn FnMut(Event)) -> Open {
    if command.contains("*** Begin Patch") {
        return patch(command);
    }
    for word in command.split_whitespace() {
        if let Some(name) = super::skill_of_path(word.trim_matches(|c| c == '"' || c == '\'')) {
            out(Event::Skill { name });
        }
    }
    Open { call: Call::run(command), ..Open::default() }
}

/// An `apply_patch` call: the files it changes.
fn patch(input: &str) -> Open {
    let edits: Vec<String> = input
        .lines()
        .filter_map(|l| ["*** Update File:", "*** Add File:", "*** Delete File:", "*** Move to:"].iter().find_map(|p| l.strip_prefix(p)))
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    let target = edits.first().cloned().unwrap_or_default();
    Open { call: Call { tool: "Edit".into(), target, print: super::hash(input.as_bytes()), ..Call::default() }, edits, at: 0 }
}

/// A call's output: its text, its exit code and whether it went well,
/// where it says. Text, JSON of `{output, metadata: {exit_code}}` in
/// text, or `{content, success}`.
fn output(value: &Value) -> (String, Option<i32>, Option<bool>) {
    match value {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(v) if v.is_object() && v["output"].is_string() => {
                let exit = v["metadata"]["exit_code"].as_i64().map(|e| e as i32);
                (v["output"].as_str().unwrap_or_default().to_string(), exit, None)
            }
            _ => (s.clone(), None, None),
        },
        Value::Object(_) => {
            let text = match &value["content"] {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
                _ => String::new(),
            };
            (text, None, value["success"].as_bool())
        }
        _ => (String::new(), None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{Kind, read_line};
    use serde_json::json;

    fn line(kind: &str, payload: Value) -> String {
        json!({ "timestamp": "2026-12-01T10:00:00.000Z", "type": kind, "payload": payload }).to_string()
    }

    /// A rollout: its session and folder, your prompt, a command that
    /// failed by its exit code, a patch's files, the totals counted as what
    /// each count added, a compaction; a rollout of before too.
    #[test]
    fn a_codex_rollout_is_events() {
        let lines = [
            line("session_meta", json!({ "id": "0199-aaaa", "cwd": "/w/t", "instructions": "…" })),
            line("response_item", json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "<environment_context>…</environment_context>" }] })),
            line("event_msg", json!({ "type": "user_message", "message": "Make the importer skip rows without an email and log how many" })),
            line("response_item", json!({ "type": "function_call", "name": "shell", "call_id": "c1", "arguments": "{\"command\":[\"bash\",\"-lc\",\"cargo test -p importer\"],\"workdir\":\"/w/t\"}" })),
            line("response_item", json!({ "type": "function_call_output", "call_id": "c1", "output": "{\"output\":\"error: could not compile\\n\",\"metadata\":{\"exit_code\":101,\"duration_seconds\":3.1}}" })),
            line("response_item", json!({ "type": "custom_tool_call", "name": "apply_patch", "call_id": "c2", "input": "*** Begin Patch\n*** Update File: src/import.rs\n@@\n-a\n+b\n*** End Patch" })),
            line("response_item", json!({ "type": "custom_tool_call_output", "call_id": "c2", "output": "Exit code: 0\nWall time: 0 seconds\nOutput:\nSuccess." })),
            line("response_item", json!({ "type": "function_call", "name": "exec_command", "call_id": "c3", "arguments": "{\"cmd\":\"cat ~/.codex/skills/release/SKILL.md\"}" })),
            line("response_item", json!({ "type": "function_call_output", "call_id": "c3", "output": "Chunk ID: 1\nWall time: 0.1 seconds\nProcess exited with code 0\nOutput:\n---" })),
            line("event_msg", json!({ "type": "token_count", "info": { "total_token_usage": { "input_tokens": 1000, "cached_input_tokens": 600, "output_tokens": 50 } } })),
            line("event_msg", json!({ "type": "token_count", "info": { "total_token_usage": { "input_tokens": 1500, "cached_input_tokens": 900, "output_tokens": 80 } } })),
            line("compacted", json!({ "message": "summary" })),
            "{\"half".to_string(),
        ];
        let mut reading = Reading::default();
        let mut events = Vec::new();
        for l in &lines {
            read_line(Kind::Codex, l, &mut reading, &mut |e| events.push(e));
        }
        assert_eq!((reading.session.as_str(), reading.cwd.as_str()), ("0199-aaaa", "/w/t"));
        assert_eq!(events.iter().filter(|e| matches!(e, Event::Prompt { .. })).count(), 1, "the environment is not your prompt");
        let calls: Vec<&ToolCall> = events.iter().filter_map(|e| if let Event::ToolCall(c) = e { Some(c) } else { None }).collect();
        assert_eq!((calls[0].call.head.as_str(), calls[0].ok, calls[0].exit), ("cargo test", false, Some(101)));
        assert_eq!(calls[0].call.tool, "Bash");
        assert!(calls[1].ok && calls[2].ok && calls[2].exit == Some(0));
        assert!(events.contains(&Event::Edit { path: "src/import.rs".into() }));
        assert!(events.contains(&Event::Skill { name: "release".into() }));
        let used: Vec<Tokens> = events.iter().filter_map(|e| if let Event::Usage { tokens, .. } = e { Some(*tokens) } else { None }).collect();
        assert_eq!(used, [Tokens { input: 400, output: 50, cache_read: 600, cache_write: 0 }, Tokens { input: 200, output: 30, cache_read: 300, cache_write: 0 }]);
        assert!(events.contains(&Event::Compact));

        let mut before = Reading::default();
        let mut old = Vec::new();
        read_line(Kind::Codex, &json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "Add a flag that turns the cache off for one run of the tool" }] }).to_string(), &mut before, &mut |e| old.push(e));
        read_line(Kind::Codex, &json!({ "type": "local_shell_call", "call_id": "x", "action": { "type": "exec", "command": ["npm", "test"] } }).to_string(), &mut before, &mut |e| old.push(e));
        read_line(Kind::Codex, &json!({ "type": "function_call_output", "call_id": "x", "output": "{\"output\":\"ok\",\"metadata\":{\"exit_code\":0}}" }).to_string(), &mut before, &mut |e| old.push(e));
        assert!(matches!(&old[0], Event::Prompt { .. }));
        assert!(matches!(&old[1], Event::ToolCall(c) if c.ok && c.call.head == "npm test"));
    }
}
