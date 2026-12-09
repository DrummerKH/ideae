//! What agents' past sessions tell of a project. Every agent's transcript
//! (Claude Code's, Codex's rollouts, a chat's journal) is read into one
//! stream of [`Event`]s, and those into a digest per session: commands run
//! and how they went, results too large, the same call again and again,
//! files changed, skills loaded, prompts, what it used. The digests are kept
//! in an index read on from where it stopped as a transcript grows; from all
//! of them come findings ([`rules`]), each with something to do. A prompt
//! or an error is kept short, what looks like a secret masked first.
//! No gpui: the daemon could keep it too.

pub mod acp;
pub mod claude;
pub mod codex;
mod rules;

pub use rules::{Action, Context, Finding, Skill, findings};

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read as _, Seek as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Bumped when what is read changes: an index of before is read again.
const VERSION: u32 = 7;
/// A result this long is one an agent should not have asked for whole.
const BIG: usize = 50_000;
/// The same call this many times in a row: going round.
const ROUND: u32 = 3;
/// What of an error or a command is kept.
const KEPT: usize = 200;
/// What of a prompt is kept.
const SAID: usize = 400;
/// The tail of what was read, hashed: unchanged, a grown file is read on.
const TAIL: u64 = 4096;
/// An index is kept under this size: the sessions written longest ago go.
const MOST_BYTES: usize = 16 << 20;
const MOST_FILES: usize = 600;
/// What a session's digest keeps at most of each.
const MOST_COMMANDS: usize = 64;
const MOST_EDITS: usize = 256;
const MOST_PROMPTS: usize = 24;
/// How deep the folder of a rule for files outside the project goes: one
/// folder of the home or the system's, not each file's own.
const OUTSIDE_DEPTH: usize = 3;
const MOST_FEW: usize = 32;
/// What a call is counted at when a session says nothing of its tokens.
const DEFAULT_CALL: u64 = 2_000;
/// A prompt shorter than this is a command ("go on"), longer a document.
const FEWEST_WORDS: usize = 8;
const MOST_CHARS: usize = 4000;
/// Hashes of a prompt's signature ([`signature`]).
pub const SIG: usize = 32;

/// Whose transcript it is: how it is read.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Claude Code's `<config>/projects/<folder>/<id>.jsonl` (GLM's too).
    #[default]
    Claude,
    /// Codex's `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-….jsonl`.
    Codex,
    /// A chat agent's journal, as ideae's ACP host keeps it.
    Acp,
}

/// Which of a task's agents had the session.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Of {
    /// The task's own agent.
    #[default]
    Main,
    /// A question asked aside.
    Question,
    /// An agent a session started for a part of its work (Claude Code's
    /// `<id>/subagents/`): its work counts as that session's.
    Subagent,
}

/// A transcript to read: its file, whose it is, and the folder it ran in
/// when the file does not say (a chat's journal).
#[derive(Clone, Debug, PartialEq)]
pub struct Transcript {
    pub path: PathBuf,
    pub kind: Kind,
    pub of: Of,
    pub cwd: Option<PathBuf>,
}

impl Transcript {
    pub fn new(path: PathBuf, kind: Kind, of: Of) -> Self {
        Transcript { path, kind, of, cwd: None }
    }
}

/// Tokens a session used.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    pub fn add(&mut self, other: &Tokens) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
    }

    /// What they cost, as tokens of input would: by how models are priced
    /// (output five times input, a write to the cache a quarter more, a
    /// read from it a tenth). For comparing sessions, not for money.
    pub fn weight(&self) -> u64 {
        self.input + self.cache_write + self.cache_write / 4 + self.cache_read / 10 + self.output * 5
    }
}

/// What a transcript tells, whichever agent wrote it.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// You said this to the agent (whole: the digest keeps it short); `at`
    /// in seconds since 1970, 0 when not known.
    Prompt { text: String, at: u64 },
    ToolCall(ToolCall),
    /// A file changed, as the call that changed it was given it.
    Edit { path: String },
    /// A skill loaded.
    Skill { name: String },
    /// Tokens used since the last such event, and what the session cost
    /// so far when the agent says (a chat's).
    Usage { tokens: Tokens, cost: Option<f64> },
    /// The conversation was compacted.
    Compact,
    /// What was read before is replaced (a chat's journal written anew as
    /// one snapshot): the digest starts over.
    Restart,
}

/// A tool call and how it went.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolCall {
    pub call: Call,
    pub ok: bool,
    /// A command's exit code, when known.
    pub exit: Option<i32>,
    /// Characters of its result.
    pub out_len: usize,
    /// The line of its result that says what went wrong, short and masked.
    pub error: Option<String>,
    /// It never ran: refused by you, a rule or a check.
    pub refused: bool,
    /// You were asked whether it may run, and how many seconds it waited
    /// for your answer where that is known.
    pub asked: bool,
    pub waited: u64,
}

impl ToolCall {
    /// `call` given `output`.
    pub fn of(call: Call, ok: bool, exit: Option<i32>, output: &str) -> Self {
        let exit = exit.or_else(|| if call.head.is_empty() { None } else { exit_code(output) });
        let ok = ok && exit.is_none_or(|e| e == 0);
        ToolCall { call, ok, exit, out_len: output.chars().count(), error: if ok { None } else { error_line(output) }, refused: false, asked: false, waited: 0 }
    }
}

/// A tool call, as the digest counts it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Call {
    /// The tool by Claude Code's name for it: a command is `Bash` whoever ran it.
    pub tool: String,
    /// A command's program and what it does (`cargo test`, `npm run build`).
    pub head: String,
    /// The command, short and masked.
    pub command: String,
    /// The file it reads, relative to the session's folder.
    pub target: String,
    /// It reads a part of the file (an offset, a limit), not all of it.
    pub part: bool,
    /// The call with its input, hashed: the same again is the same print.
    pub print: u64,
    /// A tool's arguments, but a command's: each value hashed, with its
    /// shape ([`shape`]); what changed between a failed call and the next
    /// that worked is told by them.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<String, (u64, String)>,
}

impl Call {
    /// A call of Claude Code's tools, by their input.
    pub fn of(tool: &str, input: &serde_json::Value, cwd: &str) -> Self {
        let command = input["command"].as_str().unwrap_or_default();
        let target = input["file_path"].as_str().or_else(|| input["path"].as_str()).or_else(|| input["notebook_path"].as_str()).map(|p| relative(p, cwd)).unwrap_or_default();
        let mut call = Call::run(command);
        call.tool = tool.to_string();
        call.target = target;
        call.part = !input["offset"].is_null() || !input["limit"].is_null();
        call.print = hash(format!("{tool}\n{input}").as_bytes());
        if tool != "Bash" {
            call.args = args_of(input);
        }
        call
    }

    /// A command run in a shell.
    pub fn run(command: &str) -> Self {
        Call {
            tool: "Bash".into(),
            head: if command.is_empty() { String::new() } else { command_head(command) },
            command: crate::said::cap(&mask(command.lines().next().unwrap_or_default()), KEPT),
            print: hash(format!("Bash\n{command}").as_bytes()),
            ..Call::default()
        }
    }

    /// How it is named in a finding.
    pub fn label(&self) -> String {
        match (self.head.is_empty(), self.target.is_empty()) {
            (false, _) => format!("{}: {}", self.tool, self.command),
            (_, false) => format!("{} {}", self.tool, self.target),
            _ => self.tool.clone(),
        }
    }

    /// What allows it in Claude Code's settings: `Bash(cargo test:*)`, `WebFetch`.
    /// A file outside the project is asked for by its folder, not the
    /// project's own files: `Read(//home/me/.cache/**)`.
    pub fn allow_rule(&self) -> String {
        if self.tool == "Bash" && !self.head.is_empty() {
            return format!("Bash({}:*)", self.head);
        }
        if matches!(self.tool.as_str(), "Read" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "Glob" | "Grep") && self.target.starts_with('/') {
            let folders: Vec<&str> = Path::new(&self.target)
                .parent()
                .into_iter()
                .flat_map(|p| p.components())
                .filter_map(|c| match c {
                    std::path::Component::Normal(part) => part.to_str(),
                    _ => None,
                })
                .take(OUTSIDE_DEPTH)
                .collect();
            if !folders.is_empty() {
                let tool = if self.tool == "MultiEdit" { "Edit" } else { self.tool.as_str() };
                return format!("{tool}(//{}/**)", folders.join("/"));
            }
        }
        self.tool.clone()
    }

    /// It runs the project's tests.
    pub fn is_test(&self) -> bool {
        // Looking for "test" with grep, or printing a file, runs none.
        let program = self.head.split(' ').next().unwrap_or_default();
        if matches!(program, "grep" | "rg" | "ag" | "find" | "fd" | "cat" | "sed" | "awk" | "head" | "tail" | "ls" | "echo" | "printf" | "less" | "wc" | "git") {
            return false;
        }
        const HEADS: [&str; 26] = [
            "cargo test", "cargo nextest", "go test", "pytest", "npm test", "npm run test", "yarn test", "yarn run test", "pnpm test", "pnpm run test", "bun test", "jest", "vitest", "phpunit",
            "make test", "make check", "check.sh", "test.sh", "rspec", "mix test", "dotnet test", "mvn test", "gradle test", "gradlew test", "deno test", "ctest",
        ];
        if HEADS.contains(&self.head.as_str()) || self.head.starts_with("tox") || self.head.ends_with(" test") {
            return true;
        }
        let command = self.command.to_lowercase();
        ["pytest", "phpunit", "jest", "vitest", "unittest"].iter().any(|t| command.contains(t))
    }
}

/// A command run, over a session.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Cmd {
    pub runs: u32,
    pub fails: u32,
    /// Characters of what its failed runs gave back.
    pub fail_chars: u64,
    /// Its error lines, short and masked, with how often.
    pub errors: BTreeMap<String, u32>,
    /// The exit codes of its failed runs, where known, with how often.
    pub exits: BTreeMap<i32, u32>,
    /// Times a failed run was followed by one that worked written otherwise
    /// (another flag, folder, variable): the first such pair.
    pub fixed_by_args: u32,
    pub failed: String,
    pub fixed: String,
    /// Times a failed run was followed by a change of files and then the
    /// same run working: the code's fault, not the command's or the machine's.
    pub fixed_by_edit: u32,
    /// The last run, when it failed, and whether files changed since.
    last_fail: String,
    edited: bool,
}

/// A file read with the Read tool, over a session.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Reads {
    /// Whole reads, and the characters they gave.
    pub whole: u32,
    pub chars: u64,
    /// Of those, the ones after the first: read whole again.
    pub again: u32,
    pub again_chars: u64,
    /// The longest whole read.
    pub longest: u64,
    /// Reads of a part of it (an offset, a limit) after a whole one.
    pub parts_after: u32,
}

/// The same call made again and again in a row.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Loop {
    /// The calls past the first, and the characters they gave.
    pub repeats: u32,
    pub chars: u64,
    /// It failed each time, with this.
    pub failed: bool,
    pub error: String,
}

/// Tests that failed after a file was changed, over a session.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Broke {
    pub times: u32,
    /// The error the last of them gave.
    pub error: String,
}

/// A tool other than a command, over a session: its calls, those that
/// failed and with what, and the arguments a failed call had otherwise
/// than the next that worked.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ToolStat {
    pub calls: u32,
    pub errors: u32,
    pub lines: BTreeMap<String, u32>,
    pub fixes: BTreeMap<String, ArgFix>,
    last_fail: Option<BTreeMap<String, (u64, String)>>,
}

/// An argument changed from a failed call to the next that worked: how
/// often, and its shape in each (never its value).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ArgFix {
    pub times: u32,
    pub failed: String,
    pub worked: String,
}

impl ToolStat {
    fn heard(&mut self, call: &Call, ok: bool, error: Option<&str>) {
        // A service down or busy says nothing of how the tool was called.
        if !ok && error.is_some_and(transient) {
            return;
        }
        self.calls += 1;
        if !ok {
            self.errors += 1;
            if let Some(line) = error {
                if let Some(n) = bounded(&mut self.lines, line.to_string(), 8) {
                    *n += 1;
                }
            }
            self.last_fail = Some(call.args.clone());
            return;
        }
        let Some(failed) = self.last_fail.take() else { return };
        let keys: BTreeSet<&String> = failed.keys().chain(call.args.keys()).collect();
        for key in keys {
            let (was, now) = (failed.get(key), call.args.get(key));
            if was.map(|v| v.0) == now.map(|v| v.0) {
                continue;
            }
            if let Some(fix) = bounded(&mut self.fixes, key.clone(), 8) {
                fix.times += 1;
                fix.failed = was.map_or_else(|| "left out".to_string(), |v| v.1.clone());
                fix.worked = now.map_or_else(|| "left out".to_string(), |v| v.1.clone());
            }
        }
    }
}

/// An error of a service that was down, slow or busy, not of the call.
pub fn transient(error: &str) -> bool {
    let e = error.to_lowercase();
    ["unavailable", "timed out", "timeout", "rate limit", "too many requests", "overloaded", "status 502", "status 503", "status 504", "bad gateway", "try again later", "connection reset"]
        .iter()
        .any(|w| e.contains(w))
}

/// Words that read as an instruction to keep: short, one thing, no list of
/// what to do this time. What ideae itself puts in agents' input, in a
/// form it once had without its mark, is none of yours.
fn standing(text: &str) -> bool {
    const IDEAE_SAID: [&str; 2] = ["[Sent by ideae", "You were answering a question in "];
    let lines = text.lines().filter(|l| {
        let l = l.trim_start();
        l.starts_with("- ") || l.starts_with("* ") || l.split_once(['.', ')']).is_some_and(|(n, _)| !n.is_empty() && n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit()))
    });
    !IDEAE_SAID.iter().any(|p| text.starts_with(p)) && text.split_whitespace().count() <= 60 && lines.count() <= 1 && !text.contains("[Image #")
}

/// A tool's arguments: each value hashed, with its shape.
pub fn args_of(input: &serde_json::Value) -> BTreeMap<String, (u64, String)> {
    let Some(map) = input.as_object() else { return BTreeMap::new() };
    map.iter().take(16).map(|(k, v)| (k.clone(), (hash(v.to_string().as_bytes()), shape(v)))).collect()
}

/// What a value is like, without what it is: `a date (YYYY-MM-DD)`,
/// `a number`, `text of 40 characters`; a short code by its letters and
/// digits (`aa-0000`).
pub fn shape(value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Null => "null".into(),
        Value::Bool(_) => "true or false".into(),
        Value::Number(n) if n.is_i64() || n.is_u64() => "a whole number".into(),
        Value::Number(_) => "a number".into(),
        Value::Array(items) => match items.first() {
            Some(first) => format!("a list of {} ({} each)", items.len(), shape(first)),
            None => "an empty list".into(),
        },
        Value::Object(map) => format!("an object of {}", map.keys().take(6).cloned().collect::<Vec<_>>().join(", ")),
        Value::String(s) => text_shape(s),
    }
}

fn text_shape(s: &str) -> String {
    let n = s.chars().count();
    let pattern: String = s.chars().map(|c| if c.is_ascii_digit() { '0' } else if c.is_alphabetic() { 'a' } else { c }).collect();
    let date = |p: &str| p.len() >= 10 && p.get(..10) == Some("0000-00-00");
    if n == 0 {
        "an empty text".into()
    } else if pattern == "0000-00-00" {
        "a date (YYYY-MM-DD)".into()
    } else if date(&pattern) && pattern.get(10..11) == Some("a") {
        let zone = if s.ends_with('Z') { "Z" } else if pattern.len() > 19 && pattern.get(pattern.len() - 6..pattern.len() - 5).is_some_and(|c| c == "+" || c == "-") { "+HH:MM" } else { "" };
        format!("a time (YYYY-MM-DDTHH:MM:SS{zone})")
    } else if date(&pattern) && pattern.get(10..11) == Some(" ") {
        "a date and time (YYYY-MM-DD HH:MM:SS)".into()
    } else if s.parse::<f64>().is_ok() {
        "a number in text".into()
    } else if s.starts_with('/') || s.starts_with("~/") || s.contains(":\\") {
        "a path".into()
    } else if s.contains("://") {
        "an address".into()
    } else if n <= 24 && !s.contains(' ') && s.chars().any(|c| c.is_ascii_digit()) {
        // A code's form, its letters and digits hidden: `aa-0000`.
        format!("text like {pattern}")
    } else {
        format!("text of {n} characters")
    }
}

/// An error line made the same whichever command, path or number it
/// names: digits, quoted parts and paths left out.
pub fn normal_error(line: &str) -> String {
    let mut out = String::new();
    for word in line.split_whitespace() {
        let quoted = ["'", "\"", "`"].iter().any(|q| word.starts_with(q));
        let word = if word.contains('/') || word.contains('\\') || quoted || word.chars().all(|c| c.is_ascii_digit() || !c.is_alphanumeric()) {
            "…".to_string()
        } else {
            word.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect::<String>().to_lowercase()
        };
        if !(word == "…" && out.ends_with('…')) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&word);
        }
    }
    out
}

/// A program an agent runs to look around or for a one-off: its failure
/// (grep finding nothing, a path that is not there) is not a problem.
pub fn exploratory(head: &str) -> bool {
    let program = head.split(' ').next().unwrap_or(head);
    matches!(
        program,
        "grep" | "rg" | "ag" | "cat" | "ls" | "find" | "fd" | "sed" | "awk" | "head" | "tail" | "wc" | "echo" | "printf" | "python" | "python3" | "node" | "mkdir" | "rm" | "cp" | "mv"
            | "touch" | "pwd" | "which" | "type" | "test" | "[" | "file" | "stat" | "du" | "df" | "ps" | "kill" | "pkill" | "jq" | "diff" | "tree" | "xargs" | "sort" | "uniq" | "cut" | "tr"
            | "readlink" | "realpath" | "basename" | "dirname" | "less" | "more" | "env" | "date" | "sleep" | "true" | "false" | "curl" | "wget" | "lsof" | "pgrep" | "nl" | "od" | "xxd"
    )
}

/// A prompt, as kept: short and masked, and its signature ([`signature`]).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Said {
    pub text: String,
    pub sig: Vec<u32>,
    pub at: u64,
}

/// How often a tool's call waited for you, for how long where known, and
/// how often you refused it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Asked {
    pub asked: u32,
    pub refused: u32,
    pub secs: u64,
}

/// What a session holds for the findings.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Digest {
    /// By the command's head.
    pub commands: BTreeMap<String, Cmd>,
    /// Files read with the Read tool, by path.
    pub reads: BTreeMap<String, Reads>,
    /// Commands whose output was [`BIG`] characters or more, by head: how
    /// often, and the characters in all.
    pub dumps: BTreeMap<String, (u32, u64)>,
    /// Calls made [`ROUND`] times or more in a row, by label.
    pub loops: BTreeMap<String, Loop>,
    /// Files changed, relative to the session's folder, with how often.
    pub edits: BTreeMap<String, u32>,
    /// Files whose change was followed by a failing test run.
    pub broke: BTreeMap<String, Broke>,
    /// Skills loaded, by name.
    pub skills: BTreeSet<String>,
    /// Your prompts, the first of them.
    pub prompts: Vec<Said>,
    /// How many prompts you sent in all: its turns, what a long session's
    /// cost and calls are measured by.
    pub turns: u32,
    /// Calls that waited for your permission, by what would allow them.
    pub asked: BTreeMap<String, Asked>,
    pub tokens: Tokens,
    /// What the agent said the session cost, in dollars.
    pub cost: Option<f64>,
    pub compacts: u32,
    pub calls: u32,
    /// Characters of all tool results, and the largest with its call.
    pub out_chars: u64,
    pub largest: (String, u64),
    /// The test commands it ran; its test runs and those that failed.
    pub tests: BTreeSet<String>,
    pub test_runs: u32,
    pub test_fails: u32,
    /// Files changed since the tests last ran.
    pub untested: bool,
    since_test: BTreeSet<String>,
    /// Calls of each tool (a command's by its head), and how tools other
    /// than commands went.
    pub per_tool: BTreeMap<String, u32>,
    pub tools: BTreeMap<String, ToolStat>,
    /// Characters of reads of a file already read since the last
    /// compaction, and of which files; what was read since it.
    pub reread_chars: u64,
    pub read_chars: u64,
    pub rereads: BTreeMap<String, (u32, u64)>,
    in_context: BTreeSet<String>,
    /// The last call and how often it came in a row.
    last: u64,
    times: u32,
}

fn bounded<K: Ord, V: Default>(map: &mut BTreeMap<K, V>, key: K, most: usize) -> Option<&mut V> {
    if map.len() >= most && !map.contains_key(&key) {
        return None;
    }
    Some(map.entry(key).or_default())
}

impl Digest {
    pub fn take(&mut self, event: Event) {
        match event {
            Event::Restart => *self = Digest::default(),
            Event::Prompt { text, at } => self.said(&text, at),
            Event::ToolCall(call) => self.called(call),
            Event::Edit { path } => {
                for cmd in self.commands.values_mut().filter(|c| !c.last_fail.is_empty()) {
                    cmd.edited = true;
                }
                if self.since_test.len() < MOST_FEW {
                    self.since_test.insert(path.clone());
                }
                if let Some(n) = bounded(&mut self.edits, path, MOST_EDITS) {
                    *n += 1;
                }
                self.untested = true;
            }
            Event::Skill { name } => {
                if self.skills.len() < MOST_FEW {
                    self.skills.insert(name);
                }
            }
            Event::Usage { tokens, cost } => {
                self.tokens.add(&tokens);
                if let Some(cost) = cost {
                    self.cost = Some(self.cost.unwrap_or(0.).max(cost));
                }
            }
            Event::Compact => {
                self.compacts += 1;
                // What was read before is out of the context now: read again, it is not again.
                self.in_context.clear();
            }
        }
    }

    fn said(&mut self, text: &str, at: u64) {
        let text = text.trim();
        if !text.starts_with("[Sent by ideae") {
            self.turns += 1;
        }
        if self.prompts.len() >= MOST_PROMPTS || !standing(text) {
            return;
        }
        let Some(sig) = signature(text) else { return };
        self.prompts.push(Said { text: crate::said::cap(&mask_text(text), SAID), sig, at });
    }

    /// What a call cost on average, in tokens as input would: what a call
    /// made in vain is counted at.
    pub fn per_call(&self) -> u64 {
        match self.tokens.weight() / u64::from(self.calls.max(1)) {
            0 => DEFAULT_CALL,
            n => n,
        }
    }

    fn called(&mut self, t: ToolCall) {
        let call = &t.call;
        let chars = t.out_len as u64;
        self.calls += 1;
        self.out_chars += chars;
        if chars > self.largest.1 {
            self.largest = (call.label(), chars);
        }
        if t.asked {
            if let Some(a) = bounded(&mut self.asked, call.allow_rule(), MOST_FEW) {
                a.asked += 1;
                a.refused += u32::from(t.refused);
                a.secs += t.waited;
            }
        }
        // A file read again with what it gave is a re-read (`in_context`), not a wait.
        let reread = t.ok && call.tool == "Read";
        if call.print == self.last && !reread {
            self.times += 1;
            if self.times >= ROUND {
                let label = call.label();
                let first = self.times == ROUND;
                if let Some(l) = bounded(&mut self.loops, label, MOST_FEW) {
                    // Found at the third: the second was a repeat too.
                    l.repeats += if first { ROUND - 1 } else { 1 };
                    l.chars += if first { chars * u64::from(ROUND - 1) } else { chars };
                    l.failed = !t.ok;
                    l.error = t.error.clone().unwrap_or_default();
                }
            }
        } else {
            self.last = call.print;
            self.times = 1;
        }
        if t.refused {
            return;
        }
        let tool = if call.head.is_empty() { call.tool.clone() } else { format!("{}({})", call.tool, call.head) };
        if let Some(n) = bounded(&mut self.per_tool, tool, MOST_COMMANDS) {
            *n += 1;
        }
        if call.head.is_empty() && call.tool != "Read" && !call.tool.is_empty() {
            if let Some(stat) = bounded(&mut self.tools, call.tool.clone(), MOST_FEW) {
                stat.heard(call, t.ok, t.error.as_deref());
            }
        }
        if call.tool == "Read" && !call.target.is_empty() {
            self.read_chars += chars;
            if self.in_context.contains(&call.target) {
                self.reread_chars += chars;
                if let Some((n, c)) = bounded(&mut self.rereads, call.target.clone(), MOST_FEW) {
                    *n += 1;
                    *c += chars;
                }
            } else if self.in_context.len() < MOST_EDITS {
                self.in_context.insert(call.target.clone());
            }
            if let Some(r) = bounded(&mut self.reads, call.target.clone(), MOST_EDITS) {
                if call.part {
                    r.parts_after += u32::from(r.whole > 0);
                } else {
                    if r.whole > 0 {
                        r.again += 1;
                        r.again_chars += chars;
                    }
                    r.whole += 1;
                    r.chars += chars;
                    r.longest = r.longest.max(chars);
                }
            }
        }
        if call.head.is_empty() {
            return;
        }
        if chars >= BIG as u64 {
            if let Some((n, all)) = bounded(&mut self.dumps, call.head.clone(), MOST_FEW) {
                *n += 1;
                *all += chars;
            }
        }
        if call.is_test() {
            self.untested = false;
            self.test_runs += 1;
            if self.tests.len() < 8 {
                self.tests.insert(call.head.clone());
            }
            if !t.ok {
                self.test_fails += 1;
                for file in &self.since_test {
                    if let Some(b) = bounded(&mut self.broke, file.clone(), MOST_EDITS) {
                        b.times += 1;
                        b.error = t.error.clone().unwrap_or_default();
                    }
                }
            }
            self.since_test.clear();
        }
        let Some(cmd) = bounded(&mut self.commands, call.head.clone(), MOST_COMMANDS) else { return };
        cmd.runs += 1;
        if !t.ok {
            cmd.fails += 1;
            cmd.fail_chars += chars;
            if let Some(line) = t.error.clone() {
                if let Some(n) = bounded(&mut cmd.errors, line, 8) {
                    *n += 1;
                }
            }
            if let Some(exit) = t.exit {
                if let Some(n) = bounded(&mut cmd.exits, exit, 8) {
                    *n += 1;
                }
            }
            if cmd.failed.is_empty() {
                cmd.failed = call.command.clone();
            }
            cmd.last_fail = call.command.clone();
            cmd.edited = false;
        } else {
            if cmd.edited && call.command == cmd.last_fail {
                cmd.fixed_by_edit += 1;
            }
            cmd.edited = false;
            if !cmd.last_fail.is_empty() && call.command != cmd.last_fail {
                cmd.fixed_by_args += 1;
                if cmd.fixed.is_empty() {
                    cmd.failed = std::mem::take(&mut cmd.last_fail);
                    cmd.fixed = call.command.clone();
                }
            }
            cmd.last_fail.clear();
        }
    }
}

/// Where reading a transcript stands, whoever's it is: its folder and
/// session, calls whose results have not come yet, and what a kind of
/// transcript needs to read on.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Reading {
    pub cwd: String,
    /// The agent's id for the session.
    pub session: String,
    /// Calls by their id, with when they were made.
    pub open: BTreeMap<String, Open>,
    /// Claude Code: the message whose usage was counted last (each of its
    /// parts is a line of its own, with the same usage).
    pub message: String,
    /// Codex: the totals its last count said.
    pub totals: Tokens,
    /// A chat: how many entries its thread has, the tool calls among them
    /// counted already, and the prompt still being written.
    pub entries: usize,
    pub counted: BTreeSet<usize>,
    pub prompt: Option<(usize, String)>,
}

/// A call made, its result not come yet.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Open {
    pub call: Call,
    /// Seconds since 1970, 0 when not known.
    pub at: u64,
    /// The files it changes once it is done.
    pub edits: Vec<String>,
}

impl Reading {
    /// A call made; one whose result never came (the agent stopped) is not
    /// kept for ever.
    pub fn opened(&mut self, id: String, open: Open) {
        if self.open.len() >= 64 {
            let first = self.open.keys().next().cloned();
            if let Some(first) = first {
                self.open.remove(&first);
            }
        }
        self.open.insert(id, open);
    }
}

/// One line of a transcript of `kind`, its events to `out`.
pub fn read_line(kind: Kind, text: &str, reading: &mut Reading, out: &mut dyn FnMut(Event)) {
    match kind {
        Kind::Claude => claude::line(text, reading, out),
        Kind::Codex => codex::line(text, reading, out),
        Kind::Acp => acp::line(text, reading, out),
    }
}

/// A transcript as last read.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Entry {
    pub kind: Kind,
    pub of: Of,
    pub len: u64,
    pub mtime: u64,
    /// Read up to here, and the hash of what is before it.
    pub offset: u64,
    pub tail: u64,
    pub reading: Reading,
    pub digest: Digest,
}

/// The sessions of a project, read.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Index {
    pub version: u32,
    pub files: BTreeMap<PathBuf, Entry>,
    /// The newest of the transcripts let go for the bounds: one no newer is
    /// not read again, and they would be let go again.
    #[serde(default)]
    pub dropped_to: u64,
}

/// FNV-1a: the same in every run and build.
pub fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// `path` relative to `cwd` when it is in it.
pub fn relative(path: &str, cwd: &str) -> String {
    match Path::new(path).strip_prefix(cwd) {
        Ok(rel) if !cwd.is_empty() => rel.display().to_string(),
        _ => path.to_string(),
    }
}

/// What looks like a secret, masked: a long run of letters and digits
/// together, a value given to a key, token, secret or password.
pub fn mask(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut hide_next = false;
    for (n, word) in text.split(' ').enumerate() {
        if n > 0 {
            out.push(' ');
        }
        let lower = word.to_lowercase();
        let named = ["key", "token", "secret", "password", "passwd"].iter().any(|k| lower.contains(k));
        if let Some((name, _)) = word.split_once('=').filter(|_| named) {
            out.push_str(name);
            out.push_str("=•••");
        } else if hide_next || secret_like(word) {
            out.push_str("•••");
        } else {
            out.push_str(word);
        }
        hide_next = named && !word.contains('=') && (lower.starts_with('-') || lower.ends_with(':'));
    }
    out
}

/// [`mask`] of every line of a text, its lines kept.
pub fn mask_text(text: &str) -> String {
    text.split('\n').map(|line| mask(&line.replace('\t', " "))).collect::<Vec<_>>().join("\n")
}

fn secret_like(word: &str) -> bool {
    let run = word.trim_matches(|c: char| !c.is_alphanumeric());
    run.chars().count() >= 24 && run.chars().all(|c| c.is_ascii_alphanumeric() || "_-+/=".contains(c)) && run.chars().any(|c| c.is_ascii_digit()) && run.chars().any(|c| c.is_ascii_alphabetic())
}

/// A command's program and what it does: `cargo test`, `npm run build`,
/// `git push`; what sets up around it (`cd x &&`, variables, `sudo`) left out.
pub fn command_head(command: &str) -> String {
    let first = command.lines().next().unwrap_or_default();
    let parts = first.split("&&").flat_map(|p| p.split(';')).map(|p| p.split('|').next().unwrap_or_default().trim());
    for part in parts {
        let mut words = part.split_whitespace().peekable();
        while let Some(w) = words.peek() {
            let env = w.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
            // A shell's own words before the command of a loop or a branch.
            if env || matches!(*w, "sudo" | "time" | "nice" | "env" | "command" | "exec" | "do" | "then" | "else" | "{" | "(") {
                words.next();
            } else if *w == "timeout" {
                words.next();
                words.next();
            } else {
                break;
            }
        }
        let Some(program) = words.next() else { continue };
        let program = program.rsplit('/').next().unwrap_or(program).trim_matches(|c| c == '"' || c == '\'');
        if matches!(program, "cd" | "export" | "source" | "." | "set" | "pushd" | "echo" | "sleep" | "true" | "") {
            continue;
        }
        // A loop's or a branch's head, a flag or a word cut out of a path: no program to tell.
        if matches!(program, "for" | "while" | "until" | "if" | "case" | "done" | "fi" | "esac" | "}" | ")")
            || !program.starts_with(|c: char| c.is_ascii_alphabetic() || c == '.' || c == '_')
            || !program.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
        {
            continue;
        }
        let word = |w: Option<&str>| w.filter(|w| !w.starts_with('-') && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_:".contains(c)) && w.chars().any(|c| c.is_ascii_alphabetic())).map(str::to_string);
        let mut head = program.to_string();
        if let Some(sub) = word(words.next()) {
            head = format!("{head} {sub}");
            if matches!(program, "npm" | "yarn" | "pnpm" | "bun" | "make" | "just") && sub == "run" {
                if let Some(script) = word(words.next()) {
                    head = format!("{head} {script}");
                }
            }
        }
        return head;
    }
    String::new()
}

/// The line of an output that says what went wrong: the first that says
/// error or failed, else the first; short and masked.
pub fn error_line(output: &str) -> Option<String> {
    let lines = || output.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines().find(|l| {
        let lower = l.to_lowercase();
        (lower.contains("error") || lower.contains("failed") || lower.contains("not found")) && !lower.starts_with("exit code")
    });
    let line = line.or_else(|| lines().find(|l| !l.to_lowercase().starts_with("exit code")))?;
    Some(crate::said::cap(&mask(line), KEPT))
}

/// A command's exit code as the head of its output says it: `Exit code
/// 101`, `Exit code: 1`, `Process exited with code 2`.
pub fn exit_code(output: &str) -> Option<i32> {
    output.trim_start().lines().take(5).find_map(|line| {
        let line = line.trim().to_lowercase();
        let rest = line.strip_prefix("exit code").or_else(|| line.strip_prefix("process exited with code")).or_else(|| line.strip_prefix("exited with code"))?;
        rest.trim_start_matches([':', ' ']).split(|c: char| !(c.is_ascii_digit() || c == '-')).next()?.parse().ok()
    })
}

/// A skill's name when `path` is its SKILL.md: read, it is loaded.
pub fn skill_of_path(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let dir = path.strip_suffix("/SKILL.md")?;
    let (parent, name) = dir.rsplit_once('/')?;
    (parent.ends_with("skills") && !name.is_empty()).then(|| name.to_string())
}

/// Seconds since 1970 of a time as transcripts write it (`2026-11-17T10:00:00.123Z`).
pub fn epoch(time: &str) -> Option<u64> {
    let number = |range: std::ops::Range<usize>| time.get(range)?.parse::<u64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let year = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (year / 400, year % 400);
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    Some((days.checked_sub(719_468)?) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The words of a prompt with what changes from one task to the next left
/// out (code, addresses, paths, numbers, `#12`): none for a command, a
/// prompt too short or too long to be an instruction said again.
pub fn words(text: &str) -> Option<Vec<String>> {
    let text = text.trim();
    if text.starts_with('/') || text.starts_with('<') || text.chars().count() > MOST_CHARS {
        return None;
    }
    let words = plain_words(text);
    (words.len() >= FEWEST_WORDS).then_some(words)
}

/// The words of a text with code, addresses, paths and numbers left out.
fn plain_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    for (n, part) in text.split("```").enumerate() {
        if n % 2 == 1 {
            continue;
        }
        for (k, part) in part.split('`').enumerate() {
            if k % 2 == 1 {
                continue;
            }
            for token in part.split_whitespace() {
                if token.contains("://") || token.contains('/') || token.contains('\\') || token.starts_with('#') {
                    continue;
                }
                for word in token.split(|c: char| !c.is_alphanumeric()) {
                    if !word.is_empty() && !word.chars().all(|c| c.is_ascii_digit()) {
                        words.push(word.to_lowercase());
                    }
                }
            }
        }
    }
    words
}

/// A prompt's MinHash signature over its runs of three words: two
/// prompts agree at as many places as their runs are alike (Jaccard).
pub fn signature(text: &str) -> Option<Vec<u32>> {
    let runs = runs_of(&words(text)?);
    if runs.len() < 3 {
        return None;
    }
    Some((0..SIG as u64).map(|seed| runs.iter().map(|r| (mix(r ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)) >> 32) as u32).min().unwrap_or(u32::MAX)).collect())
}

/// Runs of three words, hashed, sorted, each once.
fn runs_of(words: &[String]) -> Vec<u64> {
    let mut runs: Vec<u64> = words.windows(3).map(|w| hash(w.join(" ").as_bytes())).collect();
    runs.sort_unstable();
    runs.dedup();
    runs
}

/// How much of `text` (a prompt) a longer text (the rules a project
/// keeps) says already, 0 to 1, by their runs of three words.
pub fn said_in(text: &str, rules: &[u64]) -> f32 {
    let Some(words) = words(text) else { return 0. };
    let runs = runs_of(&words);
    if runs.is_empty() {
        return 0.;
    }
    runs.iter().filter(|r| rules.binary_search(r).is_ok()).count() as f32 / runs.len() as f32
}

/// The runs of a text of any length (a CLAUDE.md), for [`said_in`].
pub fn rule_runs(text: &str) -> Vec<u64> {
    runs_of(&plain_words(text))
}

/// How alike two signatures say their prompts are, 0 to 1.
pub fn alike(a: &[u32], b: &[u32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.;
    }
    a.iter().zip(b).filter(|(x, y)| x == y).count() as f32 / a.len() as f32
}

/// SplitMix64's finalizer.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn mtime(meta: &std::fs::Metadata) -> u64 {
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

/// The hash of up to [`TAIL`] bytes before `offset`.
fn tail_hash(file: &mut std::fs::File, offset: u64) -> u64 {
    let from = offset.saturating_sub(TAIL);
    let mut bytes = vec![0; (offset - from) as usize];
    if file.seek(std::io::SeekFrom::Start(from)).is_err() || file.read_exact(&mut bytes).is_err() {
        return 0;
    }
    hash(&bytes)
}

/// Whole lines of `reader`, each to `line` with the bytes it took; a line
/// still being written is left for when it is whole.
fn whole_lines(reader: &mut impl std::io::BufRead, mut line: impl FnMut(&str, u64)) -> std::io::Result<()> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let read = reader.read_until(b'\n', &mut buf)?;
        if read == 0 || buf.last() != Some(&b'\n') {
            return Ok(());
        }
        line(String::from_utf8_lossy(&buf).trim_end(), read as u64);
    }
}

/// A transcript read on from where it stopped, or from its start when what
/// was read is not there any more as it was.
fn read_on(t: &Transcript, entry: &mut Entry) -> std::io::Result<()> {
    let mut file = std::fs::File::open(&t.path)?;
    let meta = file.metadata()?;
    let (len, modified) = (meta.len(), mtime(&meta));
    if entry.len == len && entry.mtime == modified && entry.kind == t.kind && entry.of == t.of {
        return Ok(());
    }
    if entry.kind != t.kind || entry.of != t.of || len < entry.offset || tail_hash(&mut file, entry.offset) != entry.tail {
        *entry = Entry { kind: t.kind, of: t.of, ..Entry::default() };
    }
    if entry.reading.cwd.is_empty() {
        if let Some(cwd) = &t.cwd {
            entry.reading.cwd = cwd.display().to_string();
        }
    }
    file.seek(std::io::SeekFrom::Start(entry.offset))?;
    let mut reader = std::io::BufReader::new(&mut file);
    let (reading, digest, offset) = (&mut entry.reading, &mut entry.digest, &mut entry.offset);
    whole_lines(&mut reader, |line, read| {
        *offset += read;
        read_line(t.kind, line, reading, &mut |e| digest.take(e));
    })?;
    drop(reader);
    entry.tail = tail_hash(&mut file, entry.offset);
    entry.len = len;
    entry.mtime = modified;
    Ok(())
}

/// The prompts of a transcript, whole, with when each was said, and the
/// folder it ran in: for what is kept of prompts elsewhere (the app's
/// store of what you repeat, its hashes only). Not for the UI thread.
pub fn prompts_of(t: &Transcript) -> (String, Vec<(String, u64)>) {
    let mut reading = Reading { cwd: t.cwd.as_ref().map(|c| c.display().to_string()).unwrap_or_default(), ..Reading::default() };
    let mut prompts = Vec::new();
    if let Ok(file) = std::fs::File::open(&t.path) {
        let mut reader = std::io::BufReader::new(file);
        let _ = whole_lines(&mut reader, |line, _| {
            read_line(t.kind, line, &mut reading, &mut |e| match e {
                Event::Prompt { text, at } => prompts.push((text, at)),
                Event::Restart => prompts.clear(),
                _ => {}
            })
        });
    }
    if let Some((_, text)) = reading.prompt.take() {
        prompts.push((text, 0));
    }
    (reading.cwd, prompts)
}

fn read_index(file: &Path) -> Index {
    std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(|i: &Index| i.version == VERSION).unwrap_or_default()
}

/// The index at `file`, brought up to date with `transcripts`, those gone
/// left out, kept under its bounds and written back. Not for the UI thread.
pub fn update(file: &Path, transcripts: &[Transcript]) -> Index {
    let mut index = read_index(file);
    index.version = VERSION;
    let wanted: BTreeSet<&PathBuf> = transcripts.iter().map(|t| &t.path).collect();
    index.files.retain(|path, _| wanted.contains(path));
    for t in transcripts {
        if !index.files.contains_key(&t.path) && index.dropped_to > 0 && std::fs::metadata(&t.path).map(|m| mtime(&m)).unwrap_or(0) <= index.dropped_to {
            continue;
        }
        let entry = index.files.entry(t.path.clone()).or_insert_with(|| Entry { kind: t.kind, of: t.of, ..Entry::default() });
        if read_on(t, entry).is_err() {
            index.files.remove(&t.path);
        }
    }
    let mut bytes = Vec::new();
    loop {
        if index.files.len() > MOST_FILES || bytes.len() > MOST_BYTES {
            // The oldest tenth goes, and it is measured again.
            let mut by_age: Vec<(u64, PathBuf)> = index.files.iter().map(|(p, e)| (e.mtime, p.clone())).collect();
            by_age.sort();
            let over = index.files.len().saturating_sub(MOST_FILES).max(index.files.len() / 10).max(1);
            for (age, path) in by_age.into_iter().take(over) {
                index.files.remove(&path);
                index.dropped_to = index.dropped_to.max(age);
            }
        }
        bytes = serde_json::to_vec(&index).unwrap_or_default();
        if (bytes.len() <= MOST_BYTES && index.files.len() <= MOST_FILES) || index.files.is_empty() {
            break;
        }
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = file.with_extension("tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, file);
    }
    index
}

#[cfg(test)]
pub(crate) mod tests;
