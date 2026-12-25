//! Agents an agent starts for parts of its work (Claude Code's subagents):
//! which a session has, what each was asked and how it went, and its
//! transcript read as a chat's entries, so the window shows it as it shows
//! a chat. No gpui: read where the agent runs.

pub mod acp;
pub mod claude;
pub mod codex;
pub mod opencode;

use std::collections::{BTreeMap, HashMap};
use std::io::{Read as _, Seek as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::acp::thread::{Entry, Op, Tool};

/// A subagent, as its files tell of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Child {
    /// The agent's id for it (`a1f3…`).
    pub id: String,
    /// `Explore`, `general-purpose`, an agent of the project's.
    pub kind: Option<String>,
    /// What it was asked to do, in a few words.
    pub about: Option<String>,
    pub model: Option<String>,
    /// Started to run while its agent went on.
    pub background: bool,
    /// The tool call of its agent's that started it.
    pub call: Option<String>,
    /// The subagent that started it, when one did.
    pub parent: Option<String>,
    /// The worktree it was given, when it was.
    pub worktree: Option<PathBuf>,
    /// Its agent says it ended.
    pub finished: bool,
    /// When it started and when it last wrote, Unix seconds (0: not known).
    pub started: u64,
    pub last: u64,
    pub transcript: PathBuf,
}

/// Tokens a model was paid for, as its answers count them.
pub use crate::transcript::Usage as Spent;

/// How a transcript is written: by the agent whose subagent it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    /// Claude Code's `agent-<id>.jsonl`.
    #[default]
    Claude,
    /// A Codex rollout, `rollout-<time>-<thread>.jsonl`.
    Codex,
    /// What ideae's plugin of OpenCode writes of a child session, `opencode-<session>.jsonl`.
    OpenCode,
    /// An ACP agent's child session's updates, as its host writes them, `acp-<session>.jsonl`.
    Acp,
}

impl Format {
    /// As its file is named.
    pub fn of(path: &Path) -> Format {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name.starts_with("rollout-") {
            Format::Codex
        } else if name.starts_with("opencode-") {
            Format::OpenCode
        } else if name.starts_with("acp-") {
            Format::Acp
        } else {
            Format::Claude
        }
    }
}

/// The most of a tool call's result an entry keeps.
const OUTPUT_KEPT: usize = 8000;

/// A subagent's transcript read as it grows, into a chat's entries, and
/// what it tells besides: its model, what it does now, what it changed and
/// what it used.
#[derive(Clone, Debug, Default)]
pub struct Reader {
    pub format: Format,
    /// How far the file was read.
    pub offset: u64,
    partial: Vec<u8>,
    entries: usize,
    /// Calls not answered yet, by id: where their entry is, and it.
    calls: HashMap<String, (usize, Tool)>,
    /// Entries by the id the agent gives them (OpenCode's parts, written again as they change).
    parts: HashMap<String, usize>,
    /// The model it runs, as its answers say.
    pub model: Option<String>,
    /// What it does now: its call not answered yet, in a few words.
    pub doing: Option<String>,
    /// Its thinking is kept without its words (Claude Code keeps only a signature).
    pub hidden_thinking: bool,
    /// The files its edits and writes changed, in the order it first did.
    /// Commands it ran may have changed others: they do not say.
    pub files: Vec<String>,
    /// Tokens by model (` fast` after one in fast mode).
    pub spent: BTreeMap<String, Spent>,
    /// What it cost as its agent counts it, where it does (OpenCode), USD.
    pub usd: f64,
    /// Tokens in its context now, and how many fit, where it says (ACP).
    pub context: Option<(u64, u64)>,
    /// Its turn over (true) or under way (false), where its transcript says.
    pub over: Option<bool>,
    /// Claude Code: its transcript's last word ended its turn (an answer that ends it, its handback taken), where its
    /// meta file leaves `finished` out (one started with no description, by a skill). Weaker than `over`: Claude Code
    /// may make it go on, so a word for one not heard of alone.
    pub turn_ended: bool,
    /// Claude Code: its handback's call, its result not read yet.
    handback: Option<String>,
    /// Claude Code: the answer whose usage was counted last.
    counted: crate::transcript::ByMessage,
    /// A Codex rollout's totals so far.
    totals: Spent,
    /// An ACP child's: the text being streamed (its kind, its entry), its calls as last told.
    streaming: Option<(&'static str, usize)>,
    acp_tools: HashMap<String, Tool>,
}

/// A file's length and, when it is longer than `offset`, its bytes from
/// there on: none when it has not grown.
pub fn read_from(path: &Path, offset: u64) -> std::io::Result<Option<(u64, Vec<u8>)>> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    if len == offset {
        return Ok(None);
    }
    if len < offset {
        return Ok(Some((len, Vec::new())));
    }
    file.seek(std::io::SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(len - offset).read_to_end(&mut bytes)?;
    Ok(Some((len, bytes)))
}

impl Reader {
    /// One for the transcript at `path`.
    pub fn of(path: &Path) -> Reader {
        Reader { format: Format::of(path), ..Reader::default() }
    }

    /// What came since the last read of the file: its entries' ops. A file
    /// that got shorter is read again from the start (`Op::Reset` first).
    pub fn read(&mut self, path: &Path) -> std::io::Result<Vec<Op>> {
        self.read_by(path, |offset| read_from(path, offset))
    }

    /// The same, the file's length and its bytes from an offset on given by
    /// `from` (a remote task's, through its host).
    pub fn read_by(&mut self, path: &Path, mut from: impl FnMut(u64) -> std::io::Result<Option<(u64, Vec<u8>)>>) -> std::io::Result<Vec<Op>> {
        let mut ops = Vec::new();
        let Some((len, mut bytes)) = from(self.offset)? else { return Ok(ops) };
        if len < self.offset {
            // Shorter: written anew, read again from its start.
            *self = Reader::of(path);
            ops.push(Op::Reset { thread: Box::default() });
            let Some((_, again)) = from(0)? else { return Ok(ops) };
            bytes = again;
        }
        self.offset += bytes.len() as u64;
        ops.extend(self.feed(&bytes));
        Ok(ops)
    }

    /// Bytes of the transcript, whole lines or not.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Op> {
        self.partial.extend_from_slice(bytes);
        let mut ops = Vec::new();
        while let Some(at) = self.partial.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=at).collect();
            if let Ok(v) = serde_json::from_slice::<Value>(&line) {
                match self.format {
                    Format::Claude => claude::line(self, &v, &mut ops),
                    Format::Codex => codex::line(self, &v, &mut ops),
                    Format::OpenCode => opencode::line(self, &v, &mut ops),
                    Format::Acp => acp::line(self, &v, &mut ops),
                }
            }
        }
        ops
    }

    fn push(&mut self, entry: Entry, ops: &mut Vec<Op>) -> usize {
        ops.push(Op::Push { entry });
        self.entries += 1;
        self.entries - 1
    }

    /// An entry the agent may write again (by `id`): set where it is, else pushed.
    fn put(&mut self, id: &str, entry: Entry, ops: &mut Vec<Op>) {
        match self.parts.get(id) {
            Some(&ix) => ops.push(Op::Set { ix, entry }),
            None => {
                let ix = self.push(entry, ops);
                self.parts.insert(id.to_string(), ix);
            }
        }
    }

    fn user(&mut self, text: &str, ops: &mut Vec<Op>) {
        if let Some(text) = Some(text.trim()).filter(|t| !t.is_empty()) {
            self.push(Entry::User { text: text.to_string() }, ops);
        }
    }

    fn said(&mut self, text: &str, ops: &mut Vec<Op>) {
        if let Some(text) = Some(text.trim()).filter(|t| !t.is_empty()) {
            self.push(Entry::Agent { text: text.to_string() }, ops);
        }
    }

    fn thought(&mut self, text: &str, ops: &mut Vec<Op>) {
        match Some(text.trim()).filter(|t| !t.is_empty()) {
            Some(text) => {
                self.push(Entry::Thought { text: text.to_string() }, ops);
            }
            None => self.hidden_thinking = true,
        }
    }

    /// A tool call made: its entry, at work till its answer.
    fn called(&mut self, tool: Tool, ops: &mut Vec<Op>) {
        self.doing = Some(tool.title.clone());
        let id = tool.id.clone();
        let ix = self.push(Entry::Tool(tool.clone()), ops);
        if !id.is_empty() {
            self.calls.insert(id, (ix, tool));
        }
    }

    /// A call's answer: its entry done or failed, with what it gave.
    fn answered(&mut self, id: &str, ok: bool, text: &str, ops: &mut Vec<Op>) {
        let Some((ix, mut tool)) = self.calls.remove(id) else { return };
        let text = crate::said::cap(text.trim(), OUTPUT_KEPT);
        tool.status = if ok { "completed" } else { "failed" }.into();
        if !text.is_empty() {
            tool.output = if tool.output.is_empty() { text } else { format!("{}\n{text}", tool.output) };
        }
        if tool.kind == "edit" && ok {
            for at in &tool.locations {
                self.edited(&at.path);
            }
        }
        if self.calls.is_empty() {
            self.doing = None;
        }
        ops.push(Op::Set { ix, entry: Entry::Tool(tool) });
    }

    fn edited(&mut self, path: &str) {
        if !path.is_empty() && !self.files.iter().any(|f| f == path) {
            self.files.push(path.to_string());
        }
    }
}

/// Seconds between two moments, said short: `45s`, `3m 12s`, `1h 5m`.
pub fn took(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

#[cfg(test)]
#[test]
fn a_time_said_short() {
    assert_eq!([took(0), took(59), took(192), took(3900)], ["0s", "59s", "3m 12s", "1h 5m"]);
}
