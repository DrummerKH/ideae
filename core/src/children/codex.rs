//! Codex's subagents: threads a thread spawns (`spawn_agent`), each with a
//! rollout of its own beside the others (`$CODEX_HOME/sessions/YYYY/MM/DD/
//! rollout-<time>-<thread>.jsonl`), whose `session_meta` names the thread
//! that started it (`source.subagent.thread_spawn.parent_thread_id`). Read
//! from Codex's source (codex-rs/protocol, rollout).

use std::collections::HashMap;
use std::io::{Read as _, Seek as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

use super::{Child, Reader, Spent};
use crate::acp::thread::{Diff, Location, Op, Tool};

/// What a rollout's first line says of its thread, when it is a subagent's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spawned {
    pub id: String,
    pub parent: String,
    pub role: Option<String>,
    /// What it was called: its task's name, else its nickname.
    pub name: Option<String>,
    /// What it was asked, its first message.
    pub asked: Option<String>,
    pub started: u64,
}

/// A rollout's thread, if a thread spawned it. The head of the file is
/// read (its first line holds the session's instructions: it may be long).
pub fn spawned(path: &Path) -> Option<Spawned> {
    let mut head = vec![0; 512 << 10];
    let mut file = std::fs::File::open(path).ok()?;
    let n = file.read(&mut head).ok()?;
    let head = String::from_utf8_lossy(&head[..n]);
    let mut lines = head.lines();
    let first: Value = serde_json::from_str(lines.next()?).ok()?;
    if first["type"] != "session_meta" {
        return None;
    }
    let meta = &first["payload"];
    let spawn = &meta["source"]["subagent"]["thread_spawn"];
    let parent = spawn["parent_thread_id"].as_str()?.to_string();
    let text = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let name = text(&spawn["agent_path"]).map(|p| p.rsplit('/').next().unwrap_or(&p).to_string()).filter(|n| !n.is_empty() && n != "root").or_else(|| text(&spawn["agent_nickname"]));
    // Its task: the first words given it that are not the harness's.
    let asked = lines.filter_map(|l| serde_json::from_str::<Value>(l).ok()).find_map(|v| {
        let p = &v["payload"];
        let text = match (v["type"].as_str(), p["type"].as_str()) {
            (Some("response_item"), Some("message")) if p["role"] == "user" => p["content"].as_array()?.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n"),
            (Some("event_msg"), Some("user_message")) => p["message"].as_str()?.to_string(),
            _ => return None,
        };
        Some(text.trim().to_string()).filter(|t| !t.is_empty() && !harness(t))
    });
    let started = first["timestamp"].as_str().or(meta["timestamp"].as_str()).and_then(crate::sessions::epoch).unwrap_or(0);
    Some(Spawned { id: text(&meta["id"])?, parent, role: text(&spawn["agent_role"]), name, asked: asked.map(|a| crate::said::cap(&a, 200)), started })
}

/// Text Codex gives a thread that nobody typed: its context, its rules.
fn harness(text: &str) -> bool {
    text.starts_with('<') || text.starts_with("# AGENTS.md")
}

/// Whether a rollout's thread ended its turn: its last `task_complete`
/// after its last `task_started` (read from the end of the file).
fn turn_over(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(256 << 10);
    if file.seek(std::io::SeekFrom::Start(from)).is_err() {
        return false;
    }
    let mut tail = Vec::new();
    let _ = file.read_to_end(&mut tail);
    let tail = String::from_utf8_lossy(&tail);
    for line in tail.lines().rev() {
        if !line.contains("\"event_msg\"") {
            continue;
        }
        if line.contains("\"task_complete\"") || line.contains("\"turn_complete\"") || line.contains("\"turn_aborted\"") {
            return true;
        }
        if line.contains("\"task_started\"") || line.contains("\"turn_started\"") {
            return false;
        }
    }
    false
}

/// The folders of rollouts of the days from `since` to now (a day either
/// side: they are named by local days).
fn day_dirs(home: &Path, since: u64) -> Vec<PathBuf> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let first = since.min(now).saturating_sub(86_400) / 86_400;
    let last = now / 86_400 + 1;
    // A session long ago still at work: its last days only.
    let first = first.max(last.saturating_sub(7));
    (first..=last)
        .map(|day| {
            let (y, m, d) = civil(day as i64);
            home.join("sessions").join(format!("{y:04}")).join(format!("{m:02}")).join(format!("{d:02}"))
        })
        .collect()
}

/// A day since 1970 as year, month, day (Howard Hinnant's days_from_civil, backwards).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Rollouts read before, by path: what their first line said. A file's
/// first line never changes.
static KNOWN: Mutex<Option<HashMap<PathBuf, Option<Spawned>>>> = Mutex::new(None);

fn known(path: &Path) -> Option<Spawned> {
    {
        let known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(found) = known.as_ref().and_then(|k| k.get(path)) {
            return found.clone();
        }
    }
    let found = spawned(path);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    if known.len() >= 8192 {
        known.clear();
    }
    known.insert(path.to_path_buf(), found.clone());
    found
}

/// The rollouts written to since `since` (Unix seconds), of the days since.
fn rollouts(home: &Path, since: u64) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in day_dirs(home, since) {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
                continue;
            }
            let written = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            if written + 60 >= since {
                out.push(e.path());
            }
        }
    }
    out
}

/// The subagents of thread `session` (and theirs), whose rollouts were
/// written to since `since`, oldest first.
pub fn list(home: &Path, session: &str, since: u64) -> Vec<Child> {
    let spawned: Vec<(PathBuf, Spawned)> = rollouts(home, since).into_iter().filter_map(|path| known(&path).map(|s| (path, s))).collect();
    // Of this session: its own, then theirs.
    let mut ours: Vec<String> = vec![session.to_string()];
    let mut out: Vec<Child> = Vec::new();
    loop {
        let more: Vec<&(PathBuf, Spawned)> = spawned.iter().filter(|(_, s)| ours.contains(&s.parent) && !ours.contains(&s.id)).collect();
        if more.is_empty() {
            break;
        }
        for (path, s) in more {
            ours.push(s.id.clone());
            out.push(child(path, s, session));
        }
    }
    out.sort_by(|a, b| (a.started, &a.id).cmp(&(b.started, &b.id)));
    out
}

fn child(path: &Path, s: &Spawned, session: &str) -> Child {
    let last = std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    Child {
        id: s.id.clone(),
        kind: s.role.clone().or_else(|| s.name.clone()),
        about: s.asked.clone().or_else(|| s.name.clone()),
        model: None,
        // Its agent goes on while it works, and asks for its answer when it wants it.
        background: true,
        call: None,
        parent: (s.parent != session).then(|| s.parent.clone()),
        worktree: None,
        finished: turn_over(path),
        started: if s.started > 0 { s.started } else { last },
        last,
        transcript: path.to_path_buf(),
    }
}

/// The rollout of thread `id` and what its first line says, if a thread
/// spawned it: Codex's notify tells a subagent's turn's end as its agent's.
pub fn of_thread(home: &Path, id: &str) -> Option<(PathBuf, Spawned)> {
    if id.is_empty() {
        return None;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let suffix = format!("-{id}.jsonl");
    day_dirs(home, now.saturating_sub(3 * 86_400))
        .into_iter()
        .rev()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten())
        .map(|e| e.path())
        .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("rollout-") && n.ends_with(&suffix)))
        .and_then(|path| known(&path).map(|s| (path, s)))
}

/// One line of a rollout.
pub(super) fn line(r: &mut Reader, v: &Value, ops: &mut Vec<Op>) {
    let p = &v["payload"];
    match v["type"].as_str() {
        Some("turn_context") => {
            if let Some(model) = p["model"].as_str() {
                r.model = Some(model.to_string());
            }
        }
        Some("event_msg") => match p["type"].as_str() {
            Some("task_started" | "turn_started") => r.over = Some(false),
            Some("task_complete" | "turn_complete" | "turn_aborted") => r.over = Some(true),
            Some("token_count") => {
                let total = &p["info"]["total_token_usage"];
                if !total.is_object() {
                    return;
                }
                let n = |key: &str| total[key].as_u64().unwrap_or(0);
                let cached = n("cached_input_tokens");
                let now = Spent { input: n("input_tokens").saturating_sub(cached), cache_read: cached, output: n("output_tokens"), ..Spent::default() };
                // Totals of the thread: what came since is the model's of now.
                let before = r.totals;
                let since = if now.input < before.input || now.output < before.output || now.cache_read < before.cache_read {
                    now
                } else {
                    Spent { input: now.input - before.input, cache_read: now.cache_read - before.cache_read, output: now.output - before.output, ..Spent::default() }
                };
                r.totals = now;
                let spent = r.spent.entry(r.model.clone().unwrap_or_else(|| "codex".into())).or_default();
                spent.input += since.input;
                spent.cache_read += since.cache_read;
                spent.output += since.output;
            }
            _ => {}
        },
        Some("response_item") => item(r, p, ops),
        _ => {}
    }
}

fn item(r: &mut Reader, p: &Value, ops: &mut Vec<Op>) {
    let id = p["call_id"].as_str().or_else(|| p["id"].as_str()).unwrap_or_default().to_string();
    let texts = || p["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n");
    match p["type"].as_str() {
        Some("message") if p["role"] == "user" => {
            let text = texts();
            if !harness(text.trim()) {
                r.user(&text, ops);
            }
        }
        Some("message") if p["role"] == "assistant" => r.said(&texts(), ops),
        Some("reasoning") => {
            let summary: Vec<&str> = p["summary"].as_array().into_iter().flatten().filter_map(|s| s["text"].as_str()).collect();
            r.thought(&summary.join("\n\n"), ops);
        }
        Some("function_call") => {
            let name = p["name"].as_str().unwrap_or_default();
            let arguments = p["arguments"].as_str().unwrap_or_default();
            let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
            let tool = match name {
                "apply_patch" => patch(&id, args["input"].as_str().unwrap_or(arguments)),
                _ => match command(&args) {
                    Some(command) => shell(&id, &command),
                    None => Tool { id: id.clone(), title: name.to_string(), kind: "other".into(), status: "in_progress".into(), output: crate::said::cap(arguments, 2000), ..Default::default() },
                },
            };
            r.called(tool, ops);
        }
        Some("custom_tool_call") => {
            let name = p["name"].as_str().unwrap_or_default();
            let input = p["input"].as_str().unwrap_or_default();
            let tool = if name == "apply_patch" { patch(&id, input) } else { Tool { id: id.clone(), title: name.to_string(), kind: "other".into(), status: "in_progress".into(), ..Default::default() } };
            r.called(tool, ops);
        }
        Some("local_shell_call") => {
            if let Some(command) = command(&p["action"]) {
                r.called(shell(&id, &command), ops);
            }
        }
        Some("function_call_output" | "custom_tool_call_output") => {
            let (text, ok) = output(&p["output"]);
            r.answered(&id, ok, &text, ops);
        }
        _ => {}
    }
}

/// The command a shell call runs: `["bash", "-lc", "cargo test"]` is `cargo test`.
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

fn shell(id: &str, command: &str) -> Tool {
    if command.contains("*** Begin Patch") {
        return patch(id, command);
    }
    let first = command.lines().next().unwrap_or_default();
    Tool { id: id.to_string(), title: crate::said::cap(first, 120), kind: "execute".into(), status: "in_progress".into(), output: format!("$ {}", crate::said::cap(command, 2000)), ..Default::default() }
}

/// A patch: the files it changes, each with what it adds and takes away.
fn patch(id: &str, input: &str) -> Tool {
    let mut diffs: Vec<Diff> = Vec::new();
    for line in input.lines() {
        if let Some(path) = ["*** Update File:", "*** Add File:", "*** Delete File:"].iter().find_map(|p| line.strip_prefix(p)) {
            diffs.push(Diff { path: path.trim().to_string(), old: Some(String::new()), new: String::new() });
        } else if let Some(d) = diffs.last_mut() {
            if let Some(gone) = line.strip_prefix('-') {
                let old = d.old.get_or_insert_with(String::new);
                old.push_str(gone);
                old.push('\n');
            } else if let Some(added) = line.strip_prefix('+') {
                d.new.push_str(added);
                d.new.push('\n');
            }
        }
    }
    let names: Vec<&str> = diffs.iter().map(|d| d.path.rsplit('/').next().unwrap_or(&d.path)).collect();
    Tool {
        id: id.to_string(),
        title: format!("Editing {}", names.join(", ")),
        kind: "edit".into(),
        status: "in_progress".into(),
        locations: diffs.iter().map(|d| Location { path: d.path.clone(), line: None }).collect(),
        diffs,
        ..Default::default()
    }
}

/// A call's output and whether it went well: text, `{output, metadata:
/// {exit_code}}` in text, or `{content, success}`.
fn output(value: &Value) -> (String, bool) {
    match value {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(v) if v.is_object() && v["output"].is_string() => (v["output"].as_str().unwrap_or_default().to_string(), v["metadata"]["exit_code"].as_i64().is_none_or(|c| c == 0)),
            _ => (s.clone(), true),
        },
        Value::Object(_) => {
            let text = match &value["content"] {
                Value::String(s) => s.clone(),
                Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
                _ => String::new(),
            };
            (text, value["success"].as_bool().unwrap_or(true))
        }
        _ => (String::new(), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::thread::{Entry, Thread};
    use serde_json::json;

    fn line(kind: &str, payload: Value) -> String {
        format!("{}\n", json!({ "timestamp": "2026-12-11T10:00:00.000Z", "type": kind, "payload": payload }))
    }

    fn rollout(parent: &str, id: &str) -> String {
        let source = json!({ "subagent": { "thread_spawn": { "parent_thread_id": parent, "depth": 1, "agent_path": "/root/tests", "agent_role": "worker" } } });
        [
            line("session_meta", json!({ "id": id, "cwd": "/w/t", "source": source, "base_instructions": { "text": "x".repeat(70_000) } })),
            line("response_item", json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "<environment_context>…</environment_context>" }] })),
            line("response_item", json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "Run the tests and say what fails" }] })),
            line("event_msg", json!({ "type": "task_started", "turn_id": "1" })),
            line("turn_context", json!({ "model": "gpt-5.5-codex", "cwd": "/w/t" })),
            line("response_item", json!({ "type": "reasoning", "summary": [], "encrypted_content": "…" })),
            line("response_item", json!({ "type": "function_call", "name": "shell", "call_id": "c1", "arguments": "{\"command\":[\"bash\",\"-lc\",\"cargo test\"]}" })),
            line("response_item", json!({ "type": "function_call_output", "call_id": "c1", "output": "{\"output\":\"1 failed\",\"metadata\":{\"exit_code\":101}}" })),
            line("response_item", json!({ "type": "custom_tool_call", "name": "apply_patch", "call_id": "c2", "input": "*** Begin Patch\n*** Update File: src/a.rs\n@@\n-old\n+new\n*** End Patch" })),
            line("response_item", json!({ "type": "custom_tool_call_output", "call_id": "c2", "output": "Done" })),
            line("event_msg", json!({ "type": "token_count", "info": { "total_token_usage": { "input_tokens": 1200, "cached_input_tokens": 200, "output_tokens": 300 } } })),
            line("response_item", json!({ "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": "One test fails: a_test." }] })),
            line("event_msg", json!({ "type": "task_complete", "turn_id": "1", "last_agent_message": "One test fails: a_test." })),
        ]
        .concat()
    }

    /// A spawned thread's rollout: whose it is, what it was asked, and
    /// as a chat what it did; its end; a nested one under it.
    #[test]
    fn a_codex_subagent_is_its_rollout() {
        let home = std::env::temp_dir().join(format!("children-codex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let (y, m, d) = civil((now / 86_400) as i64);
        let day = home.join(format!("sessions/{y:04}/{m:02}/{d:02}"));
        std::fs::create_dir_all(&day).unwrap();
        let child = day.join("rollout-2026-12-11T10-00-00-t-child.jsonl");
        std::fs::write(&child, rollout("t-main", "t-child")).unwrap();
        std::fs::write(day.join("rollout-2026-12-11T10-01-00-t-grand.jsonl"), rollout("t-child", "t-grand")).unwrap();
        std::fs::write(day.join("rollout-2026-12-11T10-02-00-t-other.jsonl"), rollout("t-else", "t-other")).unwrap();
        std::fs::write(day.join("rollout-2026-12-11T09-00-00-t-main.jsonl"), line("session_meta", json!({ "id": "t-main", "source": "cli" }))).unwrap();

        let found = list(&home, "t-main", now - 60);
        let ids: Vec<(&str, Option<&str>)> = found.iter().map(|c| (c.id.as_str(), c.parent.as_deref())).collect();
        assert_eq!(ids, [("t-child", None), ("t-grand", Some("t-child"))], "its own and theirs, not another session's");
        let c = &found[0];
        assert_eq!((c.kind.as_deref(), c.about.as_deref(), c.finished, c.background), (Some("worker"), Some("Run the tests and say what fails"), true, true));
        assert_eq!(of_thread(&home, "t-child").map(|(p, s)| (p, s.parent)), Some((child.clone(), "t-main".to_string())));
        assert_eq!(of_thread(&home, "t-main"), None, "a thread of the user's");

        let mut reader = Reader::of(&child);
        let mut thread = Thread::default();
        for op in reader.read(&child).unwrap() {
            thread.apply(op);
        }
        assert!(matches!(&thread.entries[0], Entry::User { text } if text == "Run the tests and say what fails"), "{:?}", thread.entries);
        let Entry::Tool(run) = &thread.entries[1] else { panic!("{:?}", thread.entries) };
        assert_eq!((run.title.as_str(), run.status.as_str(), run.output.as_str()), ("cargo test", "failed", "$ cargo test\n1 failed"));
        let Entry::Tool(edit) = &thread.entries[2] else { panic!() };
        assert_eq!((edit.title.as_str(), edit.status.as_str(), edit.diffs[0].old.as_deref(), edit.diffs[0].new.as_str()), ("Editing a.rs", "completed", Some("old\n"), "new\n"));
        assert!(matches!(&thread.entries[3], Entry::Agent { text } if text == "One test fails: a_test."));
        assert_eq!((reader.model.as_deref(), reader.hidden_thinking, reader.over, reader.files.as_slice()), (Some("gpt-5.5-codex"), true, Some(true), ["src/a.rs".to_string()].as_slice()));
        assert_eq!(reader.spent["gpt-5.5-codex"], Spent { input: 1000, cache_read: 200, output: 300, ..Spent::default() });
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn days_named_as_codex_names_them() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_798), (2026, 12, 11));
        assert_eq!(civil(11_016), (2000, 2, 29));
    }
}
