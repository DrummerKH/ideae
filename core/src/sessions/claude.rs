//! A Claude Code transcript (`<config>/projects/<folder>/<id>.jsonl`) read
//! into a session's [`Digest`]: its tool calls paired with their results,
//! the files it changed. Its format is the program's own and changes from
//! version to version: what is not understood is skipped.

use serde_json::Value;

use super::{Call, Digest, Reading};

/// One line of the transcript, into what is read so far.
pub fn line(text: &str, reading: &mut Reading, digest: &mut Digest) {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };
    if let Some(cwd) = v["cwd"].as_str() {
        reading.cwd = cwd.to_string();
    }
    let Some(items) = v["message"]["content"].as_array() else { return };
    match v["type"].as_str() {
        Some("assistant") => {
            for item in items.iter().filter(|i| i["type"] == "tool_use") {
                let (Some(id), Some(name)) = (item["id"].as_str(), item["name"].as_str()) else { continue };
                let input = &item["input"];
                let call = Call::of(name, input, &reading.cwd);
                if let Some(path) = edited(name, input) {
                    *digest.edits.entry(super::relative(&path, &reading.cwd)).or_default() += 1;
                }
                reading.repeat(&call, digest);
                reading.open.insert(id.to_string(), call);
            }
        }
        Some("user") => {
            for item in items.iter().filter(|i| i["type"] == "tool_result") {
                let Some(call) = item["tool_use_id"].as_str().and_then(|id| reading.open.remove(id)) else { continue };
                let output = result_text(&item["content"]);
                // Refused by you or a permission rule: the command never ran.
                if refused(&output) {
                    continue;
                }
                let failed = item["is_error"].as_bool().unwrap_or(false);
                digest.heard(&call, failed, &output);
            }
        }
        _ => {}
    }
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

fn refused(output: &str) -> bool {
    let start = output.trim_start();
    ["Permission for this", "The user doesn't want to proceed", "Permission to use", "[Request interrupted", "<tool_use_error>"].iter().any(|p| start.starts_with(p))
}
