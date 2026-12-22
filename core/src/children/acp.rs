//! A subagent of an ACP agent: a child session the agent announced
//! (`subagent_update`), whose session updates the host writes as they come
//! to a file of its own (`acp-<session>.jsonl`, one update a line), read
//! here as the host reads its own session's.

use serde_json::Value;

use super::Reader;
use crate::acp::thread::{Diff, Entry, Location, Op, Tool, acp_tokens};

/// One update.
pub(super) fn line(r: &mut Reader, v: &Value, ops: &mut Vec<Op>) {
    let text = || v.get("content").map(text_of).unwrap_or_default();
    match v["sessionUpdate"].as_str() {
        Some("agent_message_chunk") => stream(r, "agent", text(), ops),
        Some("agent_thought_chunk") => {
            let t = text();
            if t.trim().is_empty() {
                r.hidden_thinking = true;
            } else {
                stream(r, "thought", t, ops);
            }
        }
        Some("user_message_chunk") => stream(r, "user", text(), ops),
        Some("tool_call" | "tool_call_update") => {
            r.streaming = None;
            tool(r, v, ops);
        }
        Some("usage_update") => {
            let n = |key: &str| v[key].as_u64().unwrap_or(0);
            if n("used") > 0 {
                r.context = Some((n("used"), n("size")));
            }
            if let Some((amount, _)) = v.get("cost").and_then(crate::acp::host::told_cost).filter(|(_, currency)| currency == "USD") {
                r.usd = amount;
            }
            // Its running total: each replaces the last.
            if let Some(total) = v.get("cumulativeUsage") {
                r.spent = acp_tokens(total).map(|tokens| (String::new(), tokens)).into_iter().collect();
            }
        }
        // Written by the host as the agent told it of the session.
        Some("subagent_update") => match v.pointer("/state/state").and_then(Value::as_str) {
            Some("idle") => r.over = Some(true),
            Some("running" | "requires_action") => r.over = Some(false),
            _ => {}
        },
        _ => {}
    }
}

/// Streamed text: onto the entry being written, else a new one.
fn stream(r: &mut Reader, kind: &'static str, text: String, ops: &mut Vec<Op>) {
    if text.is_empty() {
        return;
    }
    match r.streaming {
        Some((k, ix)) if k == kind => ops.push(Op::Append { ix, text }),
        _ => {
            let entry = match kind {
                "agent" => Entry::Agent { text },
                "thought" => Entry::Thought { text },
                _ => Entry::User { text },
            };
            let ix = r.push(entry, ops);
            r.streaming = Some((kind, ix));
        }
    }
}

fn tool(r: &mut Reader, call: &Value, ops: &mut Vec<Op>) {
    let id = call["toolCallId"].as_str().unwrap_or_default().to_string();
    let mut tool = r.acp_tools.get(&id).cloned().unwrap_or_else(|| Tool { id: id.clone(), status: "pending".into(), ..Default::default() });
    if let Some(title) = call["title"].as_str() {
        tool.title = title.to_string();
    }
    if let Some(kind) = call["kind"].as_str() {
        tool.kind = kind.to_string();
    }
    if let Some(status) = call["status"].as_str() {
        tool.status = status.to_string();
    }
    if let Some(locations) = call["locations"].as_array().filter(|l| !l.is_empty()) {
        tool.locations = locations.iter().filter_map(|l| Some(Location { path: l["path"].as_str()?.to_string(), line: l["line"].as_u64().map(|n| n as u32) })).collect();
    }
    if let Some(content) = call["content"].as_array().filter(|c| !c.is_empty()) {
        let mut output = Vec::new();
        let mut diffs = Vec::new();
        for item in content {
            match item["type"].as_str() {
                Some("diff") => diffs.push(Diff { path: item["path"].as_str().unwrap_or_default().to_string(), old: item["oldText"].as_str().map(str::to_string), new: item["newText"].as_str().unwrap_or_default().to_string() }),
                Some("content") => output.push(item.get("content").map(text_of).unwrap_or_default()),
                _ => {}
            }
        }
        if !diffs.is_empty() {
            tool.diffs = diffs;
        }
        let output = output.join("\n");
        if !output.trim().is_empty() {
            tool.output = crate::said::cap(output.trim(), 8000);
        }
    }
    let over = matches!(tool.status.as_str(), "completed" | "failed");
    if over {
        r.calls.remove(&id);
        if r.calls.is_empty() {
            r.doing = None;
        }
        if tool.kind == "edit" && tool.status == "completed" {
            let paths: Vec<String> = tool.diffs.iter().map(|d| d.path.clone()).chain(tool.locations.iter().map(|l| l.path.clone())).collect();
            for path in paths {
                r.edited(&path);
            }
        }
    } else if !tool.title.is_empty() {
        r.doing = Some(tool.title.clone());
        r.calls.insert(id.clone(), (0, Tool::default()));
    }
    r.acp_tools.insert(id.clone(), tool.clone());
    r.put(&id, Entry::Tool(tool), ops);
}

/// A content block's text.
fn text_of(block: &Value) -> String {
    match block["type"].as_str() {
        Some("text") => block["text"].as_str().unwrap_or_default().to_string(),
        Some("resource_link") => block["name"].as_str().or(block["uri"].as_str()).unwrap_or_default().to_string(),
        Some("resource") => block.pointer("/resource/text").or_else(|| block.pointer("/resource/uri")).and_then(Value::as_str).unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::thread::Thread;
    use serde_json::json;

    /// A child session's updates as the host writes them: streamed text,
    /// a call told again as it goes, its state from its agent.
    #[test]
    fn an_acp_child_session_reads_as_a_chat() {
        let lines = [
            json!({"sessionUpdate":"subagent_update","sessionId":"c","state":{"state":"running"}}),
            json!({"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Find the "}}),
            json!({"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"form"}}),
            json!({"sessionUpdate":"tool_call","toolCallId":"t1","title":"Edit form.ts","kind":"edit","status":"in_progress","locations":[{"path":"/w/form.ts"}]}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","content":[{"type":"diff","path":"/w/form.ts","oldText":"a","newText":"b"}]}),
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Done "}}),
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"it."}}),
            json!({"sessionUpdate":"usage_update","used":1000,"size":200_000,"cost":{"amount":0.5,"currency":"EUR"}}),
            json!({"sessionUpdate":"usage_update","used":1200,"size":200_000,"cost":{"amount":0.0013,"currency":"USD"},"cumulativeUsage":{"totalTokens":1500,"inputTokens":1400,"outputTokens":100,"cachedReadTokens":400}}),
            json!({"sessionUpdate":"subagent_update","sessionId":"c","state":{"state":"idle"}}),
        ];
        let mut r = Reader { format: crate::children::Format::Acp, ..Reader::default() };
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut thread = Thread::default();
        for op in r.feed(text.as_bytes()) {
            thread.apply(op);
        }
        assert!(matches!(&thread.entries[0], Entry::User { text } if text == "Find the form"), "{:?}", thread.entries);
        let Entry::Tool(t) = &thread.entries[1] else { panic!() };
        assert_eq!((t.title.as_str(), t.status.as_str(), t.diffs.len()), ("Edit form.ts", "completed", 1));
        assert!(matches!(&thread.entries[2], Entry::Agent { text } if text == "Done it."));
        assert_eq!((r.files.as_slice(), r.over, r.doing.as_deref()), (["/w/form.ts".to_string()].as_slice(), Some(true), None));
        assert_eq!((r.context, r.usd), (Some((1200, 200_000)), 0.0013));
        assert_eq!(r.spent[""], crate::children::Spent { input: 1000, cache_read: 400, output: 100, ..Default::default() });
    }
}
