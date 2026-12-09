//! What you tell agents again and again across a project's tasks: offered,
//! once you have said it in three other tasks on two days, to keep as a rule
//! or a snippet. No text of a prompt is kept: only hashes of its runs of
//! three words, with the task and the day, by project; the text offered is
//! the prompt just sent. Read and written off the UI thread.

use std::{
    collections::HashSet,
    io::Write as _,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// Shorter is a command ("go on", "yes"), longer a document pasted.
const FEWEST_WORDS: usize = 8;
const MOST_CHARS: usize = 4000;
/// How alike two prompts are to be one said again (Jaccard of their runs).
const ALIKE: f32 = 0.6;
/// Said in this many other tasks, on this many days: worth keeping.
const OTHER_TASKS: usize = 3;
const DAYS: usize = 2;
/// Prompts kept by project; past this, the oldest go.
const KEPT: usize = 3000;
/// A rule file that has nearly all of it says it already.
const IN_RULES: f32 = 0.8;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Heard {
    /// The task, hashed.
    t: u64,
    /// Days since 1970.
    d: u32,
    /// Its runs of three words, hashed, sorted.
    s: Vec<u64>,
}

/// Said before: in how many other tasks, since which day.
#[derive(Clone, Debug, PartialEq)]
pub struct Repeat {
    pub tasks: usize,
    pub since: u32,
}

/// FNV-1a: the same hash in every run and build, unlike std's.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// The words of a prompt with what changes from one task to the next left
/// out (code, addresses, paths, numbers, `#12`): none for a command, a
/// prompt too short or too long to be an instruction said again.
pub fn words(text: &str) -> Option<Vec<String>> {
    let text = text.trim();
    if text.starts_with('/') || text.chars().count() > MOST_CHARS {
        return None;
    }
    let words = plain_words(text);
    (words.len() >= FEWEST_WORDS).then_some(words)
}

fn plain_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    // Fenced code is every other part between ``` and inline code between `.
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

/// Its runs of three words, hashed, sorted, each once.
fn runs(words: &[String]) -> Vec<u64> {
    let mut runs: Vec<u64> = words.windows(3).map(|w| hash(w.join(" ").as_bytes())).collect();
    runs.sort_unstable();
    runs.dedup();
    runs
}

fn alike(a: &[u64], b: &[u64]) -> f32 {
    let (mut i, mut j, mut both) = (0, 0, 0usize);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                both += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let either = a.len() + b.len() - both;
    if either == 0 { 0. } else { both as f32 / either as f32 }
}

/// How much of `a` is in `b`.
fn within(a: &[u64], b: &[u64]) -> f32 {
    if a.is_empty() {
        return 0.;
    }
    let b: HashSet<&u64> = b.iter().collect();
    a.iter().filter(|r| b.contains(r)).count() as f32 / a.len() as f32
}

pub fn today() -> u32 {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 86_400) as u32
}

/// Where a project's prompts are kept: `prompts/` beside the state.
fn file(dir: &Path, project: &str, what: &str) -> PathBuf {
    dir.join(format!("{:016x}.{what}", hash(project.as_bytes())))
}

fn read<T: for<'a> Deserialize<'a>>(path: &Path) -> Vec<T> {
    std::fs::read_to_string(path).map(|text| text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()).unwrap_or_default()
}

/// The store of prompts heard: `dir` is `prompts/` beside the state.
pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn here() -> Self {
        Self { dir: crate::state::state_dir().join("prompts") }
    }

    /// A prompt you sent in `task` of `project`, kept; said before in
    /// enough other tasks, how often and since when. Not when you said not
    /// to offer it, nor when `rules` (the task's CLAUDE.md, AGENTS.md) say it.
    pub fn heard(&self, project: &str, task: &str, text: &str, today: u32, rules: &str) -> Option<Repeat> {
        let runs = runs(&words(text)?);
        if runs.len() < 3 {
            return None;
        }
        let path = file(&self.dir, project, "jsonl");
        let mut heard: Vec<Heard> = read(&path);
        let me = hash(task.as_bytes());
        let mut tasks = HashSet::new();
        let mut days = HashSet::new();
        let mut since = today;
        for h in heard.iter().filter(|h| h.t != me && alike(&runs, &h.s) >= ALIKE) {
            tasks.insert(h.t);
            days.insert(h.d);
            since = since.min(h.d);
        }
        // The same said again in this task is said once.
        if !heard.iter().any(|h| h.t == me && alike(&runs, &h.s) >= 0.9) {
            let _ = std::fs::create_dir_all(&self.dir);
            heard.push(Heard { t: me, d: today, s: runs.clone() });
            if heard.len() > KEPT + KEPT / 5 {
                let keep = heard.split_off(heard.len() - KEPT);
                let text: String = keep.iter().filter_map(|h| serde_json::to_string(h).ok()).map(|l| l + "\n").collect();
                let _ = std::fs::write(&path, text);
            } else if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                let _ = writeln!(out, "{}", serde_json::to_string(heard.last()?).ok()?);
            }
        }
        days.insert(today);
        if tasks.len() < OTHER_TASKS || days.len() < DAYS {
            return None;
        }
        let muted: Vec<Vec<u64>> = read(&file(&self.dir, project, "muted"));
        if muted.iter().any(|m| alike(&runs, m) >= ALIKE) {
            return None;
        }
        if !rules.trim().is_empty() && within(&runs, &self::runs(&plain_words(rules))) >= IN_RULES {
            return None;
        }
        Some(Repeat { tasks: tasks.len(), since })
    }

    /// Not offered again: this prompt, and those like it.
    pub fn mute(&self, project: &str, text: &str) {
        let Some(words) = words(text) else { return };
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file(&self.dir, project, "muted"))
            && let Ok(line) = serde_json::to_string(&runs(&words))
        {
            let _ = writeln!(out, "{line}");
        }
    }
}

/// The part of a prompt sent that you wrote: what ideae put in the agent's
/// input before (a review asked, a failed check told) taken out of it.
pub fn own_part(sent: &str, put: &[String]) -> Option<String> {
    let sent = sent.trim();
    let mut own = sent.to_string();
    for put in put.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        if own.contains(put) {
            own = own.replacen(put, "", 1);
        }
    }
    let own = own.trim().to_string();
    (!own.is_empty()).then_some(own)
}

/// "Tue 2 Dec": a day as the offer names it.
pub fn day_label(day: u32) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    crate::local_time::day(u64::from(day) * 86_400 + 43_200, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: &str = "Run scripts/check.sh before you commit, and never push to main yourself.";

    fn store(name: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ideae-prompts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Store { dir: dir.clone() }, dir)
    }

    #[test]
    fn what_changes_from_task_to_task_is_left_out() {
        let w = words("Fix https://x.io/a #12 in src/a.rs: `let x = 1` then 42 tests, and tell me what broke here").unwrap();
        assert_eq!(w.join(" "), "fix in then tests and tell me what broke here");
        assert_eq!(words("/compact keep the plan and the failing tests and all the rest"), None, "a command");
        assert_eq!(words("go on"), None, "too short");
        assert!(words(&"word ".repeat(900)).is_none(), "too long");
        assert!(words("Проверь всё перед коммитом и не пушь в main сам, только через PR").is_some(), "any language");
    }

    /// Three other tasks on two days: offered, with how many and since
    /// when; the same said again in one task counts once; one muted, or in
    /// the rules already, is not offered.
    #[test]
    fn a_prompt_said_in_three_other_tasks_on_two_days_is_offered() {
        let (store, dir) = store("offer");
        let p = "/w/repo";
        assert_eq!(store.heard(p, "t1", RULE, 100, ""), None);
        assert_eq!(store.heard(p, "t1", RULE, 100, ""), None);
        assert_eq!(store.heard(p, "t2", "Please run scripts/check.sh before you commit, and never push to main yourself!", 100, ""), None);
        assert_eq!(store.heard(p, "t3", RULE, 100, ""), None, "two other tasks");
        assert_eq!(store.heard(p, "t9", RULE, 100, ""), None, "three other tasks, one day");
        assert_eq!(store.heard(p, "t4", RULE, 101, ""), Some(Repeat { tasks: 4, since: 100 }));
        assert_eq!(store.heard("/w/other", "t5", RULE, 101, ""), None, "another project's are apart");
        assert_eq!(store.heard(p, "t5", "Explain how the session store keeps its ids when the daemon restarts", 101, ""), None);
        assert_eq!(store.heard(p, "t6", RULE, 102, "# Rules\n- Run scripts/check.sh before you commit, and never push to main yourself.\n"), None, "said in the rules");
        store.mute(p, RULE);
        assert_eq!(store.heard(p, "t7", RULE, 102, ""), None, "muted");
        let kept = std::fs::read_to_string(file(&dir, p, "jsonl")).unwrap();
        assert!(!kept.contains("check") && !kept.contains("push"), "no words kept: {kept}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_ideae_put_in_is_not_yours() {
        let put = vec!["Review the branch x against origin/main. Do not push.".to_string()];
        assert_eq!(own_part("Review the branch x against origin/main. Do not push.", &put), None);
        assert_eq!(own_part("Review the branch x against origin/main. Do not push.\nAnd check the migrations twice.", &put).as_deref(), Some("And check the migrations twice."));
        assert_eq!(own_part("mine", &[]).as_deref(), Some("mine"));
    }
}
