//! Findings over all of a project's sessions: each names a problem that
//! cost something, with the cost measured; the likely cause, from the
//! evidence; and a remedy ready to apply (a line for CLAUDE.md, a line
//! allowing a tool, a task that says what to change). What every session
//! of a large project does is not a problem by itself: thresholds are
//! relative to the project's own sessions where they can be, with
//! absolute minimums only against noise. Pure and quick: what is on disk
//! (skills, the project's rules) is read before, by the caller.
//!
//! A finding's shape, as the Insights tab reads it: `title` the problem
//! with its cost; `lines[0]` the likely cause, `lines[1..]` the evidence;
//! `actions[0]` the fix; `weight` the tokens it cost, as input tokens
//! would (output ×5, a cache write ×1.25, a cache read ×0.1, text at four
//! characters a token).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::{ArgFix, Entry, Index, Kind, Of, ROUND, Said, Tokens};

/// What can be done about a finding, each a button of its card.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// A new task with this prompt, in the new-task dialog to change first.
    Task { title: String, prompt: String },
    /// A rule to keep (task/repeats.rs's dialog: the project's CLAUDE.md or
    /// AGENTS.md, or your own file), the text worded there first.
    Rule { text: String },
    /// A question beside the project's main thread about a session: why
    /// it went as it did. `transcript` is the session's file.
    AskWhy { transcript: PathBuf, prompt: String },
    /// A line allowing a tool in the project's `.claude/settings.json`,
    /// shown as a diff before it is written.
    Allow { rule: String },
}

/// Something agents' sessions show, with what to do about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// What it is kept hidden by.
    pub key: String,
    /// The problem, with what it cost.
    pub title: String,
    /// The likely cause first, then the evidence: numbers, an example.
    pub lines: Vec<String>,
    /// What to do about it, the fix first; a finding with none is not shown.
    pub actions: Vec<Action>,
    /// What it cost, in tokens as input would: the order of the findings.
    pub weight: u64,
    /// Guessed rather than seen (a skill listed but never loaded).
    pub heuristic: bool,
}

/// A skill an agent is offered: in the project's `.claude/skills/` or yours.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skill {
    pub name: String,
    /// Its SKILL.md.
    pub path: PathBuf,
    pub description: String,
    /// When it was written, in seconds since 1970: sessions before could not load it.
    pub since: u64,
    /// The project's own, not yours.
    pub own: bool,
}

/// What the findings need besides the index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    pub skills: Vec<Skill>,
    /// The project's rules for agents (its CLAUDE.md and AGENTS.md): what
    /// they say already is not offered again.
    pub rules: String,
    /// Seconds since 1970: a session written to lately may not be over.
    pub now: u64,
}

/// Findings shown at most: the costliest.
const SHOWN: usize = 10;
/// A session not over unless quiet this long.
const QUIET: u64 = 30 * 60;
/// Characters a token.
const CHARS: u64 = 4;
/// Noise floors: below these nothing is told.
const FEWEST_FAILS: u32 = 5;
const FEWEST_SESSIONS: u32 = 2;
const RECUR_SESSIONS: usize = 3;
const FEWEST_CALLS: u32 = 40;
/// A tool failing this share of its calls, and this many times the
/// project's other tools.
const FAIL_SHARE: f64 = 0.15;
const OVER_BASELINE: f64 = 2.;
/// A session's calls of a tool, as many times its median.
const OUTLIER: u32 = 5;
/// A session cost this many medians, of five sessions or more.
const MEDIANS: u64 = 3;
const COST_SESSIONS: usize = 5;
/// Changes of one file in one session.
const CHURN: u32 = 5;
/// Done without the tests: in this share of the sessions that changed files.
const UNTESTED_SHARE: usize = 25;
const UNTESTED_SESSIONS: usize = 5;
/// A skill offered in this many sessions, none loading it.
const SKILL_SESSIONS: usize = 5;
/// How alike prompts are to be one said again, and how much of one the
/// rules may say before it is not offered.
const ALIKE: f32 = 0.6;
const IN_RULES: f32 = 0.8;
/// Prompts compared with each, and kept in a bucket of a band.
const BAND_TRIES: usize = 64;
const BUCKET: usize = 32;

/// One session, its subagents' work counted with it.
struct Session<'a> {
    path: &'a Path,
    entry: &'a Entry,
    edits: BTreeMap<&'a str, u32>,
    tokens: Tokens,
}

/// What all the sessions show together, the costliest first; `hidden` by
/// their keys left out.
pub fn findings(index: &Index, hidden: &BTreeSet<String>, ctx: &Context) -> Vec<Finding> {
    let entries = unique(index);
    let sessions = sessions(&entries);
    let mut out = Vec::new();
    let fixed_heads = commands(&entries, &mut out);
    tools(&entries, &mut out);
    environment(&entries, &fixed_heads, &mut out);
    rereads(&entries, &mut out);
    dumps(&entries, &mut out);
    outliers(&entries, &mut out);
    loops(&entries, &mut out);
    breaking(&entries, &sessions, &mut out);
    costly(&sessions, &mut out);
    skills(&entries, &sessions, ctx, &mut out);
    untested(&entries, &sessions, ctx, &mut out);
    repeated(&sessions, ctx, &mut out);
    asked(&entries, &mut out);
    out.retain(|f| !f.actions.is_empty() && !hidden.contains(&f.key));
    out.sort_by(|a, b| b.weight.cmp(&a.weight).then(a.key.cmp(&b.key)));
    out.truncate(SHOWN);
    out
}

/// The transcripts, a chat's journal left out when its session is read
/// from the agent's own transcript too (Claude Code as a chat keeps both).
fn unique(index: &Index) -> Vec<(&Path, &Entry)> {
    let others: BTreeSet<&str> = index.files.values().filter(|e| e.kind != Kind::Acp && !e.reading.session.is_empty()).map(|e| e.reading.session.as_str()).collect();
    index.files.iter().filter(|(_, e)| !(e.kind == Kind::Acp && others.contains(e.reading.session.as_str()))).map(|(p, e)| (p.as_path(), e)).collect()
}

/// The transcript of the session a subagent's belongs to:
/// `<folder>/<id>/subagents/agent-….jsonl` is `<folder>/<id>.jsonl`'s.
fn parent_of(path: &Path) -> Option<PathBuf> {
    let session = path.parent()?.parent()?;
    let id = session.file_name()?.to_string_lossy();
    Some(session.parent()?.join(format!("{id}.jsonl")))
}

fn sessions<'a>(entries: &[(&'a Path, &'a Entry)]) -> Vec<Session<'a>> {
    let mut found: Vec<Session> = entries
        .iter()
        .filter(|(_, e)| e.of != Of::Subagent)
        .map(|(p, e)| Session { path: p, entry: e, edits: e.digest.edits.iter().map(|(f, n)| (f.as_str(), *n)).collect(), tokens: e.digest.tokens })
        .collect();
    let at: HashMap<&Path, usize> = found.iter().enumerate().map(|(n, s)| (s.path, n)).collect();
    for (path, entry) in entries.iter().filter(|(_, e)| e.of == Of::Subagent) {
        let Some(n) = parent_of(path).and_then(|p| at.get(p.as_path()).copied()) else { continue };
        for (file, count) in &entry.digest.edits {
            *found[n].edits.entry(file.as_str()).or_default() += count;
        }
        found[n].tokens.add(&entry.digest.tokens);
    }
    found
}

/// Tokens as a card says them: `≈180k tokens`.
fn tokens(n: u64) -> String {
    let n = match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{}k", n / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    };
    format!("≈{n} tokens")
}

fn kchars(n: u64) -> String {
    if n < 1000 { format!("{n} characters") } else { format!("{}k characters", n / 1000) }
}

fn name_of(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn pct(part: u64, all: u64) -> u64 {
    if all == 0 { 0 } else { part * 100 / all }
}

/// The words one command has and the other not: `+-p +core −--release`.
fn arguments_diff(failed: &str, fixed: &str) -> Option<String> {
    let a: Vec<&str> = failed.split_whitespace().collect();
    let b: Vec<&str> = fixed.split_whitespace().collect();
    let gone = a.iter().filter(|w| !b.contains(w)).map(|w| format!("−{w}"));
    let added = b.iter().filter(|w| !a.contains(w)).map(|w| format!("+{w}"));
    let all: Vec<String> = added.chain(gone).collect();
    (!all.is_empty() && all.len() <= 12).then(|| all.join(" "))
}

/// A build, test or run command that fails written one way and works
/// written another, in more than one session: the way that works, as a
/// rule. Returns the heads told of.
fn commands(entries: &[(&Path, &Entry)], out: &mut Vec<Finding>) -> BTreeSet<String> {
    #[derive(Default)]
    struct All {
        runs: u32,
        fails: u32,
        sessions: u32,
        fixes: u32,
        cost: u64,
        errors: BTreeMap<String, u32>,
        failed: String,
        fixed: String,
    }
    let mut all: BTreeMap<&str, All> = BTreeMap::new();
    for (_, e) in entries {
        for (head, cmd) in e.digest.commands.iter().filter(|(h, _)| !super::exploratory(h)) {
            let a = all.entry(head).or_default();
            a.runs += cmd.runs;
            a.fails += cmd.fails;
            a.fixes += cmd.fixed_by_args;
            a.cost += u64::from(cmd.fails) * e.digest.per_call() + cmd.fail_chars / CHARS;
            for (line, n) in &cmd.errors {
                *a.errors.entry(line.clone()).or_default() += n;
            }
            if a.fixed.is_empty() && !cmd.fixed.is_empty() {
                a.failed = cmd.failed.clone();
                a.fixed = cmd.fixed.clone();
            }
            a.sessions += u32::from(cmd.fixed_by_args > 0);
        }
    }
    let mut told = BTreeSet::new();
    // One command alone: in a chain the program that failed is not known.
    let single = |c: &str| !["&&", "||", ";", "|", "$(", "`"].iter().any(|s| c.contains(s));
    for (head, a) in all {
        if a.fixes < 2 || a.sessions < FEWEST_SESSIONS || a.fixed.is_empty() || a.fails < 3 || !single(&a.failed) || !single(&a.fixed) {
            continue;
        }
        let error = a.errors.iter().max_by_key(|(_, n)| **n).map(|(l, _)| l.clone()).unwrap_or_default();
        let diff = arguments_diff(&a.failed, &a.fixed);
        let mut lines = vec![format!(
            "Written as `{}` it fails; as `{}` it works{}. Agents found that out {} times, in {} sessions.",
            a.failed,
            a.fixed,
            diff.as_deref().map(|d| format!(" (what differs: {d})")).unwrap_or_default(),
            a.fixes,
            a.sessions
        )];
        lines.push(format!("Failed {} of {} runs.", a.fails, a.runs));
        if !error.is_empty() {
            lines.push(format!("Most often: {error}"));
        }
        let because = if error.is_empty() { String::new() } else { format!(": it fails with \"{error}\"") };
        let text = format!("Run `{head}` here as `{}`, not as `{}`{because}.", a.fixed, a.failed);
        let prompt = format!(
            "Agents of this project run `{head}` as `{}` and it fails ({} failed runs, {} lost){because}; written as `{}` it works. \
             Make the way that fails work too if it should (a script, a default, the setup), or else write in CLAUDE.md (AGENTS.md for other agents) how to run it.",
            a.failed,
            a.fails,
            tokens(a.cost),
            a.fixed
        );
        out.push(Finding {
            key: format!("cmd:{head}"),
            title: format!("`{head}` fails for agents as they first write it: {} failed runs, {}", a.fails, tokens(a.cost)),
            lines,
            actions: vec![Action::Rule { text }, Action::Task { title: format!("Make `{head}` work as agents run it"), prompt }],
            weight: a.cost,
            heuristic: false,
        });
        told.insert(head.to_string());
    }
    told
}

/// A tool (an MCP server's, any but a command) failing a large share of
/// its calls, far more than the project's other tools; when the call that
/// worked next had an argument otherwise, how.
fn tools(entries: &[(&Path, &Entry)], out: &mut Vec<Finding>) {
    #[derive(Default)]
    struct All {
        calls: u32,
        errors: u32,
        sessions: u32,
        cost: u64,
        lines: BTreeMap<String, u32>,
        fixes: BTreeMap<String, ArgFix>,
    }
    let mut all: BTreeMap<&str, All> = BTreeMap::new();
    for (_, e) in entries {
        for (tool, stat) in &e.digest.tools {
            let a = all.entry(tool).or_default();
            a.calls += stat.calls;
            a.errors += stat.errors;
            a.sessions += u32::from(stat.errors > 0);
            a.cost += u64::from(stat.errors) * e.digest.per_call();
            for (line, n) in &stat.lines {
                *a.lines.entry(line.clone()).or_default() += n;
            }
            for (key, fix) in &stat.fixes {
                let f = a.fixes.entry(key.clone()).or_default();
                f.times += fix.times;
                f.failed = fix.failed.clone();
                f.worked = fix.worked.clone();
            }
        }
    }
    let (calls, errors) = all.values().fold((0u64, 0u64), |(c, e), a| (c + u64::from(a.calls), e + u64::from(a.errors)));
    for (tool, a) in &all {
        let share = f64::from(a.errors) / f64::from(a.calls.max(1));
        // The other tools' share: one failing tool does not raise its own bar.
        let others = (errors - u64::from(a.errors)) as f64 / ((calls - u64::from(a.calls)).max(1)) as f64;
        if a.errors < FEWEST_FAILS || a.sessions < FEWEST_SESSIONS || share < FAIL_SHARE || share < others * OVER_BASELINE {
            continue;
        }
        let error = a.lines.iter().max_by_key(|(_, n)| **n).map(|(l, _)| l.clone()).unwrap_or_default();
        // An argument that changed now and then besides the cause is no fix: one that did in a good share of the failures is.
        let fix = a.fixes.iter().filter(|(_, f)| f.times >= 2 && f.times * 4 >= a.errors && f.failed != f.worked).max_by_key(|(_, f)| f.times);
        // The tool's own words of what it takes ("exceeds the maximum of 7 days", "must be"): the rule is them.
        let mut limits: BTreeMap<String, u32> = BTreeMap::new();
        for (l, n) in a.lines.iter().filter(|(l, _)| says_a_limit(l)) {
            *limits.entry(elide_values(l)).or_default() += n;
        }
        let limit = limits.into_iter().max_by_key(|(_, n)| *n);
        let mut lines = Vec::new();
        let mut actions = Vec::new();
        let task = |what: &str| Action::Task {
            title: format!("Make `{tool}` say how to call it"),
            prompt: format!(
                "Agents' calls of the tool `{tool}` fail often: {} of {} calls in {} sessions ({} lost). The error seen most: {error}\n{what}\n\
                 If the tool is this project's, make its description say what it takes, or make it accept what agents pass; if it is not, \
                 add one line to CLAUDE.md (AGENTS.md for other agents) that says how to call it.",
                a.errors,
                a.calls,
                a.sessions,
                tokens(a.cost)
            ),
        };
        // An argument changed before half the failures came right is the cause; else what the tool says it takes.
        let fix = fix.filter(|(_, f)| limit.is_none() || f.times * 2 >= a.errors);
        match (fix, &limit) {
            (None, Some((said, n))) => {
                let what = format!("The tool says what it takes, {n} times: {said}");
                lines.push(what.clone());
                actions.push(Action::Rule { text: format!("When calling `{tool}`, keep to what it takes; it refuses calls so: \"{said}\"") });
                actions.push(task(&what));
            }
            (Some((key, f)), _) => {
                let what = format!("Calls that failed had `{key}` as {}; the next call that worked had it as {} ({} times).", f.failed, f.worked, f.times);
                lines.push(what.clone());
                actions.push(Action::Rule { text: format!("When calling `{tool}`, pass `{key}` as {}, not as {}: such calls fail.", f.worked, f.failed) });
                actions.push(task(&what));
            }
            (None, None) => {
                lines.push(format!("The error seen most: {error}"));
                actions.push(task(""));
            }
        }
        lines.push(format!("{} of {} calls failed ({}%), in {} sessions; the project's other tools fail {}% of theirs.", a.errors, a.calls, (share * 100.).round(), a.sessions, (others * 100.).round()));
        if fix.is_some() && !error.is_empty() {
            lines.push(format!("Most often: {error}"));
        }
        out.push(Finding {
            key: format!("tool:{tool}"),
            title: format!("`{tool}` fails for agents: {} of {} calls, {}", a.errors, a.calls, tokens(a.cost)),
            lines,
            actions,
            weight: a.cost,
            heuristic: false,
        });
    }
}

/// A line that says something went wrong, not a path or a value of the output.
fn says_an_error(line: &str) -> bool {
    let l = line.to_lowercase();
    ["error", "fail", "denied", "not found", "unknown", "refused", "cannot", "can't", "unable", "no such", "invalid", "fatal", "missing", "timed out", "unreachable"].iter().any(|w| l.contains(w))
}

/// A line with the values of one call (dates, times, ids) left out and its
/// limits (`7 days`) kept: the same refusal of many calls is one line.
fn elide_values(line: &str) -> String {
    let words: Vec<String> = line
        .split_whitespace()
        .map(|w| {
            let digits = w.chars().any(|c| c.is_ascii_digit());
            let plain = w.trim_matches(|c: char| !c.is_alphanumeric()).chars().all(|c| c.is_ascii_digit());
            if digits && !plain { "…".to_string() } else { w.to_string() }
        })
        .collect();
    words.join(" ")
}

/// An error that says what the call may take: a limit, a form, a value.
fn says_a_limit(line: &str) -> bool {
    let l = line.to_lowercase();
    ["exceed", "maximum", "minimum", "at most", "at least", "must be", "must not", "expected", "required", "not allowed", "too long", "too large", "too many", "narrow", "out of range"]
        .iter()
        .any(|w| l.contains(w))
}

/// What would fix an error of the environment that is known well.
fn known_fix(error: &str) -> Option<&'static str> {
    let e = error.to_lowercase();
    if e.contains("author identity unknown") || e.contains("please tell me who you are") {
        Some("Give git an identity where agents commit: `git config user.name` and `user.email` in the repository (worktrees share its config), or in the project's setup.")
    } else if e.contains("command not found") || e.contains("not recognized as") {
        Some("Install the program where agents run, or put it on their PATH in the project's setup; if it is not needed, say in CLAUDE.md what to run instead.")
    } else if e.contains("permission denied") {
        Some("Give the files or folders the permissions agents need, in the project's setup.")
    } else if e.contains("address already in use") {
        Some("Let each task's services take their own ports (`.ideae.toml` services, IDEAE_PORT_<NAME>) instead of a fixed one.")
    } else if e.contains("could not resolve host") || e.contains("network is unreachable") || e.contains("connection refused") {
        Some("Make what the command needs reachable from agents' tasks (a service started in setup, a proxy), or say in CLAUDE.md how to do without it.")
    } else {
        None
    }
}

/// One error, whichever command or tool gives it, again and again across
/// sessions and not fixed by a change of the code (a build failing on what
/// the agent writes is its work): the environment's, not a command written
/// wrong. Its share of those commands' failures shows it is one cause, not
/// one of many (compile errors, failing tests). Tests' own failures are
/// left out.
fn environment(entries: &[(&Path, &Entry)], told: &BTreeSet<String>, out: &mut Vec<Finding>) {
    #[derive(Default)]
    struct All {
        times: u32,
        sessions: BTreeSet<usize>,
        heads: BTreeSet<String>,
        example: String,
        cost: u64,
    }
    let mut all: BTreeMap<String, All> = BTreeMap::new();
    let mut fails_of: BTreeMap<&str, u32> = BTreeMap::new();
    for (n, (_, e)) in entries.iter().enumerate() {
        let per_call = e.digest.per_call();
        let commands = e.digest.commands.iter().filter(|(h, c)| c.fixed_by_edit == 0 && !super::exploratory(h) && !super::Call { head: h.to_string(), ..super::Call::default() }.is_test()).map(|(h, c)| (h.as_str(), c.fails, &c.errors));
        // A tool's own refusals are its calls' (tools()), not the environment's.
        for (head, fails, errors) in commands {
            *fails_of.entry(head).or_default() += fails;
            for (line, times) in errors.iter().filter(|(l, _)| says_an_error(l)) {
                let a = all.entry(super::normal_error(line)).or_default();
                a.times += times;
                a.sessions.insert(n);
                a.heads.insert(head.to_string());
                a.example = line.clone();
                a.cost += u64::from(*times) * per_call;
            }
        }
    }
    for (_, a) in all {
        let fails: u32 = a.heads.iter().map(|h| fails_of.get(h.as_str()).copied().unwrap_or(0)).sum();
        if a.sessions.len() < RECUR_SESSIONS || a.times < 3 || a.times * 10 < fails * 3 || a.heads.iter().all(|h| told.contains(h)) {
            continue;
        }
        let heads: Vec<String> = a.heads.iter().take(4).map(|h| format!("`{h}`")).collect();
        let fix = known_fix(&a.example);
        let prompt = format!(
            "In {} agents' sessions of this project, {} failed with the same error, {} times ({} lost): {}\n\
             This is the environment agents work in, not their commands. {}Make it not happen in a new task (the project's setup in `.ideae.toml`, the repository's config, a script); \
             if it cannot be fixed, add one line to CLAUDE.md (AGENTS.md for other agents) that tells agents what to do about it.",
            a.sessions.len(),
            heads.join(", "),
            a.times,
            tokens(a.cost),
            a.example,
            fix.map(|f| format!("Likely fix: {f} ")).unwrap_or_default()
        );
        let mut lines = vec![format!("The same error in commands that begin with {}, in {} sessions: the environment's, not a command written wrong.", heads.join(", "), a.sessions.len())];
        if let Some(f) = fix {
            lines.push(format!("Likely fix: {f}"));
        }
        lines.push(format!("The error: {}", a.example));
        out.push(Finding {
            key: format!("env:{:016x}", super::hash(super::normal_error(&a.example).as_bytes())),
            title: format!("The same error stops agents in {} sessions: {} times, {}", a.sessions.len(), a.times, tokens(a.cost)),
            lines,
            actions: vec![Action::Task { title: "Fix what agents' tasks keep failing on".into(), prompt }],
            weight: a.cost,
            heuristic: false,
        });
    }
}

/// Files read again while what was read of them is still in the context
/// (not after a compaction), in a share of what agents read that matters.
fn rereads(entries: &[(&Path, &Entry)], out: &mut Vec<Finding>) {
    let (mut wasted, mut read, mut sessions, mut times) = (0u64, 0u64, 0usize, 0u32);
    let mut files: BTreeMap<&str, (u32, u64)> = BTreeMap::new();
    for (_, e) in entries {
        read += e.digest.read_chars;
        if e.digest.reread_chars == 0 {
            continue;
        }
        wasted += e.digest.reread_chars;
        sessions += 1;
        for (file, (n, chars)) in &e.digest.rereads {
            let f = files.entry(file).or_default();
            f.0 += n;
            f.1 += chars;
            times += n;
        }
    }
    let cost = wasted / CHARS;
    // A tenth of what is read, read again: the noise of a long session is less.
    if sessions < RECUR_SESSIONS || pct(wasted, read) < 10 || cost < 10_000 {
        return;
    }
    let mut top: Vec<(&str, (u32, u64))> = files.into_iter().collect();
    top.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    let names: Vec<String> = top.iter().take(3).map(|(f, (n, c))| format!("{f} ({n} times, {})", kchars(*c))).collect();
    out.push(Finding {
        key: "reread".into(),
        title: format!("Agents re-read files already in their context: {times} reads, {}", tokens(cost)),
        lines: vec![
            format!("{}% of what agents read was a file they had read already since the last compaction: the same text taken in again.", pct(wasted, read)),
            format!("In {sessions} sessions; most: {}.", names.join(", ")),
        ],
        actions: vec![Action::Rule {
            text: "Do not read a file again that you read in this conversation: what you read is still in your context. After you change it, read only the changed lines (offset and limit); \
                   to find code, use Grep or ideae's MCP tools `symbols` and `definition` rather than reading files whole."
                .into(),
        }],
        weight: cost,
        heuristic: false,
    });
}

/// What a command's quiet form is called.
fn quiet_flag(head: &str) -> Option<&'static str> {
    match head.split(' ').next()? {
        "cargo" => Some("-q"),
        "npm" | "pnpm" | "yarn" => Some("--silent"),
        "pytest" | "mvn" | "gradle" | "gradlew" | "pip" => Some("-q"),
        "make" => Some("-s"),
        _ => None,
    }
}

/// A command whose whole output, [`super::BIG`] characters or more, goes
/// into the agent's context again and again.
fn dumps(entries: &[(&Path, &Entry)], out: &mut Vec<Finding>) {
    let mut all: BTreeMap<&str, (u32, u64, u32)> = BTreeMap::new();
    for (_, e) in entries {
        for (head, (n, chars)) in &e.digest.dumps {
            let a = all.entry(head).or_default();
            a.0 += n;
            a.1 += chars;
            a.2 += 1;
        }
    }
    for (head, (n, chars, sessions)) in all {
        if sessions < FEWEST_SESSIONS || n < 3 {
            continue;
        }
        // What a short output would have been is not counted.
        let cost = chars.saturating_sub(u64::from(n) * 8_000) / CHARS;
        let average = chars / u64::from(n);
        let quiet = quiet_flag(head).map(|f| format!("add `{f}`, or ")).unwrap_or_default();
        out.push(Finding {
            key: format!("dump:{head}"),
            title: format!("`{head}` floods agents' context: {n} outputs of {} on average, {}", kchars(average), tokens(cost)),
            lines: vec![
                format!("Its whole output goes to the agent: {} a run on average, where the end of it says what matters.", kchars(average)),
                format!("{n} times in {sessions} sessions."),
            ],
            actions: vec![Action::Rule { text: format!("Keep the output of `{head}` short: {quiet}pipe it through `2>&1 | tail -n 80`; its whole output is about {} and fills your context.", kchars(average)) }],
            weight: cost,
            heuristic: false,
        });
    }
}

fn median(mut values: Vec<u64>) -> u64 {
    values.sort_unstable();
    values.get(values.len() / 2).copied().unwrap_or(0)
}

/// A session calling one tool many times as often, for each of your
/// prompts, as the project's sessions do: a narrow query in a loop. A long
/// session is not one by its length, and looking around (grep, cat, a
/// script) is how agents work.
fn outliers(entries: &[(&Path, &Entry)], out: &mut Vec<Finding>) {
    let mut by_tool: BTreeMap<&str, Vec<(u32, u64, &Path, &Entry)>> = BTreeMap::new();
    for (path, e) in entries {
        let turns = u64::from(e.digest.turns.max(1));
        for (tool, n) in &e.digest.per_tool {
            // Calls per prompt, in hundredths.
            by_tool.entry(tool).or_default().push((*n, u64::from(*n) * 100 / turns, path, e));
        }
    }
    let mut found = Vec::new();
    for (tool, uses) in by_tool {
        // What changes files is the work itself, however often.
        let shell = tool.strip_prefix("Bash(").and_then(|t| t.strip_suffix(')'));
        if ["Edit", "Write", "MultiEdit", "NotebookEdit", "TodoWrite", "Read", "Bash"].contains(&tool) || shell.is_some_and(super::exploratory) || uses.len() < 3 {
            continue;
        }
        let middle = median(uses.iter().map(|u| u.1).collect()).max(1);
        if let Some((n, rate, path, e)) = uses.iter().filter(|u| u.0 >= FEWEST_CALLS && u.1 >= middle * u64::from(OUTLIER)).max_by_key(|u| u.1) {
            let turns = u64::from(e.digest.turns.max(1));
            let usual = (middle * turns / 100) as u32;
            let cost = u64::from(n.saturating_sub(usual)) * e.digest.per_call();
            found.push((cost, tool, *n, usual, rate / middle, *path));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    for (cost, tool, n, usual, times, path) in found.into_iter().take(3) {
        let prompt = format!(
            "In this session the agent called `{tool}` {n} times, where a session of this project with as many prompts calls it about {usual} times. Its transcript is {}. \
             Read it and say what it was looking for call by call, and the one line for CLAUDE.md (AGENTS.md for other agents) that would have got it in a few calls \
             (a wider query, an aggregate, a narrower filter).",
            path.display()
        );
        out.push(Finding {
            key: format!("calls:{tool}:{}", name_of(path)),
            title: format!("One session called `{tool}` {n} times: {times}× the usual for its prompts, {}", tokens(cost)),
            lines: vec![
                format!("A narrow query asked again and again: {n} calls where the project's sessions make about {usual} for as many prompts."),
                format!("Session {}.", name_of(path)),
            ],
            actions: vec![
                Action::Rule { text: format!("Ask `{tool}` for what you need in few calls: a wider range, an aggregate or a narrower filter, not one item a call over and over.") },
                Action::AskWhy { transcript: path.to_path_buf(), prompt },
            ],
            weight: cost,
            heuristic: false,
        });
    }
}

/// The same call again and again in a row, in more than one session.
fn loops(entries: &[(&Path, &Entry)], out: &mut Vec<Finding>) {
    let mut all: BTreeMap<&str, (u32, u64, u32, bool, String)> = BTreeMap::new();
    for (_, e) in entries {
        for (label, l) in &e.digest.loops {
            let a = all.entry(label).or_default();
            a.0 += l.repeats;
            a.1 += u64::from(l.repeats) * e.digest.per_call() + l.chars / CHARS;
            a.2 += 1;
            a.3 |= l.failed;
            if !l.error.is_empty() {
                a.4 = l.error.clone();
            }
        }
    }
    for (label, (repeats, cost, sessions, failed, error)) in all {
        if sessions < FEWEST_SESSIONS {
            continue;
        }
        let (cause, text) = if failed {
            (format!("It failed the same way each time{}", if error.is_empty() { ".".into() } else { format!(": {error}") }), format!("When `{label}` fails, do not make the same call again unchanged: read the error and change the call or the code first."))
        } else {
            ("It gave back the same each time: the agent waited for something to change, or did not keep what it got.".into(), format!("Do not repeat `{label}` to wait for a change: make the call once, and if you must wait, wait with a timeout and say what for."))
        };
        out.push(Finding {
            key: format!("loop:{label}"),
            title: format!("Agents repeat {label} in a row: {repeats} calls in vain, {}", tokens(cost)),
            lines: vec![cause, format!("{ROUND} times or more in a row, in {sessions} sessions.")],
            actions: vec![Action::Rule { text }],
            weight: cost,
            heuristic: false,
        });
    }
}

/// A file whose changes are followed by failing tests far more often than
/// the project's other changes; and a session going round on one.
fn breaking(entries: &[(&Path, &Entry)], sessions: &[Session], out: &mut Vec<Finding>) {
    // The project's own: how often a session that ran tests saw them fail.
    let tested: Vec<&Entry> = entries.iter().map(|(_, e)| *e).filter(|e| e.digest.test_runs > 0).collect();
    let baseline = tested.iter().filter(|e| e.digest.test_fails > 0).count() as f64 / tested.len().max(1) as f64;
    let mut files: BTreeMap<&str, (usize, usize, u32, u64, Vec<String>)> = BTreeMap::new();
    for s in sessions.iter().filter(|s| s.entry.digest.test_runs > 0) {
        for file in s.edits.keys() {
            files.entry(file).or_default().0 += 1;
        }
        for (file, b) in &s.entry.digest.broke {
            let f = files.entry(file).or_default();
            f.1 += 1;
            f.2 += b.times;
            f.3 += u64::from(b.times) * s.entry.digest.per_call();
            if f.4.len() < 3 && !b.error.is_empty() && !f.4.contains(&b.error) {
                f.4.push(b.error.clone());
            }
        }
    }
    for (file, (changed, broke, times, cost, errors)) in files {
        let share = broke as f64 / changed.max(1) as f64;
        if broke < RECUR_SESSIONS || share < (baseline * 1.5).max(0.5) {
            continue;
        }
        let prompt = format!(
            "In {broke} of {changed} agents' sessions of this project that changed `{file}` and ran the tests, the tests failed after the change ({times} failing runs, {} to fix them); \
             in the project's sessions as a whole, {}% see a failing run. Errors seen: {}.\n\
             Read `{file}` and those errors, find what agents keep getting wrong about it (something it must keep true, an order, a generated part, a test that pins it), \
             and add one or two lines to CLAUDE.md (AGENTS.md for other agents) that say it.",
            tokens(cost),
            (baseline * 100.).round(),
            if errors.is_empty() { "none kept".to_string() } else { errors.join("; ") }
        );
        let mut lines = vec![format!("Tests failed after a change to it in {broke} of {changed} sessions ({}%), against {}% of the project's sessions.", (share * 100.).round(), (baseline * 100.).round())];
        lines.extend(errors.first().map(|e| format!("An error: {e}")));
        out.push(Finding {
            key: format!("breaks:{file}"),
            title: format!("Changes to {file} break the tests: {times} failing runs in {broke} sessions, {}", tokens(cost)),
            lines,
            actions: vec![Action::Task { title: format!("Write down what changes to {file} must keep"), prompt }],
            weight: cost,
            heuristic: false,
        });
    }
    // One file changed again and again in a session, the tests failing between.
    let mut churn: Vec<(u64, &Session, &str, u32, u32, String)> = sessions
        .iter()
        .filter_map(|s| {
            let (file, b) = s.entry.digest.broke.iter().filter(|(f, b)| b.times >= 2 && s.edits.get(f.as_str()).is_some_and(|n| *n >= CHURN)).max_by_key(|(_, b)| b.times)?;
            Some((u64::from(b.times) * s.entry.digest.per_call(), s, file.as_str(), s.edits[file.as_str()], b.times, b.error.clone()))
        })
        .collect();
    churn.sort_by(|a, b| b.0.cmp(&a.0));
    for (cost, s, file, edits, times, error) in churn.into_iter().take(2) {
        let prompt = format!(
            "In one session of this project the agent changed `{file}` {edits} times, and the tests failed after its changes {times} times (last: {error}). Its transcript is {}. \
             Read it and say what it misunderstood about `{file}`, and give the exact line for CLAUDE.md (AGENTS.md for other agents) that would have got it right the first time.",
            s.path.display()
        );
        out.push(Finding {
            key: format!("churn:{file}:{}", name_of(s.path)),
            title: format!("{file} changed {edits} times in one session, the tests failing {times} times between: {}", tokens(cost)),
            lines: vec![format!("The agent went round on it: change, failing tests, change again. Last error: {error}"), format!("Session {}.", name_of(s.path))],
            actions: vec![Action::AskWhy { transcript: s.path.to_path_buf(), prompt }],
            weight: cost,
            heuristic: false,
        });
    }
}

/// A session whose prompts cost more than three times what a prompt costs
/// in the project's sessions, when something in it explains why:
/// compactions coming fast, large outputs, re-reads. A long session costs
/// much by its length alone, and is no finding.
fn costly(sessions: &[Session], out: &mut Vec<Finding>) {
    let costs: Vec<(&Session, u64, u64)> = sessions
        .iter()
        .map(|s| (s, s.tokens.weight(), u64::from(s.entry.digest.turns.max(1))))
        .filter(|(_, w, _)| *w > 0)
        .map(|(s, w, turns)| (s, w, w / turns))
        .collect();
    if costs.len() < COST_SESSIONS {
        return;
    }
    let middle = median(costs.iter().map(|(_, _, per)| *per).collect()).max(1);
    let mut over: Vec<&(&Session, u64, u64)> = costs.iter().filter(|(_, _, per)| *per > middle * MEDIANS).collect();
    over.sort_by(|a, b| (b.1 - b.1.min(middle * u64::from(b.0.entry.digest.turns.max(1)))).cmp(&(a.1 - a.1.min(middle * u64::from(a.0.entry.digest.turns.max(1))))));
    let mut told = 0;
    for (s, w, per) in over {
        let d = &s.entry.digest;
        let turns = d.turns.max(1);
        let mut causes = Vec::new();
        // Compacted every few prompts: its context filled fast, not with time.
        if d.compacts >= 2 && d.compacts * 4 > turns {
            causes.push(format!("its context filled fast and was compacted {} times in {turns} prompts", d.compacts));
        }
        if d.largest.1 >= super::BIG as u64 {
            causes.push(format!("{} gave {} at once", d.largest.0, kchars(d.largest.1)));
        }
        if d.reread_chars >= super::BIG as u64 {
            causes.push(format!("{} of files read again", kchars(d.reread_chars)));
        }
        let dumped: u64 = d.dumps.values().map(|(_, c)| c).sum();
        if dumped >= 2 * super::BIG as u64 {
            causes.push(format!("{} of command output", kchars(dumped)));
        }
        // Costly work is not a problem by itself: only one with a cause.
        if causes.is_empty() {
            continue;
        }
        let times = per / middle;
        let excess = w.saturating_sub(middle * u64::from(turns));
        let prompt = format!(
            "Each prompt of this session cost {times} times what a prompt costs in this project's sessions ({} over that in all): {}. Its transcript is {}. \
             Read it and say what took the most, and give the exact line for CLAUDE.md (AGENTS.md for other agents), or the change to a script, that would have saved it.",
            tokens(excess),
            causes.join("; "),
            s.path.display()
        );
        out.push(Finding {
            key: format!("cost:{}", name_of(s.path)),
            title: format!("A session's prompts cost {times}× the usual: {} over it", tokens(excess)),
            lines: vec![
                format!("Most likely: {}.", causes.join("; ")),
                format!("{} tool calls for {turns} prompts; a prompt costs {} in the median of {} sessions.", d.calls, tokens(middle), costs.len()),
            ],
            actions: vec![Action::AskWhy { transcript: s.path.to_path_buf(), prompt }],
            weight: excess,
            heuristic: false,
        });
        told += 1;
        if told == 3 {
            break;
        }
    }
}

/// A skill offered to the agents and never loaded: what its listing costs
/// every session is spent in vain. Guessed: the skills are those on disk now.
fn skills(entries: &[(&Path, &Entry)], sessions: &[Session], ctx: &Context, out: &mut Vec<Finding>) {
    let loaded: BTreeSet<&str> = entries.iter().flat_map(|(_, e)| e.digest.skills.iter()).map(|s| s.rsplit(':').next().unwrap_or(s)).collect();
    for skill in &ctx.skills {
        if loaded.contains(skill.name.as_str()) {
            continue;
        }
        let offered = sessions.iter().filter(|s| s.entry.kind == Kind::Claude && s.entry.of == Of::Main && s.entry.mtime >= skill.since).count();
        if offered < SKILL_SESSIONS {
            continue;
        }
        let cost = offered as u64 * ((skill.name.len() + skill.description.len()) as u64 / CHARS + 10);
        let whose = if skill.own { "the project's" } else { "your own" };
        let prompt = format!(
            "The skill `{}` ({}) is offered to agents of this project and none loaded it in {offered} sessions since it was written. An agent loads a skill by its description: {}. \
             Rewrite the description so it names the requests it is for, in the words such a request would have, and when not to use it; or, if the skill is not needed here, remove it.",
            skill.name,
            skill.path.display(),
            if skill.description.is_empty() { "it has none".to_string() } else { format!("\"{}\"", skill.description) }
        );
        let mut lines = vec![if skill.description.is_empty() { "It has no description to be chosen by.".to_string() } else { format!("Its description may not say when it is for: {}", crate::said::cap(&skill.description, 200)) }];
        lines.push(format!("Not loaded in any of {offered} sessions since it was written; {whose}."));
        out.push(Finding {
            key: format!("skill:{}", skill.name),
            title: format!("The skill {} is never loaded: offered in {offered} sessions, {}", skill.name, tokens(cost)),
            lines,
            actions: vec![Action::Task { title: format!("Make the skill {} found", skill.name), prompt }],
            weight: cost,
            heuristic: true,
        });
    }
}

/// Sessions that ended with changes no test ran after, in a share of
/// those that changed files: a turn each, at least, to find it later.
fn untested(entries: &[(&Path, &Entry)], sessions: &[Session], ctx: &Context, out: &mut Vec<Finding>) {
    let mut heads: BTreeMap<&str, u32> = BTreeMap::new();
    for (_, e) in entries {
        for head in &e.digest.tests {
            *heads.entry(head).or_default() += 1;
        }
    }
    let Some((head, _)) = heads.into_iter().max_by_key(|(_, n)| *n) else { return };
    let changed: Vec<&Session> = sessions.iter().filter(|s| s.entry.of == Of::Main && !s.edits.is_empty() && s.entry.mtime + QUIET <= ctx.now).collect();
    let untested: Vec<&&Session> = changed.iter().filter(|s| s.entry.digest.untested).collect();
    if untested.len() < UNTESTED_SESSIONS || untested.len() * 100 < changed.len() * UNTESTED_SHARE {
        return;
    }
    let cost: u64 = untested.iter().map(|s| s.entry.digest.per_call() * 3).sum();
    out.push(Finding {
        key: "untested".into(),
        title: format!("Agents say they are done without running the tests: {} of {} sessions, {}", untested.len(), changed.len(), tokens(cost)),
        lines: vec![
            format!("No test ran after their last change, though the tests agents run here are `{head}`."),
            format!("In {} of {} sessions that changed files ({}%).", untested.len(), changed.len(), untested.len() * 100 / changed.len().max(1)),
        ],
        actions: vec![Action::Rule { text: format!("After your last change, run the tests (`{head}`) before you say the work is done, and say how they went.") }],
        weight: cost,
        heuristic: false,
    });
}

/// What you tell agents in session after session and the project's rules
/// do not say: alike prompts (MinHash over runs of three words, bands of
/// two) in three sessions or more.
fn repeated(sessions: &[Session], ctx: &Context, out: &mut Vec<Finding>) {
    let rules = super::rule_runs(&ctx.rules);
    let said: Vec<(usize, &Said)> = sessions.iter().enumerate().flat_map(|(n, s)| s.entry.digest.prompts.iter().map(move |p| (n, p))).filter(|(_, p)| p.sig.len() == super::SIG).collect();
    let mut parent: Vec<usize> = (0..said.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    // Each prompt compared with a few of those before it that share a band
    // and are not in its group already: a bucket of many is of prompts
    // joined by then.
    let mut buckets: HashMap<(usize, u32, u32), Vec<usize>> = HashMap::new();
    for (i, (_, p)) in said.iter().enumerate() {
        let mut tried = 0;
        for band in 0..super::SIG / 2 {
            let bucket = buckets.entry((band, p.sig[band * 2], p.sig[band * 2 + 1])).or_default();
            for &j in bucket.iter() {
                if tried >= BAND_TRIES {
                    break;
                }
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                if ri == rj {
                    continue;
                }
                tried += 1;
                if super::alike(&p.sig, &said[j].1.sig) >= ALIKE {
                    parent[ri] = rj;
                }
            }
            if bucket.len() < BUCKET {
                bucket.push(i);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..said.len() {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut found: Vec<(usize, Vec<usize>)> = groups
        .into_values()
        // A session continued in another file carries its prompts along: one
        // said at the same moment is one, whichever files have it.
        .map(|members| {
            let mut seen = BTreeSet::new();
            let members: Vec<usize> = members.into_iter().filter(|&i| said[i].1.at == 0 || seen.insert(said[i].1.at)).collect();
            (members.iter().map(|&i| said[i].0).collect::<BTreeSet<_>>().len(), members)
        })
        .filter(|(n, _)| *n >= RECUR_SESSIONS)
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    for (n, members) in found.into_iter().take(3) {
        let latest = members.iter().max_by_key(|&&i| said[i].1.at).map(|&i| said[i].1).unwrap_or(said[members[0]].1);
        if !ctx.rules.is_empty() && super::said_in(&latest.text, &rules) >= IN_RULES {
            continue;
        }
        let first = members.iter().min_by_key(|&&i| (said[i].1.at, &said[i].1.text)).map(|&i| said[i].1).unwrap_or(latest);
        // Each time a turn of the session's agent goes to hearing it.
        let cost: u64 = members.iter().map(|&i| sessions[said[i].0].entry.digest.per_call()).sum::<u64>() + (latest.text.len() as u64 / CHARS) * n as u64;
        out.push(Finding {
            key: format!("said:{:016x}", super::hash(first.text.as_bytes())),
            title: format!("You tell agents the same in {n} sessions: {}", tokens(cost)),
            lines: vec!["The project's rules do not say it, so each new session has to be told again.".into(), format!("Last time: {}", crate::said::cap(&latest.text, 160))],
            actions: vec![Action::Rule { text: latest.text.clone() }],
            weight: cost,
            heuristic: false,
        });
    }
}

/// A tool whose calls waited for your permission again and again, and
/// that you allowed: a line in `.claude/settings.json` allows it.
fn asked(entries: &[(&Path, &Entry)], out: &mut Vec<Finding>) {
    let mut asked: BTreeMap<&str, (u32, u32, u64, u32, u64)> = BTreeMap::new();
    for (_, e) in entries {
        for (rule, a) in &e.digest.asked {
            let all = asked.entry(rule).or_default();
            all.0 += a.asked;
            all.1 += a.refused;
            all.2 += a.secs;
            all.3 += 1;
            all.4 += u64::from(a.asked) * e.digest.per_call();
        }
    }
    for (rule, (times, refused, secs, sessions, cost)) in asked {
        if times < 3 || sessions < FEWEST_SESSIONS || refused * 5 > times {
            continue;
        }
        let waited = if secs >= 60 { format!(", {} min waiting", secs / 60) } else { String::new() };
        let outside = rule.contains("(//");
        let mut lines = vec![if outside {
            format!("You allowed it {} of {times} times: files outside the project are asked for each time; a rule for that folder lets them be read without asking.", times - refused)
        } else {
            format!("You allowed it {} of {times} times: a rule lets it run without asking.", times - refused)
        }];
        lines.push(format!("Asked {times} times in {sessions} sessions{waited}."));
        out.push(Finding {
            key: format!("allow:{rule}"),
            title: if outside {
                format!("Agents wait for your permission for files outside the project ({rule}): {times} times{waited}")
            } else {
                format!("Agents wait for your permission to use {rule}: {times} times{waited}")
            },
            lines,
            actions: vec![Action::Allow { rule: rule.to_string() }],
            weight: cost,
            heuristic: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{Digest, Event, Reading};

    fn entry(kind: Kind, of: Of, session: &str, edits: u32) -> Entry {
        let mut digest = Digest::default();
        for _ in 0..edits {
            digest.take(Event::Edit { path: "src/a.rs".into() });
        }
        Entry { kind, of, digest, reading: Reading { session: session.into(), ..Reading::default() }, ..Entry::default() }
    }

    /// A subagent's work counts as its session's; a chat's journal of a
    /// session read from the agent's own transcript is that session once.
    #[test]
    fn a_session_is_one_with_its_subagents_and_once() {
        let mut index = Index::default();
        index.files.insert("/c/-w-t/s-1.jsonl".into(), entry(Kind::Claude, Of::Main, "s-1", 3));
        index.files.insert("/c/-w-t/s-1/subagents/agent-a.jsonl".into(), entry(Kind::Claude, Of::Subagent, "s-1", 2));
        index.files.insert("/acp/t-1.jsonl".into(), entry(Kind::Acp, Of::Main, "s-1", 1));
        index.files.insert("/acp/t-2.jsonl".into(), entry(Kind::Acp, Of::Main, "other", 1));
        let entries = unique(&index);
        assert_eq!(entries.len(), 3, "the chat's copy of s-1 left out");
        let sessions = sessions(&entries);
        assert_eq!(sessions.len(), 2);
        let main = sessions.iter().find(|s| s.path == Path::new("/c/-w-t/s-1.jsonl")).unwrap();
        assert_eq!(main.edits["src/a.rs"], 5);
    }

    #[test]
    fn an_argument_is_told_by_its_shape() {
        use crate::sessions::shape;
        use serde_json::json;
        assert_eq!(shape(&json!("2026-01-02")), "a date (YYYY-MM-DD)");
        assert_eq!(shape(&json!("2026-01-02T03:04:05Z")), "a time (YYYY-MM-DDTHH:MM:SSZ)");
        assert_eq!(shape(&json!("2026-01-02T03:04:05+02:00")), "a time (YYYY-MM-DDTHH:MM:SS+HH:MM)");
        assert_eq!(shape(&json!("AB-1234")), "text like aa-0000");
        assert_eq!(shape(&json!("find the slow queries of last week")), "text of 34 characters");
        assert_eq!(shape(&json!(5)), "a whole number");
        assert_eq!(shape(&json!(["a", "b"])), "a list of 2 (text of 1 characters each)");
        assert_eq!(crate::sessions::normal_error("error: 'x' not found at /a/b line 12"), "error: … not found at … line …");
    }
}
