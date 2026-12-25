//! Claude Code's subagents: `<projects>/<folder>/<session>/subagents/`,
//! `agent-<id>.jsonl` (its transcript, `isSidechain` lines) and
//! `agent-<id>.meta.json` (what it was started with: `agentType`,
//! `description`, `toolUseId`, `model`, `requestShape`, `worktreePath`,
//! `parentAgentId`, and `finished` once it ended). Read from Claude Code
//! 2.1's files.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Child, Reader};
use crate::acp::thread::{Diff, Location, Op, Tool};

/// The subagents of a session, whose files are in `session` (the folder
/// named by its id beside its transcript), oldest first.
pub fn list(session: &Path) -> Vec<Child> {
    let Ok(dir) = std::fs::read_dir(session.join("subagents")) else { return Vec::new() };
    let mut children: Vec<Child> = dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id = name.strip_prefix("agent-")?.strip_suffix(".meta.json")?.to_string();
            let meta = std::fs::read_to_string(e.path()).ok()?;
            Some(child(&id, &meta, &e.path().with_file_name(format!("agent-{id}.jsonl"))))
        })
        // One of no kind is Claude Code's own (a turn's summary, a suggestion): none the agent started.
        .filter(|c| c.kind.is_some())
        .collect();
    children.sort_by(|a, b| (a.started, &a.id).cmp(&(b.started, &b.id)));
    children
}

/// One subagent, of its meta file's text: when it started is its
/// transcript's first line, when it last wrote the file's time.
pub fn child(id: &str, meta: &str, transcript: &Path) -> Child {
    let meta: Value = serde_json::from_str(meta).unwrap_or(Value::Null);
    let text = |key: &str| meta[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let last = std::fs::metadata(transcript).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    Child {
        id: id.to_string(),
        kind: text("agentType"),
        about: text("description").map(|d| crate::said::cap(&d, 200)),
        model: text("model"),
        background: meta["requestShape"] == "background",
        call: text("toolUseId"),
        parent: text("parentAgentId").map(|p| p.strip_prefix("agent-").unwrap_or(&p).to_string()),
        worktree: text("worktreePath").map(PathBuf::from),
        finished: meta["finished"] == true,
        started: first_time(transcript).unwrap_or(last),
        last,
        transcript: transcript.to_path_buf(),
    }
}

/// The time of a transcript's first line that has one.
fn first_time(transcript: &Path) -> Option<u64> {
    let mut head = vec![0; 16 << 10];
    let mut file = std::fs::File::open(transcript).ok()?;
    let n = file.read(&mut head).ok()?;
    let head = String::from_utf8_lossy(&head[..n]);
    head.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).find_map(|v| v["timestamp"].as_str().and_then(crate::time::epoch))
}

/// The most of a file's text a diff of its writing keeps.
const WRITE_KEPT: usize = 20_000;

/// One line of a Claude Code transcript.
pub(super) fn line(r: &mut Reader, v: &Value, ops: &mut Vec<Op>) {
    // Claude Code's word to it (an answer cut off to go on with, a task's end told) makes it go on.
    if v["isMeta"] == true {
        r.turn_ended = false;
        return;
    }
    let content = &v["message"]["content"];
    match v["type"].as_str() {
        Some("user") => {
            r.turn_ended = false;
            if let Some(text) = content.as_str() {
                r.user(text, ops);
            }
            for block in content.as_array().into_iter().flatten() {
                match block["type"].as_str() {
                    Some("text") => r.user(block["text"].as_str().unwrap_or_default(), ops),
                    Some("tool_result") => {
                        let text = match &block["content"] {
                            Value::String(s) => s.clone(),
                            Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
                            _ => String::new(),
                        };
                        let (id, ok) = (block["tool_use_id"].as_str().unwrap_or_default(), block["is_error"] != true);
                        // Its handback taken: its turn over.
                        r.turn_ended |= ok && r.handback.as_deref() == Some(id);
                        r.answered(id, ok, &text, ops);
                    }
                    _ => {}
                }
            }
            // Stopped by you: its turn over, though no answer ends it.
            let mut texts = content.as_str().into_iter().chain(content.as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()));
            r.turn_ended |= texts.any(|text| text.starts_with("[Request interrupted by user"));
        }
        Some("assistant") => {
            if let Some(model) = v["message"]["model"].as_str().filter(|m| !m.starts_with('<')) {
                r.model = Some(model.to_string());
            }
            if let Some(answer) = crate::transcript::answer(v) {
                let more = r.counted.take(&answer);
                if let Some(model) = answer.priced_as() {
                    r.spent.entry(model).or_default().add(&more);
                }
            }
            let mut said = false;
            for block in content.as_array().into_iter().flatten() {
                match block["type"].as_str() {
                    Some("text") => r.said(block["text"].as_str().unwrap_or_default(), ops),
                    Some("thinking") => r.thought(block["thinking"].as_str().unwrap_or_default(), ops),
                    Some("tool_use") => called(r, block, ops),
                    _ => {}
                }
                said |= block["type"] != "thinking";
            }
            // Its thinking alone comes before the words of the same answer.
            if let Some(stop) = v["message"]["stop_reason"].as_str().filter(|_| said) {
                r.turn_ended = matches!(stop, "end_turn" | "stop_sequence");
            }
        }
        _ => {}
    }
}

fn called(r: &mut Reader, block: &Value, ops: &mut Vec<Op>) {
    let name = block["name"].as_str().unwrap_or_default();
    let input = &block["input"];
    // Its report to the agent that started it: what it said, not a tool.
    if name == "SubagentHandback" {
        r.said(input["message"].as_str().unwrap_or_default(), ops);
        (r.handback, r.turn_ended) = (block["id"].as_str().map(str::to_string), false);
        return;
    }
    let title = crate::hook::activity(&json!({ "tool_name": name, "tool_input": input })).unwrap_or_else(|| name.to_string());
    let path = input["file_path"].as_str().or(input["notebook_path"].as_str()).or(input["path"].as_str());
    let diffs = match (name, path) {
        ("Edit", Some(path)) => vec![Diff { path: path.to_string(), old: input["old_string"].as_str().map(str::to_string), new: input["new_string"].as_str().unwrap_or_default().to_string() }],
        ("Write", Some(path)) => vec![Diff { path: path.to_string(), old: None, new: crate::said::cap(input["content"].as_str().unwrap_or_default(), WRITE_KEPT) }],
        _ => Vec::new(),
    };
    let tool = Tool {
        id: block["id"].as_str().unwrap_or_default().to_string(),
        title,
        kind: kind_of(name).to_string(),
        status: "in_progress".into(),
        locations: path.map(|path| Location { path: path.to_string(), line: None }).into_iter().collect(),
        diffs,
        output: match name {
            "Bash" => input["command"].as_str().map(|c| format!("$ {}", crate::said::cap(c, 2000))).unwrap_or_default(),
            _ => String::new(),
        },
        ..Default::default()
    };
    r.called(tool, ops);
}

/// ACP's kind of a Claude Code tool, for its mark.
fn kind_of(tool: &str) -> &'static str {
    match tool {
        "Read" => "read",
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => "edit",
        "Bash" | "BashOutput" | "KillShell" => "execute",
        "Grep" | "Glob" => "search",
        "WebFetch" | "WebSearch" => "fetch",
        "TodoWrite" => "think",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::thread::Entry;
    use crate::children::Spent;

    fn line(v: Value) -> String {
        format!("{v}\n")
    }

    #[test]
    fn a_meta_file_tells_what_a_subagent_is() {
        let dir = std::env::temp_dir().join("children-meta");
        let session = dir.join("s-1");
        std::fs::create_dir_all(session.join("subagents")).unwrap();
        let meta = r#"{"agentType":"Explore","description":"Find the login form","toolUseId":"toolu_1","requestShape":"background","model":"claude-haiku-5-5","worktreePath":"/w/repo/.claude/worktrees/agent-a2","parentAgentId":"a0","finished":true}"#;
        std::fs::write(session.join("subagents/agent-a2.meta.json"), meta).unwrap();
        std::fs::write(session.join("subagents/agent-a2.jsonl"), line(json!({"type":"user","timestamp":"2026-12-09T15:03:54.132Z","message":{"content":"go"}}))).unwrap();
        std::fs::write(session.join("subagents/agent-a1.meta.json"), r#"{"agentType":"Plan"}"#).unwrap();
        // Claude Code's own: no kind, not listed.
        std::fs::write(session.join("subagents/agent-a9.meta.json"), r#"{"description":"Summarize the turn"}"#).unwrap();
        let children = list(&session);
        assert_eq!(children.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["a1", "a2"], "the one with no transcript has no start: first");
        let c = &children[1];
        assert_eq!((c.kind.as_deref(), c.about.as_deref(), c.call.as_deref(), c.model.as_deref()), (Some("Explore"), Some("Find the login form"), Some("toolu_1"), Some("claude-haiku-5-5")));
        assert!(c.background && c.finished);
        assert_eq!((c.parent.as_deref(), c.worktree.as_deref()), (Some("a0"), Some(Path::new("/w/repo/.claude/worktrees/agent-a2"))));
        assert_eq!(c.started, crate::time::epoch("2026-12-09T15:03:54Z").unwrap());
        assert!(!children[0].finished && !children[0].background);
        assert!(list(&dir.join("none")).is_empty());
    }

    #[test]
    fn a_transcript_reads_as_a_chat() {
        let lines = [
            json!({"type":"user","isSidechain":true,"message":{"role":"user","content":"Find where the form is"}}),
            json!({"type":"user","isMeta":true,"message":{"content":"<system-reminder>x</system-reminder>"}}),
            json!({"type":"assistant","message":{"model":"claude-sonnet-5-5","content":[{"type":"thinking","thinking":"","signature":"abc"}]}}),
            json!({"type":"assistant","message":{"id":"m1","model":"claude-sonnet-5-5","usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100,"cache_creation_input_tokens":20,"cache_creation":{"ephemeral_1h_input_tokens":20}},"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/w/src/form.rs"}}]}}),
            json!({"type":"assistant","message":{"id":"m1","model":"claude-sonnet-5-5","usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100,"cache_creation_input_tokens":20},"content":[{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":"/w/src/form.rs","old_string":"a","new_string":"b"}}]}}),
            json!({"type":"assistant","message":{"id":"m2","model":"claude-sonnet-5-5","usage":{"input_tokens":1,"output_tokens":2,"speed":"fast"},"content":[{"type":"tool_use","id":"e2","name":"Write","input":{"file_path":"/w/src/new.rs","content":"x"}}]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"e1","content":"ok"},{"type":"tool_result","tool_use_id":"e2","is_error":true,"content":"denied"}]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"fn form() {}"}]}]}}),
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cargo test","description":"Run the tests"}}]}}),
            json!({"type":"api-request","params":{}}),
        ];
        let text: String = lines.iter().map(|v| line(v.clone())).collect();
        let mut reader = Reader::default();
        // In two pieces, the cut inside a line.
        let cut = text.len() / 2;
        let mut ops = reader.feed(&text.as_bytes()[..cut]);
        ops.extend(reader.feed(&text.as_bytes()[cut..]));
        let mut thread = crate::acp::thread::Thread::default();
        for op in ops {
            thread.apply(op);
        }
        assert!(matches!(&thread.entries[0], Entry::User { text } if text == "Find where the form is"));
        let Entry::Tool(read) = &thread.entries[1] else { panic!("{:?}", thread.entries) };
        assert_eq!((read.title.as_str(), read.kind.as_str(), read.status.as_str(), read.output.as_str()), ("Reading form.rs", "read", "completed", "fn form() {}"));
        let Entry::Tool(run) = &thread.entries[4] else { panic!() };
        assert_eq!((run.title.as_str(), run.status.as_str(), run.output.as_str()), ("Run the tests", "in_progress", "$ cargo test"));
        assert_eq!(thread.entries.len(), 5);
        // An edit done is a file it changed; a write refused is not.
        assert_eq!(reader.files, ["/w/src/form.rs"]);
        // Each answer counted once, though each of its parts is a line with its usage.
        assert_eq!(reader.spent["claude-sonnet-5-5"], Spent { input: 10, cache_write: 20, cache_write_1h: 20, cache_read: 100, output: 5 });
        assert_eq!(reader.spent["claude-sonnet-5-5 fast"].output, 2);
        assert_eq!((reader.model.as_deref(), reader.doing.as_deref(), reader.hidden_thinking), (Some("claude-sonnet-5-5"), Some("Run the tests"), true));
        // Its answer, then its report.
        let more = [
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":"1 failed"}]}}),
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"SubagentHandback","input":{"message":"The form is in src/form.rs."}}]}}),
        ];
        for op in reader.feed(more.iter().map(|v| line(v.clone())).collect::<String>().as_bytes()) {
            thread.apply(op);
        }
        let Entry::Tool(run) = &thread.entries[4] else { panic!() };
        assert_eq!((run.status.as_str(), run.output.as_str()), ("failed", "$ cargo test\n1 failed"));
        assert!(matches!(thread.entries.last(), Some(Entry::Agent { text }) if text == "The form is in src/form.rs."));
        assert_eq!(reader.doing, None);
    }

    #[test]
    fn an_answer_that_ends_its_turn_ends_it() {
        let call = |id: &str, name: &str| json!({"type":"assistant","message":{"stop_reason":null,"content":[{"type":"tool_use","id":id,"name":name,"input":{}}]}});
        let result = |id: &str, error: bool| json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":"x","is_error":error}]}});
        let answer = |kind: &str, stop: &str| json!({"type":"assistant","message":{"stop_reason":stop,"content":[{"type":kind,"text":"No findings","thinking":""}]}});
        let lines = [
            (json!({"type":"user","message":{"content":"Review it"}}), false),
            (call("t1", "Bash"), false),
            (result("t1", false), false),
            // Its thinking, written before the words of the same answer, ends nothing; its words do.
            (answer("thinking", "end_turn"), false),
            (answer("text", "end_turn"), true),
            // Claude Code's word to go on (an answer cut off), and an answer that ends the turn again.
            (json!({"type":"user","isMeta":true,"message":{"content":"Your response above was cut off"}}), false),
            (answer("text", "stop_sequence"), true),
            // What is not of its turn changes nothing; a message sent to it later, at work again.
            (json!({"type":"api-request","params":{}}), true),
            (json!({"type":"attachment","attachment":{}}), true),
            (json!({"type":"user","message":{"content":"And the tests?"}}), false),
            // Its handback, of no stop_reason: over once its result is read, not when it failed.
            (call("h1", "SubagentHandback"), false),
            (result("h1", true), false),
            (call("h2", "SubagentHandback"), false),
            (result("h2", false), true),
            // Stopped by you, at an answer or at a call.
            (json!({"type":"user","message":{"content":"Go on"}}), false),
            (json!({"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user]"}]}}), true),
            (json!({"type":"user","message":{"content":"Build it"}}), false),
            (call("t2", "Bash"), false),
            (json!({"type":"user","message":{"content":"[Request interrupted by user for tool use]"}}), true),
        ];
        let mut reader = Reader::default();
        for (v, ended) in lines {
            reader.feed(line(v.clone()).as_bytes());
            assert_eq!(reader.turn_ended, ended, "after {v}");
        }
        assert_eq!(reader.over, None, "over as its hooks or meta file say");
    }

    #[test]
    fn a_file_read_as_it_grows_and_again_when_cut() {
        let dir = std::env::temp_dir().join("children-grow");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent-a.jsonl");
        std::fs::write(&path, line(json!({"type":"user","message":{"content":"one"}}))).unwrap();
        let mut reader = Reader::default();
        assert_eq!(reader.read(&path).unwrap().len(), 1);
        assert!(reader.read(&path).unwrap().is_empty(), "nothing new");
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        std::io::Write::write_all(&mut f, line(json!({"type":"assistant","message":{"content":[{"type":"text","text":"two"}]}})).as_bytes()).unwrap();
        assert!(matches!(reader.read(&path).unwrap().as_slice(), [Op::Push { entry: Entry::Agent { .. } }]));
        std::fs::write(&path, line(json!({"type":"user","message":{"content":"new"}}))).unwrap();
        assert!(matches!(reader.read(&path).unwrap().as_slice(), [Op::Reset { .. }, Op::Push { .. }]), "shorter: read again");
    }
}
