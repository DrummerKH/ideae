//! What you tell agents again and again across a project's tasks: offered,
//! once you have said it in three other tasks on two days, to keep as a
//! rule, a skill or a snippet, chosen by its shape without a model. No text
//! of a prompt is kept: only hashes of its runs of three words, with the
//! task and the day, by project; the text offered is the prompt just sent
//! (or, in a chat, being written). A task's variants and its questions are
//! one task. Read and written off the UI thread.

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

    /// A prompt you sent in `task` of `project` (its variants' and
    /// questions' key, one for them all), kept; said before in enough
    /// other tasks, how often and since when. Not when you said not to
    /// offer it, nor when one of `known` (the task's CLAUDE.md, AGENTS.md,
    /// a snippet, a skill) has nearly all of it already.
    pub fn heard(&self, project: &str, task: &str, text: &str, today: u32, known: &[String]) -> Option<Repeat> {
        self.look(project, task, text, today, known, true)
    }

    /// As `heard`, of a prompt still being written: nothing kept.
    pub fn would_offer(&self, project: &str, task: &str, text: &str, today: u32, known: &[String]) -> Option<Repeat> {
        self.look(project, task, text, today, known, false)
    }

    fn look(&self, project: &str, task: &str, text: &str, today: u32, known: &[String], keep: bool) -> Option<Repeat> {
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
        if keep && !heard.iter().any(|h| h.t == me && alike(&runs, &h.s) >= 0.9) {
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
        if known.iter().any(|doc| contains(doc, &runs)) {
            return None;
        }
        Some(Repeat { tasks: tasks.len(), since })
    }

    /// Prompts of sessions of before (`said`: the task, the text, the day),
    /// kept as [`Store::heard`] keeps them, the hashes of their runs alone,
    /// nothing offered; once for a project, however often asked. How many
    /// were kept.
    pub fn backfill(&self, project: &str, said: &[(String, String, u32)]) -> usize {
        let marker = file(&self.dir, project, "backfilled");
        if marker.exists() {
            return 0;
        }
        let path = file(&self.dir, project, "jsonl");
        let mut heard: Vec<Heard> = read(&path);
        let before = heard.len();
        let mut of_task: std::collections::HashMap<u64, Vec<usize>> = std::collections::HashMap::new();
        for (n, h) in heard.iter().enumerate() {
            of_task.entry(h.t).or_default().push(n);
        }
        for (task, text, day) in said {
            let Some(words) = words(text) else { continue };
            let runs = runs(&words);
            if runs.len() < 3 {
                continue;
            }
            let me = hash(task.as_bytes());
            let mine = of_task.entry(me).or_default();
            // The same said again in a task is said once, as heard() has it.
            if mine.iter().any(|&n| alike(&runs, &heard[n].s) >= 0.9) {
                continue;
            }
            mine.push(heard.len());
            heard.push(Heard { t: me, d: *day, s: runs });
        }
        let added = heard.len() - before;
        heard.sort_by_key(|h| h.d);
        if heard.len() > KEPT {
            heard.drain(..heard.len() - KEPT);
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let text: String = heard.iter().filter_map(|h| serde_json::to_string(h).ok()).map(|l| l + "\n").collect();
        let tmp = path.with_extension("jsonl.tmp");
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
            let _ = std::fs::write(&marker, "");
        }
        added
    }

    /// Prompts of before were given for `project` already.
    pub fn backfilled(&self, project: &str) -> bool {
        file(&self.dir, project, "backfilled").exists()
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

/// How a prompt ideae sends by itself begins.
pub const SENT_BY_IDEAE: &str = "[Sent by ideae, not typed";

/// Whether `doc` (a rules file, a snippet, a skill) has nearly all of the
/// prompt whose runs are `runs`: what is kept already is not offered.
fn contains(doc: &str, runs: &[u64]) -> bool {
    !doc.trim().is_empty() && within(runs, &self::runs(&plain_words(doc))) >= IN_RULES
}

/// How a prompt said again is best kept, by its shape alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// No part that changes, and it reads as a standing instruction: a
    /// line of the agent's rules.
    Rule,
    /// A procedure, steps or long: a skill the agent reads when it applies.
    Skill,
    /// Anything else: a snippet, its changing parts `$1`…`$n`.
    Template,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Rule => "rule",
            Kind::Skill => "skill",
            Kind::Template => "snippet",
        }
    }
}

/// A procedure has this many words, steps or not.
const SKILL_WORDS: usize = 60;

/// Words that make an instruction a standing one, in a few languages.
const STANDING: &[&str] = &[
    "always", "never", "don't", "dont", "do not", "before", "after", "every", "each", "whenever", "prefer", "avoid", "must", "should", "make sure", "no ",
    "всегда", "никогда", "не ", "перед", "после", "кажд", "используй", "избегай", "нельзя", "обязательно", "должен",
    "immer", "nie ", "niemals", "vor ", "nach ", "jede", "toujours", "jamais", "avant", "après", "chaque", "siempre", "nunca", "antes", "después", "cada",
];

/// Its lines that are steps: `- `, `* `, `• `, `1.`, `2)`.
fn steps(text: &str) -> usize {
    text.lines()
        .map(str::trim_start)
        .filter(|l| {
            l.starts_with("- ") || l.starts_with("* ") || l.starts_with("• ") || {
                let digits = l.chars().take_while(char::is_ascii_digit).count();
                digits > 0 && matches!(l.chars().nth(digits), Some('.' | ')')) && l.chars().nth(digits + 1).is_none_or(char::is_whitespace)
            }
        })
        .count()
}

/// The kind a prompt is kept as: a procedure is a skill; one that changes
/// nothing from task to task and reads as standing, a rule; else a snippet.
pub fn kind_of(text: &str) -> Kind {
    let text = text.trim();
    if steps(text) >= 2 || text.split_whitespace().count() >= SKILL_WORDS {
        return Kind::Skill;
    }
    let lower = format!(" {} ", text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" "));
    let standing = STANDING.iter().any(|w| lower.contains(&format!(" {w}")));
    if standing && !template_of(text).contains('$') { Kind::Rule } else { Kind::Template }
}

/// Whether a word of a prompt is a part that changes from task to task: an
/// address, a path, `#12`, a number.
fn changes(word: &str) -> bool {
    word.contains("://")
        || word.contains('/')
        || word.contains('\\')
        || (word.starts_with('#') && word.chars().nth(1).is_some_and(char::is_alphanumeric))
        || (word.chars().any(|c| c.is_ascii_digit()) && word.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ':' | '-')))
}

/// The prompt with what changes from task to task (code, addresses, paths,
/// numbers, `#12`) made `$1`…`$n`, the same part the same number.
pub fn template_of(text: &str) -> String {
    let mut out = String::new();
    let mut parts: Vec<String> = Vec::new();
    let mut var = |part: &str, out: &mut String| {
        let n = parts.iter().position(|p| p == part).unwrap_or_else(|| {
            parts.push(part.to_string());
            parts.len() - 1
        });
        out.push_str(&format!("${}", n + 1));
    };
    for (n, block) in text.split("```").enumerate() {
        if n % 2 == 1 {
            var(block, &mut out);
            continue;
        }
        for (k, piece) in block.split('`').enumerate() {
            if k % 2 == 1 {
                var(piece, &mut out);
                continue;
            }
            for chunk in piece.split_inclusive(char::is_whitespace) {
                let token = chunk.trim_end_matches(char::is_whitespace);
                let space = chunk.strip_prefix(token).unwrap_or_default();
                let opened = token.trim_start_matches(['(', '[', '"', '\'', '«']);
                let lead = token.strip_suffix(opened).unwrap_or_default();
                let core = opened.trim_end_matches(['.', ',', ':', ';', '!', '?', ')', ']', '"', '\'', '»']);
                let tail = opened.strip_prefix(core).unwrap_or_default();
                if !core.is_empty() && changes(core) {
                    out.push_str(lead);
                    var(core, &mut out);
                    out.push_str(tail);
                } else {
                    out.push_str(token);
                }
                out.push_str(space);
            }
        }
    }
    out
}

/// `$` and the number after it, read off `chars`: none for a `$` alone.
fn number_after(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut n = String::new();
    while let Some(d) = chars.peek().copied().filter(char::is_ascii_digit) {
        n.push(d);
        chars.next();
    }
    n
}

/// The numbers of a snippet's `$1`…`$n`, each once, in order.
pub fn placeholders(text: &str) -> Vec<u32> {
    let mut found: Vec<u32> = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$'
            && let Ok(n) = number_after(&mut chars).parse::<u32>()
            && n > 0
            && !found.contains(&n)
        {
            found.push(n);
        }
    }
    found.sort_unstable();
    found
}

/// A snippet with each `$k` given a value put in; one not given (empty) is
/// left to fill.
pub fn fill(text: &str, values: &[(u32, String)]) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        let n = number_after(&mut chars);
        match n.parse::<u32>().ok().and_then(|n| values.iter().find(|(k, v)| *k == n && !v.is_empty())) {
            Some((_, v)) => out.push_str(v),
            None => {
                out.push('$');
                out.push_str(&n);
            }
        }
    }
    out
}

/// Small words a name is better without.
const FILLER: &[&str] = &["the", "a", "an", "and", "or", "to", "of", "in", "on", "for", "it", "is", "this", "that", "with", "please", "you", "your", "me", "my", "и", "в", "на", "с", "по", "для", "это", "что", "пожалуйста"];

fn latin(c: char) -> &'static str {
    const RU: [(char, &str); 33] = [
        ('а', "a"), ('б', "b"), ('в', "v"), ('г', "g"), ('д', "d"), ('е', "e"), ('ё', "e"), ('ж', "zh"), ('з', "z"), ('и', "i"), ('й', "y"),
        ('к', "k"), ('л', "l"), ('м', "m"), ('н', "n"), ('о', "o"), ('п', "p"), ('р', "r"), ('с', "s"), ('т', "t"), ('у', "u"), ('ф', "f"),
        ('х', "h"), ('ц', "ts"), ('ч', "ch"), ('ш', "sh"), ('щ', "sch"), ('ъ', ""), ('ы', "y"), ('ь', ""), ('э', "e"), ('ю', "yu"), ('я', "ya"),
    ];
    RU.iter().find(|(r, _)| *r == c).map_or("", |(_, l)| l)
}

/// A name for a prompt kept as a skill or a snippet: its first words of
/// weight in lowercase Latin letters, digits and dashes, as Claude Code
/// names skills; Cyrillic written in Latin, other scripts left out.
pub fn name_of(text: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for word in plain_words(text) {
        if FILLER.contains(&word.as_str()) {
            continue;
        }
        let ascii: String = word.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_string() } else { latin(c).to_string() }).collect();
        if !ascii.is_empty() {
            words.push(ascii);
        }
        if words.len() == 4 {
            break;
        }
    }
    let name: String = words.join("-").chars().take(48).collect();
    let name = name.trim_end_matches('-');
    if name.is_empty() { "repeated-instructions".into() } else { name.to_string() }
}

/// A skill's file of `text`: its name and when it applies up front, as
/// Claude Code reads them, the steps after.
pub fn skill_md(name: &str, text: &str) -> String {
    let mut lines = text.trim().lines().map(|l| l.trim().trim_start_matches(['-', '*', '•', ' '])).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default();
    let mut sentence = first.split_inclusive(['.', '!', '?']).next().unwrap_or(first).trim().to_string();
    // "Release it:" says what, its first step how.
    if sentence.ends_with(':')
        && let Some(step) = lines.next()
    {
        let step = step.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ')' | ' '));
        sentence = format!("{sentence} {step}");
    }
    let mut about: String = sentence.chars().take(200).collect();
    if about.chars().count() < sentence.chars().count() {
        about.push('…');
    }
    let about = about.replace('\\', "\\\\").replace('"', "\\\"");
    format!("---\nname: {name}\ndescription: \"{about}\"\n---\n\n{}\n", text.trim())
}

/// The part of a prompt sent that you wrote: what ideae put in the agent's
/// input before (a review asked, a failed check told) taken out of it.
pub fn own_part(sent: &str, put: &[String]) -> Option<String> {
    let sent = sent.trim();
    // Marked so wherever it was sent from: not typed, whatever the window noted.
    if sent.starts_with(SENT_BY_IDEAE) {
        return None;
    }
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
        assert_eq!(store.heard(p, "t1", RULE, 100, &[]), None);
        assert_eq!(store.heard(p, "t1", RULE, 100, &[]), None);
        assert_eq!(store.heard(p, "t2", "Please run scripts/check.sh before you commit, and never push to main yourself!", 100, &[]), None);
        assert_eq!(store.heard(p, "t3", RULE, 100, &[]), None, "two other tasks");
        assert_eq!(store.heard(p, "t9", RULE, 100, &[]), None, "three other tasks, one day");
        assert_eq!(store.heard(p, "t4", RULE, 101, &[]), Some(Repeat { tasks: 4, since: 100 }));
        assert_eq!(store.heard("/w/other", "t5", RULE, 101, &[]), None, "another project's are apart");
        assert_eq!(store.heard(p, "t5", "Explain how the session store keeps its ids when the daemon restarts", 101, &[]), None);
        assert_eq!(store.heard(p, "t6", RULE, 102, &["# Rules\n- Run scripts/check.sh before you commit, and never push to main yourself.\n".into()]), None, "said in the rules");
        store.mute(p, RULE);
        assert_eq!(store.heard(p, "t7", RULE, 102, &[]), None, "muted");
        let kept = std::fs::read_to_string(file(&dir, p, "jsonl")).unwrap();
        assert!(!kept.contains("check") && !kept.contains("push"), "no words kept: {kept}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Kept already as a snippet or a skill (its `$1` where the prompt has
    /// its own path): not offered. Being written, it is offered as sent
    /// would be, and nothing of it is kept.
    #[test]
    fn what_a_snippet_or_a_skill_holds_is_not_offered() {
        let (store, dir) = store("known");
        let p = "/w/repo";
        let said = "Read the failing test in src/a_test.rs and fix the code it tests, not the test itself";
        for (t, d) in [("t1", 100), ("t2", 100), ("t3", 101)] {
            assert_eq!(store.heard(p, t, said, d, &[]), None);
        }
        let lines = || std::fs::read_to_string(file(&dir, p, "jsonl")).unwrap().lines().count();
        let before = lines();
        assert_eq!(store.would_offer(p, "t4", said, 101, &[]), Some(Repeat { tasks: 3, since: 100 }));
        assert_eq!(lines(), before, "a draft is not kept");
        let snippet = template_of(said);
        assert_eq!(snippet, "Read the failing test in $1 and fix the code it tests, not the test itself");
        assert_eq!(store.would_offer(p, "t4", said, 101, &[snippet]), None, "a snippet has it");
        let skill = skill_md("fix-failing-test", &format!("1. Run the tests.\n2. {said}.\n3. Run them again."));
        assert_eq!(store.would_offer(p, "t4", "Read the failing test in src/b_test.rs and fix the code it tests, not the test itself", 101, &[skill]), None, "a skill has it");
        assert!(store.heard(p, "t4", said, 101, &[]).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn its_shape_says_how_it_is_kept() {
        assert_eq!(kind_of(RULE), Kind::Template, "a path in it");
        assert_eq!(kind_of("Run the check script before you commit, and never push to main yourself."), Kind::Rule);
        assert_eq!(kind_of("Не пушь в main сам и всегда запускай проверку перед коммитом, пожалуйста"), Kind::Rule);
        assert_eq!(kind_of("Explain how the session store keeps its ids when the daemon restarts"), Kind::Template);
        assert_eq!(kind_of("Release it:\n1. Bump the version.\n2. Write the changelog.\n3. Tag and push."), Kind::Skill, "steps");
        assert_eq!(kind_of(&"word ".repeat(61)), Kind::Skill, "long");
        assert_eq!(kind_of("Review PR #42 for the usual things the team checks in every review"), Kind::Template, "#42 changes");
    }

    #[test]
    fn a_template_numbers_what_changes() {
        assert_eq!(template_of("Fix #12 in (src/a.rs), then `cargo test` and https://x.io/a again: #12."), "Fix $1 in ($2), then $3 and $4 again: $1.");
        assert_eq!(template_of("Проверь 3 файла в папке «docs/старое»"), "Проверь $1 файла в папке «$2»");
        assert_eq!(placeholders("Do $2 with $1, then $2; $ alone, $0"), [1, 2]);
        assert_eq!(fill("Do $2 with $1, then $2; costs $", &[(1, "it".into()), (2, String::new())]), "Do $2 with it, then $2; costs $");
        assert_eq!(fill("🎉 $1 é", &[(1, "мир".into())]), "🎉 мир é");
    }

    #[test]
    fn a_name_of_latin_letters_and_dashes() {
        assert_eq!(name_of("Run the tests before you commit anything at all"), "run-tests-before-commit");
        assert_eq!(name_of("Проверь миграции перед релизом"), "prover-migratsii-pered-relizom");
        assert_eq!(name_of("你好世界 🎉"), "repeated-instructions");
        let md = skill_md("x", "  Say \"hi\".  Then go.\n- more");
        assert!(md.starts_with("---\nname: x\ndescription: \"Say \\\"hi\\\".\"\n---\n\nSay"), "{md}");
        let md = skill_md("release", "Release it:\n1. Bump the version.\n2. Tag it.");
        assert!(md.contains("description: \"Release it: Bump the version.\"\n"), "{md}");
    }

    /// Prompts of old sessions given once: they count as said in their
    /// tasks on their days, no word of them kept; a second time, nothing.
    #[test]
    fn prompts_of_before_are_given_once() {
        let (store, dir) = store("backfill");
        let p = "/w/repo";
        let old: Vec<(String, String, u32)> = ["t1", "t2", "t2", "t3"].iter().enumerate().map(|(n, t)| (t.to_string(), RULE.to_string(), 90 + n as u32)).collect();
        assert_eq!(store.backfill(p, &old), 3, "said twice in t2 is once");
        assert!(store.backfilled(p));
        assert_eq!(store.backfill(p, &old), 0, "once");
        assert_eq!(store.heard(p, "t4", RULE, 100, &[]), Some(Repeat { tasks: 3, since: 90 }));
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
        assert_eq!(own_part("[Sent by ideae, not typed: the check failed.]\nfix it all and run the whole suite again now", &[]), None);
    }
}
