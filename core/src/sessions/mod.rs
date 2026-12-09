//! What agents' past sessions tell of a project: their transcripts read into
//! a digest each (commands run and how they went, results too large, the
//! same call again and again, files changed), kept in an index read on from
//! where it stopped as a transcript grows; and from all of them, findings
//! that each come with something to do. No text of a prompt is kept; an
//! error line or a command is kept short, what looks like a secret masked.
//! No gpui: the daemon could keep it too.

pub mod claude;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, Read as _, Seek as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Bumped when what is read changes: an index of before is read again.
const VERSION: u32 = 1;
/// A result this long is one an agent should not have asked for whole.
const BIG: usize = 50_000;
/// The same call this many times in a row: going round.
const ROUND: u32 = 3;
/// What of an error or a command is kept.
const KEPT: usize = 200;
/// The tail of what was read, hashed: unchanged, a grown file is read on.
const TAIL: u64 = 4096;

/// A tool call, as the digest counts it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Call {
    pub tool: String,
    /// A command's program and what it does (`cargo test`, `npm run build`).
    pub head: String,
    /// The command, short and masked.
    pub command: String,
    /// The file it reads, relative to the session's folder.
    pub target: String,
    /// The call with its input, hashed: the same again is the same print.
    pub print: u64,
}

impl Call {
    pub fn of(tool: &str, input: &serde_json::Value, cwd: &str) -> Self {
        let command = input["command"].as_str().unwrap_or_default();
        let target = input["file_path"].as_str().or_else(|| input["path"].as_str()).map(|p| relative(p, cwd)).unwrap_or_default();
        Call {
            tool: tool.to_string(),
            head: if command.is_empty() { String::new() } else { command_head(command) },
            command: crate::said::cap(&mask(command.lines().next().unwrap_or_default()), KEPT),
            target,
            print: hash(format!("{tool}\n{input}").as_bytes()),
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
}

/// A command run, over a session.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Cmd {
    pub runs: u32,
    pub fails: u32,
    /// Its error lines, short and masked, with how often.
    pub errors: BTreeMap<String, u32>,
    /// A run that failed, and the next of it that did not.
    pub failed: String,
    pub fixed: String,
    last_failed: bool,
}

/// What a session holds for the findings.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Digest {
    /// By the command's head.
    pub commands: BTreeMap<String, Cmd>,
    /// Results of [`BIG`] characters or more: by the call, the longest.
    pub big: BTreeMap<String, usize>,
    /// Calls made [`ROUND`] times in a row.
    pub loops: BTreeSet<String>,
    /// Files changed, relative to the session's folder, with how often.
    pub edits: BTreeMap<String, u32>,
}

impl Digest {
    /// A call's result.
    pub fn heard(&mut self, call: &Call, failed: bool, output: &str) {
        if !call.head.is_empty() {
            let cmd = self.commands.entry(call.head.clone()).or_default();
            cmd.runs += 1;
            if failed {
                cmd.fails += 1;
                if let Some(line) = error_line(output) {
                    if cmd.errors.len() < 8 || cmd.errors.contains_key(&line) {
                        *cmd.errors.entry(line).or_default() += 1;
                    }
                }
                if cmd.failed.is_empty() {
                    cmd.failed = call.command.clone();
                }
                cmd.last_failed = true;
            } else {
                if cmd.last_failed && cmd.fixed.is_empty() && call.command != cmd.failed {
                    cmd.fixed = call.command.clone();
                }
                cmd.last_failed = false;
            }
        }
        let long = output.chars().count();
        if long >= BIG && !(call.head.is_empty() && call.target.is_empty()) {
            let at = self.big.entry(call.label()).or_default();
            *at = (*at).max(long);
        }
    }
}

/// Where reading a transcript stands: its folder, calls whose results have
/// not come yet, the last call and how often it came in a row.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Reading {
    pub cwd: String,
    pub open: BTreeMap<String, Call>,
    last: u64,
    times: u32,
}

impl Reading {
    pub fn repeat(&mut self, call: &Call, digest: &mut Digest) {
        if call.print == self.last {
            self.times += 1;
            if self.times == ROUND {
                digest.loops.insert(call.label());
            }
        } else {
            self.last = call.print;
            self.times = 1;
        }
        // A call whose result never came (an agent stopped): not kept for ever.
        if self.open.len() > 64 {
            let first = self.open.keys().next().cloned();
            if let Some(first) = first {
                self.open.remove(&first);
            }
        }
    }
}

/// A transcript as last read.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Entry {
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
            if env || matches!(*w, "sudo" | "time" | "nice" | "env" | "command" | "exec") {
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
fn error_line(output: &str) -> Option<String> {
    let lines = || output.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines().find(|l| {
        let lower = l.to_lowercase();
        (lower.contains("error") || lower.contains("failed") || lower.contains("not found")) && !lower.starts_with("exit code")
    });
    let line = line.or_else(|| lines().find(|l| !l.to_lowercase().starts_with("exit code")))?;
    Some(crate::said::cap(&mask(line), KEPT))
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

/// A transcript read on from where it stopped, or from its start when what
/// was read is not there any more as it was.
fn read_on(path: &Path, entry: &mut Entry, read_line: fn(&str, &mut Reading, &mut Digest)) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    let (len, modified) = (meta.len(), mtime(&meta));
    if entry.len == len && entry.mtime == modified {
        return Ok(());
    }
    if len < entry.offset || tail_hash(&mut file, entry.offset) != entry.tail {
        *entry = Entry::default();
    }
    file.seek(std::io::SeekFrom::Start(entry.offset))?;
    let mut reader = std::io::BufReader::new(&mut file);
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        // A line still being written is read when it is whole.
        if read == 0 || !line.ends_with('\n') {
            break;
        }
        entry.offset += read as u64;
        read_line(line.trim_end(), &mut entry.reading, &mut entry.digest);
    }
    drop(reader);
    entry.tail = tail_hash(&mut file, entry.offset);
    entry.len = len;
    entry.mtime = modified;
    Ok(())
}

/// The index at `file`, brought up to date with `transcripts` (Claude
/// Code's), those gone left out, and written back. Not for the UI thread.
pub fn update(file: &Path, transcripts: &[PathBuf]) -> Index {
    let mut index: Index = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(|i: &Index| i.version == VERSION).unwrap_or_default();
    index.version = VERSION;
    index.files.retain(|path, _| transcripts.contains(path));
    for path in transcripts {
        let entry = index.files.entry(path.clone()).or_default();
        if read_on(path, entry, claude::line).is_err() {
            index.files.remove(path);
        }
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(bytes) = serde_json::to_vec(&index) {
        let tmp = file.with_extension("tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, file);
        }
    }
    index
}

/// Something agents' sessions show, with what to do about it: a task.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// What it is kept hidden by.
    pub key: String,
    pub title: String,
    /// Its evidence: numbers, an example.
    pub lines: Vec<String>,
    /// A task to do about it.
    pub task: String,
    pub prompt: String,
    /// How much it weighs, for the order.
    pub weight: u32,
}

/// What all the sessions show together, the weightiest first; `hidden` by
/// their keys left out.
pub fn findings(index: &Index, hidden: &BTreeSet<String>) -> Vec<Finding> {
    let mut out = Vec::new();
    let digests: Vec<&Digest> = index.files.values().map(|e| &e.digest).collect();
    // A command that fails again and again, in more than one session.
    let mut commands: BTreeMap<&str, (Cmd, u32)> = BTreeMap::new();
    for d in &digests {
        for (head, cmd) in &d.commands {
            let (all, sessions) = commands.entry(head).or_default();
            all.runs += cmd.runs;
            all.fails += cmd.fails;
            for (line, n) in &cmd.errors {
                *all.errors.entry(line.clone()).or_default() += n;
            }
            if all.failed.is_empty() || (all.fixed.is_empty() && !cmd.fixed.is_empty()) {
                all.failed = cmd.failed.clone();
                all.fixed = cmd.fixed.clone();
            }
            if cmd.fails > 0 {
                *sessions += 1;
            }
        }
    }
    for (head, (cmd, sessions)) in commands {
        if cmd.fails < 3 || sessions < 2 || cmd.fails * 100 < cmd.runs * 8 {
            continue;
        }
        let error = cmd.errors.iter().max_by_key(|(_, n)| **n).map(|(line, _)| line.clone());
        let mut lines = vec![format!("Failed {} of {} runs, in {sessions} sessions.", cmd.fails, cmd.runs)];
        lines.extend(error.iter().map(|e| format!("Most often: {e}")));
        if !cmd.failed.is_empty() {
            lines.push(format!("A run that failed: {}", cmd.failed));
        }
        if !cmd.fixed.is_empty() {
            lines.push(format!("The next that worked: {}", cmd.fixed));
        }
        let mut prompt = format!("In agents' sessions of this project, `{head}` fails often: {} of {} runs, in {sessions} sessions.", cmd.fails, cmd.runs);
        if let Some(e) = &error {
            prompt.push_str(&format!(" The error seen most: {e}"));
        }
        if !cmd.failed.is_empty() && !cmd.fixed.is_empty() {
            prompt.push_str(&format!("\nA run that failed: `{}`; the next that worked: `{}`.", cmd.failed, cmd.fixed));
        }
        prompt.push_str("\nFind out why. Fix what makes it fail if it is the project's fault; else write in CLAUDE.md (AGENTS.md for other agents) how to run it here, so agents get it right the first time.");
        out.push(Finding { key: format!("cmd:{head}"), title: format!("`{head}` fails for agents"), lines, task: format!("Agents' {head} fails"), prompt, weight: cmd.fails * sessions });
    }
    // A result too large, asked for in more than one session.
    let mut big: BTreeMap<&str, (usize, u32)> = BTreeMap::new();
    for d in &digests {
        for (label, long) in &d.big {
            let (most, sessions) = big.entry(label).or_default();
            *most = (*most).max(*long);
            *sessions += 1;
        }
    }
    for (label, (most, sessions)) in big {
        if sessions < 2 {
            continue;
        }
        let k = most / 1000;
        let lines = vec![format!("Up to {k}k characters, in {sessions} sessions: each time a large part of the agent's context.")];
        let prompt = format!(
            "Agents of this project get `{label}` whole, up to {k}k characters, in {sessions} sessions: it fills their context. \
             Write in CLAUDE.md (AGENTS.md for other agents) how to get what they need of it instead (a part, a search, a quieter form), \
             or make it smaller if that is the better fix."
        );
        out.push(Finding { key: format!("big:{label}"), title: format!("{label} comes back whole"), lines, task: "Agents read too much at once".into(), prompt, weight: sessions * 2 });
    }
    // A file changed in many sessions: worth describing for the next agent.
    let mut files: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    for d in &digests {
        for (path, n) in &d.edits {
            let (edits, sessions) = files.entry(path).or_default();
            *edits += n;
            *sessions += 1;
        }
    }
    for (path, (edits, sessions)) in files {
        if sessions < 3 || edits < 5 || path.starts_with('/') || path.starts_with(".ideae") {
            continue;
        }
        let lines = vec![format!("Changed {edits} times in {sessions} sessions.")];
        let prompt = format!(
            "Agents change `{path}` in many tasks of this project ({edits} changes in {sessions} sessions). Read it and describe it in CLAUDE.md \
             (AGENTS.md for other agents), briefly: what it is for, its rules and conventions, what to watch when changing it, so the next agent does not work it out again."
        );
        out.push(Finding { key: format!("hot:{path}"), title: format!("{path} is changed in many tasks"), lines, task: format!("Describe {path} for agents"), prompt, weight: sessions });
    }
    // The same call again and again, in more than one session.
    let mut loops: BTreeMap<&str, u32> = BTreeMap::new();
    for d in &digests {
        for label in &d.loops {
            *loops.entry(label).or_default() += 1;
        }
    }
    for (label, sessions) in loops {
        if sessions < 2 {
            continue;
        }
        let lines = vec![format!("{ROUND} times or more in a row, in {sessions} sessions.")];
        let prompt = format!(
            "Agents of this project make the same call over and over, {ROUND} times or more in a row, in {sessions} sessions: `{label}`. \
             Find out what they wait for or fail to get from it, and fix that, or write in CLAUDE.md (AGENTS.md for other agents) what to do instead."
        );
        out.push(Finding { key: format!("loop:{label}"), title: format!("Agents go round on {label}"), lines, task: "Agents repeat a call".into(), prompt, weight: sessions });
    }
    out.retain(|f| !hidden.contains(&f.key));
    out.sort_by(|a, b| b.weight.cmp(&a.weight).then(a.key.cmp(&b.key)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_use(id: &str, name: &str, input: serde_json::Value) -> String {
        serde_json::json!({ "type": "assistant", "cwd": "/w/t", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } }).to_string()
    }

    fn result(id: &str, error: bool, text: &str) -> String {
        serde_json::json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": error, "content": text }] } }).to_string()
    }

    #[test]
    fn a_command_is_known_by_what_it_does() {
        assert_eq!(command_head("cd /w && RUST_LOG=1 cargo test -p core --lib"), "cargo test");
        assert_eq!(command_head("npm run build -- --prod | tail"), "npm run build");
        assert_eq!(command_head("timeout 60 ./scripts/check.sh"), "check.sh");
        assert_eq!(command_head("git -C x status"), "git");
        assert_eq!(command_head("echo hi; pytest tests/"), "pytest");
    }

    #[test]
    fn what_looks_like_a_secret_is_masked() {
        assert_eq!(mask("curl -H token=abc https://x"), "curl -H token=••• https://x");
        assert_eq!(mask("use Zq8a71bQwXk93LmP02rTvY5sNe4 now"), "use ••• now");
        assert_eq!(mask("--password hunter2 -u me"), "--password ••• -u me");
        assert_eq!(mask("cargo test --release"), "cargo test --release");
    }

    /// A transcript read as it grows: what was read is not read again, a
    /// file rewritten is read from its start; findings over the sessions.
    #[test]
    fn sessions_are_read_on_and_tell_what_agents_trip_on() {
        let dir = std::env::temp_dir().join(format!("ideae-sessions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let index = dir.join("index.json");
        let mut files = Vec::new();
        for s in 0..3 {
            let file = dir.join(format!("s{s}.jsonl"));
            let mut lines = vec![
                tool_use("a", "Bash", serde_json::json!({ "command": "cargo test --lib" })),
                result("a", true, "Exit code 101\nerror[E0425]: cannot find value `x`"),
                tool_use("b", "Bash", serde_json::json!({ "command": "cargo test --lib -p core" })),
                result("b", false, "ok"),
                tool_use("c", "Edit", serde_json::json!({ "file_path": "/w/t/src/store.rs" })),
                result("c", false, "done"),
                tool_use("d", "Edit", serde_json::json!({ "file_path": "/w/t/src/store.rs" })),
                result("d", false, "done"),
            ];
            if s < 2 {
                lines.push(tool_use("e", "Read", serde_json::json!({ "file_path": "/w/t/data.json" })));
                lines.push(result("e", false, &"x".repeat(60_000)));
            }
            std::fs::write(&file, lines.join("\n") + "\n").unwrap();
            files.push(file);
        }
        let first = update(&index, &files);
        let read = first.files[&files[0]].offset;
        assert!(read > 0 && first.files[&files[0]].digest.commands["cargo test"].fails == 1);
        // Grown, and a line half written: read on, the half left for later.
        use std::io::Write as _;
        let mut grow = std::fs::OpenOptions::new().append(true).open(&files[0]).unwrap();
        writeln!(grow, "{}", tool_use("f", "Bash", serde_json::json!({ "command": "cargo test" }))).unwrap();
        writeln!(grow, "{}", result("f", true, "error: linker failed")).unwrap();
        write!(grow, "{{\"type\":\"assi").unwrap();
        let again = update(&index, &files);
        let entry = &again.files[&files[0]];
        assert_eq!(entry.digest.commands["cargo test"].runs, 3, "read on, not again");
        assert!(entry.offset > read && entry.offset < std::fs::metadata(&files[0]).unwrap().len());
        let found = findings(&again, &BTreeSet::new());
        let keys: Vec<&str> = found.iter().map(|f| f.key.as_str()).collect();
        assert!(keys.contains(&"cmd:cargo test"), "{keys:?}");
        assert!(keys.contains(&"big:Read data.json"), "{keys:?}");
        assert!(keys.contains(&"hot:src/store.rs"), "{keys:?}");
        let cmd = found.iter().find(|f| f.key == "cmd:cargo test").unwrap();
        assert!(cmd.lines.iter().any(|l| l.contains("error[E0425]")) && cmd.prompt.contains("cargo test --lib -p core"), "{cmd:?}");
        let hidden: BTreeSet<String> = ["cmd:cargo test".to_string()].into();
        assert!(!findings(&again, &hidden).iter().any(|f| f.key == "cmd:cargo test"));
        // Rewritten from the start: read again from there.
        std::fs::write(&files[1], tool_use("z", "Bash", serde_json::json!({ "command": "ls" })) + "\n").unwrap();
        let rewritten = update(&index, &files);
        assert!(!rewritten.files[&files[1]].digest.commands.contains_key("cargo test"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
