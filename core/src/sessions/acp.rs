//! A chat agent's journal, as ideae's ACP host keeps it ([`crate::acp::thread`]):
//! a line per [`Op`], read into [`Event`]s. A prompt is an [`Entry::User`]
//! and the text appended to it; a tool call counts once its status is
//! final, with the permission it was asked for and how that was answered;
//! a snapshot ([`Op::Reset`], the journal written anew) starts over.

use crate::acp::thread::{Entry, Op, Tool, Usage};

use super::{Call, Event, Reading, ToolCall, Tokens};

/// Tool calls remembered as counted: those of a long thread's start come
/// back only in a snapshot, which starts over.
const COUNTED: usize = 512;

/// One line of the journal, its events to `out`.
pub fn line(text: &str, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    let Ok(op) = serde_json::from_str::<Op>(text) else { return };
    match op {
        Op::Reset { thread } => {
            reading.prompt = None;
            *reading = Reading { cwd: std::mem::take(&mut reading.cwd), session: thread.session.clone().unwrap_or_default(), ..Reading::default() };
            out(Event::Restart);
            for entry in thread.entries {
                push(entry, reading, out);
            }
            said(reading, out);
            if let Some(usage) = thread.usage {
                used(&usage, reading, out);
            }
        }
        Op::Push { entry } => push(entry, reading, out),
        Op::Append { ix, text } => match &mut reading.prompt {
            Some((at, prompt)) if *at == ix => {
                if prompt.len() <= super::MOST_CHARS * 4 {
                    prompt.push_str(&text);
                }
            }
            _ => {}
        },
        Op::Set { ix, entry: Entry::Tool(tool) } => counted(ix, &tool, reading, out),
        Op::Session { id } => reading.session = id,
        Op::Usage { usage } => used(&usage, reading, out),
        Op::Status { .. } => said(reading, out),
        _ => {}
    }
}

fn push(entry: Entry, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    said(reading, out);
    let ix = reading.entries;
    reading.entries += 1;
    match entry {
        Entry::User { text } => reading.prompt = Some((ix, text)),
        Entry::Tool(tool) => counted(ix, &tool, reading, out),
        _ => {}
    }
}

/// The prompt being written, whole now.
fn said(reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    if let Some((_, text)) = reading.prompt.take() {
        if !text.trim().is_empty() {
            out(Event::Prompt { text, at: 0 });
        }
    }
}

/// A tool call whose status is final, counted once.
fn counted(ix: usize, tool: &Tool, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    if !matches!(tool.status.as_str(), "completed" | "failed") || reading.counted.contains(&ix) {
        return;
    }
    reading.counted.insert(ix);
    while reading.counted.len() > COUNTED {
        reading.counted.pop_first();
    }
    let cwd = reading.cwd.clone();
    let first = tool.locations.first().map(|l| l.path.clone()).or_else(|| tool.diffs.first().map(|d| d.path.clone())).unwrap_or_default();
    let print = super::hash(format!("{}\n{}\n{first}", tool.kind, tool.title).as_bytes());
    let mut call = match tool.kind.as_str() {
        "execute" => Call::run(tool.terminal.as_deref().unwrap_or_else(|| tool.title.trim_matches('`'))),
        kind => {
            let name = match kind {
                "edit" | "delete" | "move" => "Edit",
                "read" => "Read",
                "search" => "Grep",
                "fetch" => "WebFetch",
                _ => tool.title.split_whitespace().next().unwrap_or("Tool"),
            };
            Call { tool: name.to_string(), target: super::relative(&first, &cwd), ..Call::default() }
        }
    };
    call.print = print;
    call.part = tool.locations.first().is_some_and(|l| l.line.is_some());
    if tool.kind == "read" {
        if let Some(name) = super::skill_of_path(&first) {
            out(Event::Skill { name });
        }
    }
    let mut done = ToolCall::of(call, tool.status == "completed", None, &tool.output);
    // Answered by you: a policy's or a variant's answer says "Allowed".
    if let Some(decided) = tool.decided.as_deref() {
        let by_app = decided.starts_with("Allowed: ") || decided.starts_with("Allowed by ideae") || decided == "The agent ended";
        let lower = decided.to_lowercase();
        let yes = ["allow", "yes", "accept", "approve"].iter().any(|w| lower.contains(w));
        done.asked = !by_app;
        done.refused = !yes;
    }
    let ok = done.ok && !done.refused;
    out(Event::ToolCall(done));
    if ok {
        let mut edits: Vec<&str> = tool.diffs.iter().map(|d| d.path.as_str()).collect();
        if matches!(tool.kind.as_str(), "edit" | "delete" | "move") {
            edits.extend(tool.locations.iter().map(|l| l.path.as_str()));
        }
        edits.sort_unstable();
        edits.dedup();
        for path in edits {
            out(Event::Edit { path: super::relative(path, &cwd) });
        }
    }
}

/// What the session used since it last said: its journal tells the whole
/// each time, less than before when that began anew. A cost of nothing is
/// a price not known.
fn used(usage: &Usage, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    let now = usage.session.map_or_else(Tokens::default, |t| Tokens { input: t.input, output: t.output, cache_read: t.cache_read, cache_write: t.cache_write });
    let before = std::mem::replace(&mut reading.totals, now);
    let grown = now.input >= before.input && now.output >= before.output && now.cache_read >= before.cache_read && now.cache_write >= before.cache_write;
    let tokens = if grown {
        Tokens { input: now.input - before.input, output: now.output - before.output, cache_read: now.cache_read - before.cache_read, cache_write: now.cache_write - before.cache_write }
    } else {
        now
    };
    let cost = usage.dollars().filter(|usd| *usd > 0.);
    if tokens != Tokens::default() || cost.is_some() {
        out(Event::Usage { tokens, cost });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::thread::{Diff, Location, Thread};
    use crate::sessions::{Digest, Kind, read_line};

    fn op(op: &Op) -> String {
        serde_json::to_string(op).unwrap()
    }

    /// A prompt written in parts, a command that fails, an edit allowed by
    /// you and one refused, each counted once however often it is set; a
    /// snapshot starts over.
    #[test]
    fn a_chat_s_journal_is_events() {
        let run = Tool { id: "t1".into(), title: "`cargo test`".into(), kind: "execute".into(), status: "in_progress".into(), ..Tool::default() };
        let edit = Tool { id: "t2".into(), title: "Edit src/a.rs".into(), kind: "edit".into(), status: "completed".into(), locations: vec![Location { path: "/w/t/src/a.rs".into(), line: None }], diffs: vec![Diff { path: "/w/t/src/a.rs".into(), old: Some("a".into()), new: "b".into() }], decided: Some("Allow once".into()), ..Tool::default() };
        let refused = Tool { id: "t3".into(), kind: "edit".into(), status: "failed".into(), locations: vec![Location { path: "/w/t/src/b.rs".into(), line: None }], decided: Some("Reject".into()), ..Tool::default() };
        let ops = [
            Op::Session { id: "acp-1".into() },
            Op::Push { entry: Entry::User { text: "Rename the field in the settings and in every place ".into() } },
            Op::Append { ix: 0, text: "that reads it, then run the tests".into() },
            Op::Push { entry: Entry::Tool(run.clone()) },
            Op::Set { ix: 1, entry: Entry::Tool(Tool { status: "failed".into(), output: "Exit code 1\nerror: test failed".into(), ..run.clone() }) },
            Op::Set { ix: 1, entry: Entry::Tool(Tool { status: "failed".into(), output: "again".into(), ..run.clone() }) },
            Op::Push { entry: Entry::Tool(edit.clone()) },
            Op::Push { entry: Entry::Tool(refused) },
            Op::Usage { usage: Usage { used: 1, size: 2, cost: Some("$0.42".into()), ..Usage::default() } },
        ];
        let mut reading = Reading { cwd: "/w/t".into(), ..Reading::default() };
        let mut events = Vec::new();
        for o in &ops {
            read_line(Kind::Acp, &op(o), &mut reading, &mut |e| events.push(e));
        }
        read_line(Kind::Acp, "not json", &mut reading, &mut |e| events.push(e));
        assert_eq!(reading.session, "acp-1");
        assert!(matches!(&events[0], Event::Prompt { text, .. } if text.ends_with("run the tests")), "{events:?}");
        let calls: Vec<&ToolCall> = events.iter().filter_map(|e| if let Event::ToolCall(c) = e { Some(c) } else { None }).collect();
        assert_eq!(calls.len(), 3, "the command once");
        assert_eq!((calls[0].call.head.as_str(), calls[0].ok, calls[0].exit), ("cargo test", false, Some(1)));
        assert!(calls[1].asked && !calls[1].refused && calls[2].asked && calls[2].refused);
        assert!(events.contains(&Event::Edit { path: "src/a.rs".into() }));
        assert!(!events.contains(&Event::Edit { path: "src/b.rs".into() }));
        assert!(events.contains(&Event::Usage { tokens: Tokens::default(), cost: Some(0.42) }));

        let mut digest = Digest::default();
        for e in events {
            digest.take(e);
        }
        assert_eq!(digest.edits["src/a.rs"], 1);
        // Written anew as a snapshot: read again from there, not on top.
        let thread = Thread { session: Some("acp-1".into()), entries: vec![Entry::User { text: "again".into() }, Entry::Tool(edit)], ..Thread::default() };
        read_line(Kind::Acp, &op(&Op::Reset { thread: Box::new(thread) }), &mut reading, &mut |e| digest.take(e));
        assert_eq!(digest.edits["src/a.rs"], 1);
        assert!(digest.commands.is_empty() && digest.cost.is_none());
    }

    /// Its tokens, told whole each time, are counted by what they grew;
    /// a session begun anew after its count was cleared, whole.
    #[test]
    fn a_chat_s_tokens_are_counted_once() {
        let told = |input, output, amount| Op::Usage { usage: Usage { session: Some(crate::acp::thread::Tokens { input, output, ..Default::default() }), amount: Some(amount), currency: Some("USD".into()), ..Usage::default() } };
        let ops = [told(100, 10, 0.001), told(100, 10, 0.001), told(250, 30, 0.002), Op::Usage { usage: Usage::default() }, told(400, 40, 0.)];
        let (mut reading, mut digest) = (Reading::default(), Digest::default());
        for o in &ops {
            read_line(Kind::Acp, &op(o), &mut reading, &mut |e| digest.take(e));
        }
        assert_eq!(digest.tokens, Tokens { input: 650, output: 70, ..Tokens::default() });
        assert_eq!(digest.cost, Some(0.002));
    }
}
