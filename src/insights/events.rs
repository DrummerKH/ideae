//! What ideae saw happen in a project's tasks, as it happened, for the
//! findings no transcript holds: checks after an agent's turn, CI's failed
//! steps, permission waited for, files tasks conflict over, the judge's
//! picks. A line each in a small file beside the state, its oldest lines
//! dropped past a size; written off the UI thread.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ideae_core::sessions::{Action, Finding};
use serde::{Deserialize, Serialize};

/// Past this size the log keeps its newer half.
const MOST_BYTES: u64 = 256 * 1024;
/// Events older than this are not counted.
const DAYS: u64 = 60;
/// What of an error line is kept.
const LINE: usize = 160;

/// The project's check failing after an agent's turn in this share of
/// its tasks (percent), in this many tasks at least.
const CHECK_SHARE: usize = 30;
const CHECK_TASKS: usize = 3;
/// A CI step failing in this many tasks.
const CI_TASKS: usize = 3;
/// A wait for permission this long counts; this many of them, in this many tasks.
const LONG_WAIT: u64 = 20;
const WAITS: usize = 3;
const WAIT_TASKS: usize = 2;
/// A file that conflicted between this many pairs of tasks.
const CONFLICT_PAIRS: usize = 2;
/// The judge's verdicts on groups of more than one agent, and the share
/// (percent) one agent's variant was kept in.
const VERDICTS: usize = 3;
const PICK_SHARE: usize = 75;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// The project's check, run after an agent's turn.
    Check {
        task: PathBuf,
        title: String,
        failed: bool,
        #[serde(default)]
        command: String,
        /// Its error line, short and masked.
        #[serde(default)]
        line: String,
    },
    /// A request's CI as its host told: the checks that failed, none when it passed.
    Ci { task: PathBuf, title: String, failed: Vec<String> },
    /// The agent asked for permission, and waited this long for the answer.
    Waited { task: PathBuf, title: String, rule: String, secs: u64 },
    /// Two tasks whose merge would conflict in these files.
    Conflict { tasks: Vec<PathBuf>, titles: Vec<String>, files: Vec<String> },
    /// The judge of a group of variants kept this agent's, of these.
    Judged { group: String, picked: String, among: Vec<String> },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Logged {
    pub at: u64,
    #[serde(flatten)]
    pub event: Event,
}

/// An error line as kept: the first that says so, short, what looks like a secret masked.
pub fn error_line(output: &str) -> String {
    let lines = || output.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines().find(|l| {
        let lower = l.to_lowercase();
        lower.contains("error") || lower.contains("failed") || lower.contains("panicked")
    });
    line.or_else(|| lines().last()).map(|l| ideae_core::said::cap(&ideae_core::sessions::mask(l), LINE)).unwrap_or_default()
}

/// `event` at the end of the log at `file`, the log cut to its newer half
/// when it grew too large. Not for the UI thread.
pub fn append(file: &Path, event: Event) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Ok(line) = serde_json::to_string(&Logged { at: crate::state::now(), event }) else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(f, "{line}");
    }
    if std::fs::metadata(file).map_or(0, |m| m.len()) > MOST_BYTES {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let kept = lines[lines.len() / 2..].join("\n") + "\n";
        let tmp = file.with_extension("tmp");
        if std::fs::write(&tmp, kept).is_ok() {
            let _ = std::fs::rename(&tmp, file);
        }
    }
}

/// The log as written, lines that do not read left out. Not for the UI thread.
pub fn read(file: &Path) -> Vec<Logged> {
    std::fs::read_to_string(file).map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()).unwrap_or_default()
}

/// What a problem cost agents, as measured: what the tab sums up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    /// Tokens spent on it, as input-token equivalents: input, output at
    /// 5, a write to the cache at 1.25, a read of it at 0.1 (the
    /// sessions' findings tell this).
    pub tokens: u64,
    /// Runs that failed: a check, a CI job.
    pub runs: u32,
    /// Minutes an agent stood waiting for you.
    pub minutes: u64,
    /// Pairs of tasks that would not merge cleanly.
    pub conflicts: u32,
    /// Variants made and thrown away.
    pub variants: u32,
}

impl Cost {
    pub fn add(&mut self, other: &Cost) {
        self.tokens += other.tokens;
        self.runs += other.runs;
        self.minutes += other.minutes;
        self.conflicts += other.conflicts;
        self.variants += other.variants;
    }

    /// One number for the order of the cards only: each kind of loss as
    /// the tokens an agent would spend making it good again, roughly.
    pub fn score(&self) -> u64 {
        self.tokens + u64::from(self.runs) * 20_000 + self.minutes * 10_000 + u64::from(self.conflicts) * 50_000 + u64::from(self.variants) * 100_000
    }

    /// `≈1.2M tokens · 14 failed runs · 35 min waiting for you`.
    pub fn label(&self) -> String {
        let plural = |n: u64, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
        let mut parts = Vec::new();
        if self.tokens > 0 {
            parts.push(format!("≈{} tokens' worth", super::tokens::tokens_label(self.tokens as f64)));
        }
        if self.runs > 0 {
            parts.push(plural(self.runs.into(), "failed run", "failed runs"));
        }
        if self.minutes > 0 {
            parts.push(format!("{} min waiting for you", self.minutes));
        }
        if self.conflicts > 0 {
            parts.push(plural(self.conflicts.into(), "pair of tasks in conflict", "pairs of tasks in conflict"));
        }
        if self.variants > 0 {
            parts.push(plural(self.variants.into(), "variant thrown away", "variants thrown away"));
        }
        parts.join(" · ")
    }
}

/// A finding of ideae's own: its title the problem and what it cost, its
/// first line the likely cause, the rest evidence; its first action the
/// fix. With the tasks it is seen in.
#[derive(Clone, Debug, PartialEq)]
pub struct Own {
    pub finding: Finding,
    pub cost: Cost,
    /// Each task's path and title, as they were.
    pub tasks: Vec<(PathBuf, String)>,
}

fn pct(part: usize, all: usize) -> usize {
    (part * 100).checked_div(all).unwrap_or(0)
}

/// The item said most often, with how often.
fn most_often<'a>(items: impl Iterator<Item = &'a str>) -> Option<(String, usize)> {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for item in items.filter(|i| !i.is_empty()) {
        *count.entry(item).or_default() += 1;
    }
    count.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0))).map(|(item, n)| (item.to_string(), n))
}

fn times(n: usize) -> String {
    if n == 1 { "once".into() } else { format!("{n} times") }
}

/// What the events of the last [`DAYS`] show, each with what to do.
pub fn findings(events: &[Logged], now: u64) -> Vec<Own> {
    let events: Vec<&Event> = events.iter().filter(|e| e.at + DAYS * 86_400 >= now).map(|e| &e.event).collect();
    let mut out = Vec::new();
    let mut titles: BTreeMap<&Path, &str> = BTreeMap::new();
    let tasks_of = |tasks: &mut dyn Iterator<Item = &Path>, titles: &BTreeMap<&Path, &str>| -> Vec<(PathBuf, String)> { tasks.map(|t| (t.to_path_buf(), titles.get(t).copied().unwrap_or_default().to_string())).collect() };

    // The check after an agent's turn.
    let mut checked: BTreeMap<&Path, bool> = BTreeMap::new();
    let mut lines = Vec::new();
    let mut command = String::new();
    for e in &events {
        if let Event::Check { task, title, failed, command: c, line } = e {
            titles.insert(task, title);
            *checked.entry(task).or_default() |= *failed;
            if *failed {
                lines.push(line.as_str());
                if !c.is_empty() {
                    command = c.clone();
                }
            }
        }
    }
    let failing: Vec<&Path> = checked.iter().filter(|(_, f)| **f).map(|(t, _)| *t).collect();
    if failing.len() >= CHECK_TASKS && pct(failing.len(), checked.len()) >= CHECK_SHARE {
        let (runs, share) = (lines.len(), pct(failing.len(), checked.len()));
        let named = if command.is_empty() { "the project's check".to_string() } else { format!("`{command}`") };
        let most = most_often(lines.iter().copied());
        // One error most of the time: that is what they trip on.
        let (cause, rule) = match &most {
            Some((line, n)) if *n * 2 >= runs => (
                format!("Most of the time the same error ({} of {runs}): {line}", n),
                format!("Before you end a turn, run {named} and fix what it reports; it most often fails on: {line}"),
            ),
            _ => (
                format!("Agents end their turn without running {named}: nothing they read tells them to."),
                format!("Before you end a turn, run {named} and fix what it reports."),
            ),
        };
        let mut evidence = vec![format!("It failed after a turn in {} of {} tasks ({share}%), {} in all.", failing.len(), checked.len(), times(runs))];
        let mut seen: Vec<(String, usize)> = Vec::new();
        for line in lines.iter().filter(|l| !l.is_empty()) {
            match seen.iter_mut().find(|(l, _)| l == line) {
                Some((_, n)) => *n += 1,
                None => seen.push((line.to_string(), 1)),
            }
        }
        seen.sort_by(|a, b| b.1.cmp(&a.1));
        evidence.extend(seen.iter().take(3).map(|(l, n)| format!("{}: {l}", times(*n))));
        let mut prompt = format!("In this project {named} fails after an agent's turn in {} of {} tasks ({share}%), {} in all.", failing.len(), checked.len(), times(runs));
        if let Some((line, n)) = &most {
            prompt.push_str(&format!(" The error seen most ({}): {line}", times(*n)));
        }
        prompt.push_str("\nFind out why agents leave it failing. Fix the check where it is flaky or slow for nothing; else write in CLAUDE.md (AGENTS.md for other agents) exactly what to run before a turn ends and what it catches.");
        let cost = Cost { runs: runs as u32, ..Cost::default() };
        out.push(Own {
            finding: Finding {
                key: "check:after-turn".into(),
                title: format!("The check fails after agents' turns: {}", cost.label()),
                lines: [vec![cause], evidence].concat(),
                actions: vec![Action::Rule { text: rule }, Action::Task { title: "Agents leave the check failing".into(), prompt }],
                weight: cost.score(),
                heuristic: false,
            },
            cost,
            tasks: tasks_of(&mut failing.iter().copied(), &titles),
        });
    }

    // CI's steps.
    let mut with_ci: BTreeSet<&Path> = BTreeSet::new();
    let mut steps: BTreeMap<&str, (usize, BTreeSet<&Path>)> = BTreeMap::new();
    for e in &events {
        if let Event::Ci { task, title, failed } = e {
            titles.insert(task, title);
            with_ci.insert(task);
            for step in failed {
                let (runs, tasks) = steps.entry(step).or_default();
                *runs += 1;
                tasks.insert(task);
            }
        }
    }
    for (step, (runs, tasks)) in steps {
        if tasks.len() < CI_TASKS {
            continue;
        }
        let cost = Cost { runs: runs as u32, ..Cost::default() };
        let prompt = format!(
            "CI's `{step}` failed in {} of {} tasks of this project that had CI ({} in all): agents push without running it. Find what it runs, \
             make that easy to run here (a script, a make target), and write the exact command in CLAUDE.md (AGENTS.md for other agents) as \
             what to run before a push.",
            tasks.len(),
            with_ci.len(),
            times(runs)
        );
        out.push(Own {
            finding: Finding {
                key: format!("ci:{step}"),
                title: format!("CI's {step} fails for agents' pushes: {}", cost.label()),
                lines: vec![
                    format!("Agents push without running what `{step}` checks: nothing they read says how to run it here."),
                    format!("It failed in {} of {} tasks with CI.", tasks.len(), with_ci.len()),
                ],
                actions: vec![
                    Action::Task { title: format!("Make CI's {step} runnable before a push"), prompt },
                    Action::Rule { text: format!("Before you push, run here what CI's `{step}` step runs, and fix what fails.") },
                ],
                weight: cost.score(),
                heuristic: false,
            },
            cost,
            tasks: tasks_of(&mut tasks.iter().copied(), &titles),
        });
    }

    // Permission waited for.
    let mut waits: BTreeMap<&str, (usize, u64, BTreeSet<&Path>)> = BTreeMap::new();
    for e in &events {
        if let Event::Waited { task, title, rule, secs } = e {
            titles.insert(task, title);
            if *secs >= LONG_WAIT && !rule.is_empty() {
                let (n, all, tasks) = waits.entry(rule).or_default();
                *n += 1;
                *all += secs;
                tasks.insert(task);
            }
        }
    }
    for (rule, (n, secs, tasks)) in waits {
        if n < WAITS || tasks.len() < WAIT_TASKS {
            continue;
        }
        let cost = Cost { minutes: secs.div_ceil(60), ..Cost::default() };
        out.push(Own {
            finding: Finding {
                key: format!("allow:{rule}"),
                title: format!("Agents stood waiting for you to allow {rule}: {}", cost.label()),
                lines: vec![
                    "It is not in the project's .claude/settings.json permissions.allow, so every session asks again.".into(),
                    format!("Asked {} in {} tasks, each wait {LONG_WAIT} s or more.", times(n), tasks.len()),
                ],
                actions: vec![Action::Allow { rule: rule.to_string() }],
                weight: cost.score(),
                heuristic: false,
            },
            cost,
            tasks: tasks_of(&mut tasks.iter().copied(), &titles),
        });
    }

    // Files tasks conflict over.
    let mut files: BTreeMap<&str, BTreeSet<(&Path, &Path)>> = BTreeMap::new();
    for e in &events {
        if let Event::Conflict { tasks, titles: named, files: conflicting } = e {
            let [a, b] = tasks.as_slice() else { continue };
            for (t, title) in tasks.iter().zip(named) {
                titles.insert(t, title);
            }
            let pair = if a <= b { (a.as_path(), b.as_path()) } else { (b.as_path(), a.as_path()) };
            for f in conflicting {
                files.entry(f).or_default().insert(pair);
            }
        }
    }
    for (file, pairs) in files {
        if pairs.len() < CONFLICT_PAIRS {
            continue;
        }
        let tasks: BTreeSet<&Path> = pairs.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let cost = Cost { conflicts: pairs.len() as u32, ..Cost::default() };
        let prompt = format!(
            "Tasks of this project keep conflicting in `{file}`: {} pairs of tasks would not merge cleanly there. Look at how it is changed and \
             make parallel work on it collide less (split it, keep lists in an order new entries do not fight over); write in CLAUDE.md \
             (AGENTS.md for other agents) how to change it so merges stay clean.",
            pairs.len()
        );
        out.push(Own {
            finding: Finding {
                key: format!("conflict:{file}"),
                title: format!("Tasks conflict over {file}: {}", cost.label()),
                lines: vec![
                    format!("Tasks running at once change the same lines of {file}."),
                    format!("{} pairs of tasks would conflict there, {} tasks in all.", pairs.len(), tasks.len()),
                ],
                actions: vec![
                    Action::Rule { text: format!("Many tasks change `{file}` at once: keep your changes to it small and in a place of their own (new entries at the end, nothing reordered), so merges stay clean.") },
                    Action::Task { title: format!("Make {file} easier to change in parallel"), prompt },
                ],
                weight: cost.score(),
                heuristic: false,
            },
            cost,
            tasks: tasks_of(&mut tasks.iter().copied(), &titles),
        });
    }

    // The judge's picks: the last verdict of each group of more than one agent.
    let mut verdicts: BTreeMap<&str, (&str, BTreeSet<&str>)> = BTreeMap::new();
    for e in &events {
        if let Event::Judged { group, picked, among } = e {
            let among: BTreeSet<&str> = among.iter().map(String::as_str).collect();
            if among.len() > 1 {
                verdicts.insert(group, (picked, among));
            }
        }
    }
    let mut picks: BTreeMap<&str, (usize, usize, u32)> = BTreeMap::new();
    for (picked, among) in verdicts.values() {
        for agent in among {
            let (won, seen, others_lost) = picks.entry(agent).or_default();
            *seen += 1;
            if agent == picked {
                *won += 1;
                *others_lost += among.len() as u32 - 1;
            }
        }
    }
    for (agent, (won, seen, others_lost)) in picks {
        if seen < VERDICTS || pct(won, seen) < PICK_SHARE {
            continue;
        }
        let cost = Cost { variants: others_lost, ..Cost::default() };
        let prompt = format!(
            "When this project's tasks run as variants by several agents, the judge keeps {agent}'s in {won} of {seen}. Compare what {agent} does \
             that the others miss (the judge's reasons, their diffs) and write it in CLAUDE.md (AGENTS.md for other agents), so every agent does it; \
             if it is the agent itself, say so, and that {agent} could be the project's agent."
        );
        out.push(Own {
            finding: Finding {
                key: format!("judge:{agent}"),
                title: format!("The judge keeps {agent}'s variant, the others' work goes: {}", cost.label()),
                lines: vec![
                    format!("{agent} does something here the other agents do not: its variant was kept in {won} of {seen} groups it was in with another agent."),
                    "The project's agent is set in its menu: New tasks' agent.".into(),
                ],
                actions: vec![Action::Task { title: format!("What {agent} does better here"), prompt }],
                weight: cost.score(),
                heuristic: false,
            },
            cost,
            tasks: Vec::new(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(at: u64, event: Event) -> Logged {
        Logged { at, event }
    }

    fn check(task: &str, failed: bool) -> Event {
        Event::Check { task: task.into(), title: format!("T {task}"), failed, command: "make check".into(), line: if failed { "error: linker failed".into() } else { String::new() } }
    }

    #[test]
    fn the_log_keeps_its_newer_half_and_reads_what_it_can() {
        let dir = std::env::temp_dir().join(format!("ideae-events-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("p.events.jsonl");
        for n in 0..3000 {
            append(&file, Event::Judged { group: format!("g{n}"), picked: "a".into(), among: vec!["a".into(), "b".into()] });
        }
        assert!(std::fs::metadata(&file).unwrap().len() <= MOST_BYTES);
        std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"{not json\n").unwrap();
        let read = read(&file);
        assert!(read.len() > 100);
        assert!(matches!(&read.last().unwrap().event, Event::Judged { group, .. } if group == "g2999"), "the newest kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_check_failing_after_turns_in_many_tasks_is_found() {
        let now = 100 * 86_400;
        let mut events: Vec<Logged> = ["a", "b", "c"].iter().map(|t| at(now, check(t, true))).collect();
        events.extend(["d", "e", "f", "g"].iter().map(|t| at(now, check(t, false))));
        // A task whose check failed once and then passed: failed after a turn all the same.
        events.push(at(now, check("a", false)));
        let found = findings(&events, now);
        let own = found.iter().find(|o| o.finding.key == "check:after-turn").expect("3 of 7 tasks");
        let f = &own.finding;
        assert_eq!(own.cost, Cost { runs: 3, ..Cost::default() });
        assert!(f.title.ends_with(": 3 failed runs"), "the problem and its cost: {}", f.title);
        assert!(f.lines[0].contains("same error (3 of 3)") && f.lines[1].contains("3 of 7 tasks (42%)"), "the cause, then the evidence: {f:?}");
        assert!(matches!(&f.actions[0], Action::Rule { text } if text.contains("`make check`") && text.contains("linker failed")), "the fix names the check and the error");
        // Old ones do not count, nor too few.
        assert!(findings(&events, now + 61 * 86_400).is_empty());
        assert!(findings(&events[..2], now).is_empty());
    }

    #[test]
    fn ci_steps_waits_conflicts_and_picks_are_found() {
        let now = 1_000_000;
        let mut events = Vec::new();
        for t in ["a", "b", "c"] {
            events.push(at(now, Event::Ci { task: t.into(), title: t.into(), failed: vec!["lint".into()] }));
        }
        events.push(at(now, Event::Ci { task: "d".into(), title: "d".into(), failed: vec!["test".into()] }));
        for (t, secs) in [("a", 30), ("a", 45), ("b", 90), ("b", 5), ("c", 10)] {
            events.push(at(now, Event::Waited { task: t.into(), title: t.into(), rule: "Bash(cargo test:*)".into(), secs }));
        }
        for pair in [["a", "b"], ["b", "c"], ["b", "a"]] {
            events.push(at(now, Event::Conflict { tasks: pair.iter().map(PathBuf::from).collect(), titles: pair.iter().map(|s| s.to_string()).collect(), files: vec!["src/routes.rs".into()] }));
        }
        events.push(at(now, Event::Conflict { tasks: vec!["a".into(), "c".into()], titles: vec![], files: vec!["README.md".into()] }));
        for (g, picked) in [("g1", "Claude"), ("g2", "Claude"), ("g3", "Claude"), ("g4", "Codex"), ("g1", "Claude")] {
            events.push(at(now, Event::Judged { group: g.into(), picked: picked.into(), among: vec!["Claude".into(), "Codex".into()] }));
        }
        events.push(at(now, Event::Judged { group: "g5".into(), picked: "Codex".into(), among: vec!["Codex".into()] }));
        let found = findings(&events, now);
        let keys: Vec<&str> = found.iter().map(|o| o.finding.key.as_str()).collect();
        assert_eq!(keys, ["ci:lint", "allow:Bash(cargo test:*)", "conflict:src/routes.rs", "judge:Claude"]);
        let allow = &found[1];
        assert_eq!(allow.finding.actions, [Action::Allow { rule: "Bash(cargo test:*)".into() }]);
        assert_eq!(allow.cost.minutes, 3, "30 + 45 + 90 s");
        assert!(allow.finding.title.contains("3 min waiting") && allow.finding.lines[1].contains("3 times in 2 tasks"), "{:?}", allow.finding);
        assert_eq!(found[2].tasks.len(), 3, "a pair said twice is one");
        assert!(found[3].finding.lines[0].contains("3 of 4 groups") && found[3].finding.title.contains("3 variants thrown away"), "{:?}", found[3].finding);
        assert_eq!(found[2].cost.conflicts, 2);
        assert_eq!(found[0].cost.runs, 3);
        let mut all = Cost::default();
        for o in &found {
            all.add(&o.cost);
        }
        assert_eq!(all.label(), "3 failed runs · 3 min waiting for you · 2 pairs of tasks in conflict · 3 variants thrown away");
        assert_eq!(found[0].tasks.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
    }

    #[test]
    fn an_error_line_is_the_one_that_says_so_short_and_masked() {
        assert_eq!(error_line("Compiling x\nerror[E0425]: no `y`\n  --> src/a.rs"), "error[E0425]: no `y`");
        assert_eq!(error_line("ok\nexit 2"), "exit 2");
        assert!(error_line(&format!("error: {}", "ж".repeat(400))).chars().count() <= LINE);
        assert!(error_line("error token=abc").contains("•••"));
    }
}
