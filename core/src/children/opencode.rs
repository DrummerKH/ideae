//! OpenCode's subagents: sessions a session starts (its `task` tool), told
//! apart by their `parentID`. OpenCode keeps them in its own database; the
//! plugin ideae gives it writes what a child session says and does to a
//! file of its own as it happens (`opencode-<session>.jsonl`), read here:
//! lines of `{"type":"part","role","part"}` (a part again each time it
//! changes), `{"type":"message","info"}` (an answer done, with its tokens
//! and cost) and `{"type":"status","busy"}`.

use serde_json::Value;

use super::{Reader, Spent};
use crate::acp::thread::{Diff, Entry, Location, Op, Tool};

/// The most of a file's text a diff of its writing keeps.
const WRITE_KEPT: usize = 20_000;

/// One line of the file.
pub(super) fn line(r: &mut Reader, v: &Value, ops: &mut Vec<Op>) {
    match v["type"].as_str() {
        Some("status") => r.over = Some(v["busy"] != true),
        Some("message") => {
            let info = &v["info"];
            let id = info["id"].as_str().unwrap_or_default();
            if info["role"] != "assistant" || id.is_empty() || r.parts.contains_key(&format!("message:{id}")) {
                return;
            }
            // Counted once: kept among the parts as an entry it has not.
            r.parts.insert(format!("message:{id}"), usize::MAX);
            let model = info["modelID"].as_str().unwrap_or("opencode").to_string();
            r.model = Some(model.clone());
            let t = &info["tokens"];
            let n = |v: &Value| v.as_u64().unwrap_or(0);
            let spent = r.spent.entry(model).or_default();
            *spent = Spent {
                input: spent.input + n(&t["input"]),
                output: spent.output + n(&t["output"]) + n(&t["reasoning"]),
                cache_read: spent.cache_read + n(&t["cache"]["read"]),
                cache_write: spent.cache_write + n(&t["cache"]["write"]),
                ..*spent
            };
            r.usd += info["cost"].as_f64().unwrap_or(0.);
        }
        Some("part") => part(r, v["role"].as_str().unwrap_or("assistant"), &v["part"], ops),
        _ => {}
    }
}

fn part(r: &mut Reader, role: &str, part: &Value, ops: &mut Vec<Op>) {
    let id = part["id"].as_str().unwrap_or_default();
    if id.is_empty() || part["synthetic"] == true {
        return;
    }
    let text = part["text"].as_str().map(str::trim).unwrap_or_default();
    match part["type"].as_str() {
        Some("text") if !text.is_empty() => {
            let entry = if role == "user" { Entry::User { text: text.to_string() } } else { Entry::Agent { text: text.to_string() } };
            r.put(id, entry, ops);
        }
        Some("reasoning") if text.is_empty() => r.hidden_thinking = true,
        Some("reasoning") => r.put(id, Entry::Thought { text: text.to_string() }, ops),
        Some("tool") => {
            let tool = tool(part);
            // Its calls under way, by part, as `Reader::called` keeps them.
            if tool.status == "in_progress" {
                r.doing = Some(tool.title.clone());
                r.calls.insert(id.to_string(), (0, Tool::default()));
            } else if r.calls.remove(id).is_some() && r.calls.is_empty() {
                r.doing = None;
            }
            if tool.kind == "edit" && tool.status == "completed" {
                for at in &tool.locations {
                    r.edited(&at.path);
                }
            }
            r.put(id, Entry::Tool(tool), ops);
        }
        _ => {}
    }
}

fn tool(part: &Value) -> Tool {
    let name = part["tool"].as_str().unwrap_or_default();
    let state = &part["state"];
    let input = &state["input"];
    let path = input["filePath"].as_str().or(input["path"].as_str());
    let file = path.map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string()).unwrap_or_default();
    let title = state["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).unwrap_or_else(|| match name {
        "read" => format!("Reading {file}"),
        "edit" | "write" | "patch" => format!("Editing {file}"),
        "bash" => input["description"].as_str().or(input["command"].as_str()).unwrap_or("bash").to_string(),
        "grep" | "glob" => format!("Searching {}", input["pattern"].as_str().unwrap_or_default()),
        _ => name.to_string(),
    });
    let kind = match name {
        "read" | "list" => "read",
        "edit" | "write" | "patch" | "multiedit" => "edit",
        "bash" => "execute",
        "grep" | "glob" | "codesearch" => "search",
        "webfetch" | "websearch" => "fetch",
        "todowrite" | "todoread" => "think",
        _ => "other",
    };
    let diffs = match (name, path) {
        ("edit", Some(path)) => vec![Diff { path: path.to_string(), old: input["oldString"].as_str().map(str::to_string), new: input["newString"].as_str().unwrap_or_default().to_string() }],
        ("write", Some(path)) => vec![Diff { path: path.to_string(), old: None, new: crate::said::cap(input["content"].as_str().unwrap_or_default(), WRITE_KEPT) }],
        _ => Vec::new(),
    };
    let command = (name == "bash").then(|| input["command"].as_str().map(|c| format!("$ {}", crate::said::cap(c, 2000)))).flatten();
    let said = state["output"].as_str().or(state["error"].as_str()).map(|o| crate::said::cap(o.trim(), 8000)).filter(|o| !o.is_empty());
    let output = match (command, said) {
        (Some(c), Some(o)) => format!("{c}\n{o}"),
        (c, o) => c.or(o).unwrap_or_default(),
    };
    Tool {
        id: part["callID"].as_str().or(part["id"].as_str()).unwrap_or_default().to_string(),
        title,
        kind: kind.into(),
        status: match state["status"].as_str() {
            Some("completed") => "completed",
            Some("error") => "failed",
            _ => "in_progress",
        }
        .into(),
        locations: path.map(|path| Location { path: path.to_string(), line: None }).into_iter().collect(),
        diffs,
        output,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::thread::Thread;
    use serde_json::json;

    /// A child session as the plugin writes it: its prompt, a call written
    /// again as it runs and ends, its answer and what it cost.
    #[test]
    fn an_opencode_child_as_the_plugin_writes_it() {
        let lines = [
            json!({"type":"status","busy":true}),
            json!({"type":"part","role":"user","part":{"id":"p1","type":"text","text":"Find the login form"}}),
            json!({"type":"part","role":"assistant","part":{"id":"p2","type":"reasoning","text":""}}),
            json!({"type":"part","role":"assistant","part":{"id":"p3","type":"tool","callID":"c1","tool":"edit","state":{"status":"running","input":{"filePath":"/w/src/form.ts","oldString":"a","newString":"b"}}}}),
            json!({"type":"part","role":"assistant","part":{"id":"p3","type":"tool","callID":"c1","tool":"edit","state":{"status":"completed","title":"src/form.ts","input":{"filePath":"/w/src/form.ts","oldString":"a","newString":"b"},"output":"ok"}}}),
            json!({"type":"part","role":"assistant","part":{"id":"p4","type":"text","text":"Fixed it in src/form.ts."}}),
            json!({"type":"message","info":{"id":"m1","role":"assistant","modelID":"glm-5","cost":0.0123,"tokens":{"input":100,"output":20,"reasoning":5,"cache":{"read":50,"write":0}}}}),
            json!({"type":"message","info":{"id":"m1","role":"assistant","modelID":"glm-5","cost":0.0123,"tokens":{"input":100,"output":20,"reasoning":5,"cache":{"read":50,"write":0}}}}),
            json!({"type":"status","busy":false}),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut reader = Reader { format: crate::children::Format::OpenCode, ..Reader::default() };
        let mut thread = Thread::default();
        let ops = reader.feed(text.as_bytes());
        for op in ops {
            thread.apply(op);
        }
        assert_eq!(thread.entries.len(), 3, "{:?}", thread.entries);
        assert!(matches!(&thread.entries[0], Entry::User { text } if text == "Find the login form"));
        let Entry::Tool(edit) = &thread.entries[1] else { panic!() };
        assert_eq!((edit.title.as_str(), edit.status.as_str(), edit.output.as_str()), ("src/form.ts", "completed", "ok"));
        assert!(matches!(&thread.entries[2], Entry::Agent { text } if text == "Fixed it in src/form.ts."));
        assert_eq!((reader.files.as_slice(), reader.hidden_thinking, reader.over, reader.doing.as_deref()), (["/w/src/form.ts".to_string()].as_slice(), true, Some(true), None));
        assert_eq!(reader.spent["glm-5"], Spent { input: 100, output: 25, cache_read: 50, ..Spent::default() }, "an answer counted once");
        assert!((reader.usd - 0.0123).abs() < 1e-9);
    }
}
