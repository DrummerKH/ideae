//! A task's pull request (GitHub) or merge request (GitLab), as its code
//! host tells of it (crate::integrations): open, draft, merged or closed,
//! and how its checks went. Nothing known, none shown.

use std::path::Path;

use crate::integrations::{IntError, code_host};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checks {
    None,
    Pending,
    Passed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

/// What its reviewers said: nothing yet, approved, or changes asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Review {
    #[default]
    Waiting,
    Approved,
    ChangesRequested,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pr {
    pub number: u64,
    pub url: String,
    pub state: PrState,
    pub checks: Checks,
    /// Review threads nobody resolved yet, and reviews still asking in words.
    pub open_feedback: usize,
    /// Of those, the threads alone: what is left to answer on lines (Air's mark of the request).
    pub open_threads: usize,
    pub review: Review,
    /// What still asks, by id: the open threads and the reviews asking in words, where the host tells (GitHub).
    pub asks: Vec<String>,
    /// Whether it can be merged as it is: `Some(true)` its branch and its base change the same lines, `Some(false)`
    /// they do not, `None` the host has not told (not checked yet).
    pub conflicts: Option<bool>,
    /// The branch it goes into, as the host names it (`production`); empty when not told.
    pub target: String,
    /// The commit its branch is at on the host; empty when not told.
    pub head: String,
    /// The checks (jobs) that failed, by name, when its host tells.
    pub failed: Vec<String>,
}

impl Pr {
    /// How much it asks that it did not `before`, to be told: what asks that was not there, though the count may
    /// stay (one answered meanwhile); where the host tells no ids, how many more.
    pub fn new_asks(&self, before: &Pr) -> Option<usize> {
        let new = self.asks.iter().filter(|id| !before.asks.contains(id)).count();
        Some(new.max(self.open_feedback.saturating_sub(before.open_feedback))).filter(|n| *n > 0)
    }

    /// Whether it conflicts with its base while it is open, as its host says; None closed, or not told.
    pub fn open_conflicts(&self) -> Option<bool> {
        self.conflicts.filter(|_| matches!(self.state, PrState::Open | PrState::Draft))
    }

    pub fn conflicting(&self) -> bool {
        self.open_conflicts() == Some(true)
    }

    /// "PR #67 ✓", "#67 merged" and the like, for the task row.
    pub fn label(&self) -> String {
        match (self.state, self.checks) {
            (PrState::Merged, _) => format!("#{} merged", self.number),
            (PrState::Closed, _) => format!("#{} closed", self.number),
            (PrState::Draft, _) => format!("#{} draft", self.number),
            (PrState::Open, Checks::Passed) => format!("PR #{} ✓", self.number),
            (PrState::Open, Checks::Failed) => format!("PR #{} ✗", self.number),
            (PrState::Open, Checks::Pending) => format!("PR #{} …", self.number),
            (PrState::Open, Checks::None) => format!("PR #{}", self.number),
        }
    }
}

impl PrState {
    pub fn word(self) -> &'static str {
        match self {
            PrState::Open => "open",
            PrState::Draft => "draft",
            PrState::Merged => "merged",
            PrState::Closed => "closed",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        [PrState::Open, PrState::Draft, PrState::Merged, PrState::Closed].into_iter().find(|s| s.word() == word)
    }
}

/// One review thread: where it is and what was said in it. `Eq`: lists of them shared are compared by their place
/// first, not thread by thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Thread {
    /// The host's id of it, what a reply or Resolve names.
    pub id: String,
    pub path: String,
    pub line: Option<u64>,
    /// On the old side of the diff: a line the request removes.
    pub left: bool,
    /// The code moved on since; the comment may not apply any more.
    pub outdated: bool,
    pub can_reply: bool,
    pub can_resolve: bool,
    /// Where it is on the host's page.
    pub url: String,
    pub hunk: String,
    /// (author, text), oldest first.
    pub comments: Vec<(String, String)>,
}

impl Thread {
    /// Its line in the request's last commit, when it is on one there.
    pub fn line_in_head(&self) -> Option<u64> {
        self.line.filter(|_| !self.outdated && !self.left)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feedback {
    pub threads: Vec<Thread>,
    /// (author, text) of the reviews still asking in words: since each
    /// reviewer's last approval or dismissal.
    pub reviews: Vec<(String, String)>,
    /// The request's last commit, which the threads' lines are of.
    pub head: String,
}

impl Feedback {
    pub fn len(&self) -> usize {
        self.threads.len() + self.reviews.len()
    }

    /// One message for the agent, like a local review's.
    pub fn message(&self, pr: &Pr) -> String {
        let mut out = format!("Review feedback on PR #{} ({}) to address:\n", pr.number, pr.url);
        let mut n = 0;
        for (author, body) in &self.reviews {
            n += 1;
            out.push_str(&format!("\n{n}. Review by {author}:\n{}\n", body.trim()));
        }
        for t in &self.threads {
            n += 1;
            let at = match t.line {
                Some(line) => format!("{}:{line}", t.path),
                None => t.path.clone(),
            };
            let outdated = if t.outdated { " (outdated: the code changed since)" } else { "" };
            out.push_str(&format!("\n{n}. {at}{outdated}\n"));
            // The hunk ends at the commented line; its last lines are context enough.
            let hunk: Vec<&str> = t.hunk.lines().collect();
            let tail = &hunk[hunk.len().saturating_sub(6)..];
            if !tail.is_empty() {
                out.push_str(&format!("```diff\n{}\n```\n", tail.join("\n")));
            }
            for (author, body) in &t.comments {
                out.push_str(&format!("{author}: {}\n", body.trim()));
            }
        }
        out.push_str("\nResolve each point in the code, or tell me why not.\n");
        out
    }
}

/// The most of a failed CI log sent on: its end, where the error is.
const LOG_LINES: usize = 120;
const LOG_BYTES: usize = 12 * 1024;

/// What an agent reads of a CI log: its errors, each once, and its end.
pub fn log_digest(log: &str) -> String {
    crate::digest::within(crate::digest::for_agent(&crate::project_config::plain(log.as_bytes()), LOG_LINES), LOG_BYTES)
}

/// The request of each of `branches`, in their order, asked at once. None
/// when the host did not answer: then nothing is known. Off the UI thread.
pub fn lookup_all(root: &Path, branches: &[String]) -> Option<Vec<Option<Pr>>> {
    code_host(root).and_then(|host| host.prs_for_branches(root, branches)).ok()
}

/// The request whose head is `branch`. Off the UI thread.
pub fn lookup(root: &Path, branch: &str) -> Option<Pr> {
    if branch.is_empty() || branch.starts_with('(') {
        return None;
    }
    lookup_all(root, &[branch.to_string()]).and_then(|mut all| all.pop().flatten())
}

/// A request by its number as it is now, with the branch it is of: an
/// archived task's, which has no branch here any more. Off the UI thread.
pub fn by_number(root: &Path, number: u64) -> Option<(Pr, String)> {
    code_host(root).and_then(|host| host.pr(root, number)).ok()
}

/// Its unresolved review threads, and the reviews still asking in words. Off the UI thread.
pub fn feedback(root: &Path, pr: &Pr) -> Option<Feedback> {
    code_host(root).and_then(|host| host.feedback(root, pr)).ok()
}

/// Answers thread `thread` of the request with `text`. Off the UI thread.
pub fn reply(root: &Path, pr: &Pr, thread: &str, text: &str) -> Result<(), String> {
    code_host(root).and_then(|host| host.reply(root, pr, thread, text)).map_err(|e: IntError| e.to_string())
}

/// Marks thread `thread` of the request resolved. Off the UI thread.
pub fn resolve(root: &Path, pr: &Pr, thread: &str) -> Result<(), String> {
    code_host(root).and_then(|host| host.resolve(root, pr, thread)).map_err(|e: IntError| e.to_string())
}

/// The latest failed CI run of `branch`: its address and its log's end.
pub fn failed_log(root: &Path, branch: &str) -> Result<(String, String), String> {
    code_host(root).and_then(|host| host.failed_ci_log(root, branch)).map_err(|e: IntError| e.to_string())
}

/// A note of a review to post: on `start..=line` of a file's new side.
#[derive(Clone, Debug, PartialEq)]
pub struct ToPost {
    pub path: String,
    pub start: Option<usize>,
    pub line: usize,
    pub text: String,
    /// On lines the request removes: on its old side when they are there
    /// as the note has them, else told in the review's text.
    pub removed: bool,
    /// The lines it is about, as Changes showed them.
    pub code: String,
}

/// A file of a unified diff as a review sees it.
#[derive(Default)]
struct DiffFile {
    /// Its name before, when it was renamed.
    old_path: Option<String>,
    /// The new-side lines of its hunks, context included.
    ranges: Vec<(usize, usize)>,
    /// A line the request left as it was: its number on the old side.
    unchanged: std::collections::HashMap<usize, usize>,
}

/// A file of a unified diff by its old name: the old-side lines of its
/// hunks, where a note on removed lines can go, and its new name (none
/// when it was deleted).
#[derive(Default)]
struct OldSide {
    new_path: Option<String>,
    ranges: Vec<(usize, usize)>,
}

/// Each file of a unified diff by its new name. A header is read only
/// between hunks: an added line "++ x" is "+++ x" in the diff. A name with
/// a space ends with a tab there.
fn diff_files(diff: &str) -> (std::collections::HashMap<String, DiffFile>, std::collections::HashMap<String, OldSide>) {
    let mut found: std::collections::HashMap<String, DiffFile> = std::collections::HashMap::new();
    let mut olds: std::collections::HashMap<String, OldSide> = std::collections::HashMap::new();
    let (mut old_path, mut file): (Option<String>, Option<String>) = (None, None);
    // Lines of the hunk still to come, of each side, and the next number of each.
    let (mut old_left, mut new_left, mut old_at, mut new_at) = (0usize, 0usize, 0usize, 0usize);
    let side = |range: &str| -> (usize, usize) {
        match range.split_once(',') {
            Some((from, count)) => (from.parse().unwrap_or(0), count.parse().unwrap_or(0)),
            None => (range.parse().unwrap_or(0), 1),
        }
    };
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            (old_path, file, old_left, new_left) = (None, None, 0, 0);
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            // "-a,b +c,d @@": the old side from a, b lines; the new from c, d (1 when not said).
            let mut parts = hunk.split_whitespace();
            let (Some(old), Some(new)) = (parts.next().and_then(|p| p.strip_prefix('-')), parts.next().and_then(|p| p.strip_prefix('+'))) else { continue };
            ((old_at, old_left), (new_at, new_left)) = (side(old), side(new));
            if let (Some(old), true) = (&old_path, old_at > 0 && old_left > 0) {
                let entry = olds.entry(old.clone()).or_default();
                entry.new_path = file.clone();
                entry.ranges.push((old_at, old_at + old_left - 1));
            }
            if let (Some(file), true) = (&file, new_at > 0 && new_left > 0) {
                let entry = found.entry(file.clone()).or_default();
                entry.old_path = old_path.clone().filter(|o| o != file);
                entry.ranges.push((new_at, new_at + new_left - 1));
            }
        } else if old_left > 0 || new_left > 0 {
            match line.as_bytes().first() {
                Some(b' ') | None => {
                    if let Some(file) = &file {
                        found.entry(file.clone()).or_default().unchanged.insert(new_at, old_at);
                    }
                    (old_left, new_left, old_at, new_at) = (old_left.saturating_sub(1), new_left.saturating_sub(1), old_at + 1, new_at + 1);
                }
                Some(b'-') => (old_left, old_at) = (old_left.saturating_sub(1), old_at + 1),
                Some(b'+') => (new_left, new_at) = (new_left.saturating_sub(1), new_at + 1),
                _ => {}
            }
        } else if let Some(path) = line.strip_prefix("--- ") {
            old_path = path.trim_end_matches('\t').strip_prefix("a/").map(str::to_string);
        } else if let Some(path) = line.strip_prefix("+++ ") {
            file = path.trim_end_matches('\t').strip_prefix("b/").map(str::to_string);
        }
    }
    (found, olds)
}

/// The new-side lines of each file of a unified diff that a review can
/// comment on: those of its hunks, context included.
#[cfg(test)]
pub fn commentable(diff: &str) -> std::collections::HashMap<String, Vec<(usize, usize)>> {
    diff_files(diff).0.into_iter().filter(|(_, f)| !f.ranges.is_empty()).map(|(path, f)| (path, f.ranges)).collect()
}

/// The notes that lie on lines of the diff, to go on them, and the text of
/// the review with the others told in it, where they are.
/// `old_line` reads a line of a file before the request (its old name,
/// counted from 1): a note on removed lines goes on them only when that
/// line is its own, as Changes may have numbered them from another base.
pub fn place_notes(notes: &[ToPost], diff: &str, body: &str, old_line: impl Fn(&str, usize) -> Option<String>) -> (Vec<crate::integrations::ReviewComment>, String) {
    let (files, olds) = diff_files(diff);
    let mut on_lines = Vec::new();
    let mut elsewhere = Vec::new();
    for (ix, note) in notes.iter().enumerate() {
        // On removed lines, one line: where a selection began may be of the other side.
        let start = note.start.filter(|s| *s < note.line && !note.removed);
        let within = |ranges: &[(usize, usize)]| ranges.iter().any(|(a, b)| (*a..=*b).contains(&note.line) && start.is_none_or(|s| (*a..=*b).contains(&s)));
        let file = files.get(&note.path).filter(|_| !note.removed);
        let fits = file.is_some_and(|f| within(&f.ranges));
        // On removed lines: of the old side, by the file's old name or its new one.
        let old = note.removed.then(|| olds.get(&note.path).map(|o| (note.path.clone(), o)).or_else(|| olds.iter().find(|(_, o)| o.new_path.as_deref() == Some(note.path.as_str())).map(|(k, o)| (k.clone(), o)))).flatten().filter(|(_, o)| within(&o.ranges)).filter(|(old_path, _)| {
            let own = note.code.lines().last().map(str::trim).filter(|l| !l.is_empty());
            own.is_some_and(|own| old_line(old_path, note.line).is_some_and(|there| there.trim() == own))
        });
        if let Some((old_path, side)) = old {
            on_lines.push(crate::integrations::ReviewComment {
                note: ix,
                path: side.new_path.clone().unwrap_or_else(|| old_path.clone()),
                old_path,
                start,
                line: note.line,
                old_line: None,
                left: true,
                body: note.text.clone(),
            });
        } else if let (true, Some(file)) = (fits, file) {
            on_lines.push(crate::integrations::ReviewComment {
                note: ix,
                path: note.path.clone(),
                old_path: file.old_path.clone().unwrap_or_else(|| note.path.clone()),
                start,
                line: note.line,
                old_line: file.unchanged.get(&note.line).copied(),
                left: false,
                body: note.text.clone(),
            });
        } else {
            let at = match start {
                _ if note.removed => format!("{}, removed line {}", note.path, note.line),
                Some(start) => format!("{}:{start}-{}", note.path, note.line),
                None => format!("{}:{}", note.path, note.line),
            };
            elsewhere.push(format!("- **{at}**: {}", note.text.trim().replace('\n', "\n  ")));
        }
    }
    let mut text = body.trim().to_string();
    if !elsewhere.is_empty() {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str("On lines outside the diff:\n");
        text.push_str(&elsewhere.join("\n"));
    }
    (on_lines, text)
}

/// A review of the request posted: `notes` on their lines of its head (the
/// commits fetched when not here), those not in its diff told in its text.
/// Its address, and how many went on lines. Off the UI thread.
pub fn post_review(root: &Path, pr: &Pr, event: crate::integrations::ReviewEvent, body: &str, notes: &[ToPost]) -> Result<(String, usize), NotPosted> {
    let host = code_host(root).map_err(|e| e.to_string())?;
    let refs = host.review_refs(root, pr).map_err(|e| e.to_string())?;
    let have = |sha: &str| crate::git::git_said(root, &["cat-file", "-e", &format!("{sha}^{{commit}}")]).is_ok();
    for sha in [&refs.head, &refs.start, &refs.base] {
        if !sha.is_empty() && !have(sha) {
            let _ = crate::git::git_said(root, &["fetch", "-q", "origin", sha]);
        }
    }
    if !have(&refs.head) {
        return Err("the request's last commit is not here, and fetching it did not bring it".into());
    }
    // The notes' lines are the worktree's: posted on another commit, they would be off.
    let here = crate::git::git_said(root, &["rev-parse", "HEAD"])?;
    if here.trim() != refs.head {
        let newer = crate::git::git_said(root, &["merge-base", "--is-ancestor", here.trim(), &refs.head]).is_ok();
        return Err(if newer {
            "the request has new commits since this review: Review again brings them in, then post".into()
        } else {
            "this worktree is not at the request's last commit: its lines would be off there".into()
        });
    }
    // Changes numbers its lines by the files as they are, uncommitted edits included.
    if !notes.is_empty() {
        let edited = crate::git::git_said(root, &["-c", "core.quotePath=false", "diff", "--name-only", "HEAD"])?;
        if let Some(path) = edited.lines().find(|f| notes.iter().any(|n| n.path == *f)) {
            return Err(format!("{path} has uncommitted changes: the lines of its comments would be off on the request").into());
        }
    }
    // GitHub's diff of a request is from where it left its base.
    let base = if refs.base.is_empty() { crate::git::git_said(root, &["merge-base", &refs.start, &refs.head])? } else { refs.base.clone() };
    let diff = request_diff(root, base.trim(), &refs.head)?;
    let old_line = |path: &str, line: usize| -> Option<String> {
        let text = crate::git::git_said(root, &["show", &format!("{}:{path}", base.trim())]).ok()?;
        text.lines().nth(line.checked_sub(1)?).map(str::to_string)
    };
    let (comments, text) = place_notes(notes, &diff, body, old_line);
    let url = host.post_review(root, pr, &refs, event, &text, &comments).map_err(|failed| NotPosted {
        // Posting again would put the text on twice: only the verdict is left to give, on the request.
        why: if failed.text_posted { format!("its comments and text were posted, only the approval failed ({}): approve it on the request itself", failed.error) } else { failed.error.to_string() },
        // Those that went on before it failed: to leave Changes, or a retry posts them again.
        posted: comments.iter().take(failed.comments_posted).map(|c| c.note).collect(),
    })?;
    Ok((url, comments.len()))
}

/// A review that failed: why, and which of its notes (by their place in
/// what was asked) were posted all the same.
#[derive(Debug, Default)]
pub struct NotPosted {
    pub why: String,
    pub posted: Vec<usize>,
}

impl From<String> for NotPosted {
    fn from(why: String) -> Self {
        Self { why, posted: Vec::new() }
    }
}

impl From<&str> for NotPosted {
    fn from(why: &str) -> Self {
        why.to_string().into()
    }
}

/// The request's diff as its host numbers it, whatever the user's git is
/// set to show (`diff.noprefix`, a textconv driver): the notes' paths and
/// lines are read from it.
fn request_diff(root: &Path, base: &str, head: &str) -> Result<String, String> {
    let mut args = vec!["-c", "core.quotePath=false", "diff"];
    args.extend_from_slice(crate::git::DIFF_ARGS);
    args.extend([base, head]);
    crate::git::git_said(root, &args)
}

#[cfg(test)]
mod review_tests {
    use super::*;

    const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -10,7 +10,8 @@ fn f() {\n ctx\n+new\n@@ -40 +41 @@\n-old\n+new\ndiff --git a/gone.rs b/gone.rs\n--- a/gone.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-x\n-y\n";

    /// A note on removed lines goes on them, on the old side: of a file
    /// that stays, and of one deleted; one outside the hunks into the text.
    #[test]
    fn a_note_on_removed_lines_goes_on_the_old_side() {
        let removed = |path: &str, line: usize, code: &str| ToPost { path: path.into(), start: Some(1), line, text: "t".into(), removed: true, code: code.into() };
        let old = |path: &str, line: usize| match (path, line) {
            ("src/a.rs", 40) => Some("old".to_string()),
            ("src/a.rs", 41) => Some("other".to_string()),
            ("gone.rs", 2) => Some("y".to_string()),
            _ => None,
        };
        let notes = [removed("src/a.rs", 40, "old"), removed("gone.rs", 2, "x\ny"), removed("src/a.rs", 90, "z"), removed("src/a.rs", 41, "old")];
        let (on_lines, text) = place_notes(&notes, DIFF, "", old);
        let got: Vec<_> = on_lines.iter().map(|c| (c.path.as_str(), c.old_path.as_str(), c.start, c.line, c.left)).collect();
        assert_eq!(got, [("src/a.rs", "src/a.rs", None, 40, true), ("gone.rs", "gone.rs", None, 2, true)], "one line each, on its own text");
        assert!(text.contains("src/a.rs, removed line 41"), "another line there than the note's: in the text\n{text}");
        assert!(text.contains("src/a.rs, removed line 90"), "{text}");
    }

    /// A user's git set to show diffs without a/ b/ and through a textconv
    /// driver: the request's diff is read as the host numbers it, and a
    /// note still lands on its line.
    #[test]
    fn a_note_lands_on_its_line_whatever_git_is_set_to_show() {
        let dir = crate::testing::fresh("review-noprefix");
        let git = |args: &[&str]| crate::git::git_said(&dir, args).unwrap();
        git(&["init", "-q"]);
        for (k, v) in [("user.name", "t"), ("user.email", "t@example.com"), ("diff.noprefix", "true"), ("diff.upper.textconv", "tr a-z A-Z")] {
            git(&["config", k, v]);
        }
        std::fs::write(dir.join(".gitattributes"), "*.rs diff=upper\n").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "one\ntwo\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "base"]);
        let base = git(&["rev-parse", "HEAD"]);
        std::fs::write(dir.join("src/a.rs"), "one\ntwo\nthree\n").unwrap();
        git(&["commit", "-qam", "head"]);
        let head = git(&["rev-parse", "HEAD"]);
        let diff = request_diff(&dir, base.trim(), head.trim()).unwrap();
        assert!(diff.contains("+++ b/src/a.rs") && diff.contains("+three"), "{diff}");
        let note = ToPost { path: "src/a.rs".into(), start: None, line: 3, text: "t".into(), removed: false, code: String::new() };
        let (on_lines, text) = place_notes(&[note], &diff, "", |_, _| None);
        assert_eq!(on_lines.iter().map(|c| (c.path.as_str(), c.line, c.note)).collect::<Vec<_>>(), [("src/a.rs", 3, 0)], "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_lines_a_review_can_comment_on_are_those_of_the_diff() {
        let lines = commentable(DIFF);
        assert_eq!(lines.get("src/a.rs"), Some(&vec![(10, 17), (41, 41)]));
        assert!(!lines.contains_key("gone.rs"));
    }

    /// A name with a space (a tab after it in the header), an added line
    /// that reads as a header, a renamed file: each on its lines, a line
    /// left as it was with its old number too.
    #[test]
    fn a_diff_s_headers_are_read_between_hunks_only() {
        let diff = "diff --git a/my file.rs b/my file.rs\n--- a/my file.rs\t\n+++ b/my file.rs\t\n@@ -1,2 +1,3 @@\n keep\n+++ counter\n tail\n@@ -20,1 +21,1 @@\n-a\n+b\ndiff --git a/old.rs b/new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -5,2 +5,2 @@\n same\n-x\n+y\n";
        let lines = commentable(diff);
        assert_eq!(lines.get("my file.rs"), Some(&vec![(1, 3), (21, 21)]), "{lines:?}");
        assert_eq!(lines.get("new.rs"), Some(&vec![(5, 6)]), "{lines:?}");
        let note = |path: &str, line: usize| ToPost { path: path.into(), start: None, line, text: "t".into(), removed: false, code: String::new() };
        let (on_lines, _) = place_notes(&[note("my file.rs", 3), note("my file.rs", 2), note("new.rs", 5), note("new.rs", 6)], diff, "", |_, _| None);
        let got: Vec<_> = on_lines.iter().map(|c| (c.old_path.as_str(), c.line, c.old_line)).collect();
        assert_eq!(got, [("my file.rs", 3, Some(2)), ("my file.rs", 2, None), ("old.rs", 5, Some(5)), ("old.rs", 6, None)]);
    }

    #[test]
    fn a_note_off_the_diff_goes_into_the_review_s_text() {
        let note = |path: &str, start: Option<usize>, line: usize| ToPost { path: path.into(), start, line, text: format!("about {line}"), removed: false, code: String::new() };
        let notes = [note("src/a.rs", None, 12), note("src/a.rs", Some(15), 17), note("src/a.rs", Some(16), 41), note("src/a.rs", None, 30), note("src/b.rs", None, 1)];
        let (on_lines, text) = place_notes(&notes, DIFF, "Looks close.", |_, _| None);
        assert_eq!(on_lines.iter().map(|c| (c.start, c.line)).collect::<Vec<_>>(), [(None, 12), (Some(15), 17)]);
        assert!(text.starts_with("Looks close.\n\nOn lines outside the diff:\n"), "{text}");
        assert!(text.contains("**src/a.rs:16-41**: about 41") && text.contains("**src/a.rs:30**") && text.contains("**src/b.rs:1**"), "{text}");
        let (_, text) = place_notes(&notes[..1], DIFF, "  ", |_, _| None);
        assert_eq!(text, "");
        let removed = ToPost { removed: true, ..note("src/a.rs", None, 30) };
        let (on_lines, text) = place_notes(&[removed], DIFF, "", |_, _| None);
        assert!(on_lines.is_empty() && text.contains("**src/a.rs, removed line 30**"), "{text}");
    }

    #[test]
    fn github_is_sent_its_review_whole() {
        use crate::integrations::{ReviewComment, ReviewEvent, ReviewRefs};
        let refs = ReviewRefs { head: "abc".into(), ..Default::default() };
        let comments = [
            ReviewComment { path: "a.rs".into(), start: Some(3), line: 5, body: "x".into(), ..Default::default() },
            ReviewComment { path: "a.rs".into(), start: None, line: 9, body: "y".into(), ..Default::default() },
        ];
        let v = crate::integrations::github::review_body(&refs, ReviewEvent::RequestChanges, "text", &comments);
        assert_eq!((v["commit_id"].as_str(), v["event"].as_str(), v["body"].as_str()), (Some("abc"), Some("REQUEST_CHANGES"), Some("text")));
        assert_eq!(v["comments"][0], serde_json::json!({ "path": "a.rs", "line": 5, "side": "RIGHT", "start_line": 3, "start_side": "RIGHT", "body": "x" }));
        assert!(v["comments"][1].get("start_line").is_none());
        let v = crate::integrations::github::review_body(&refs, ReviewEvent::RequestChanges, " ", &comments);
        assert_eq!(v["body"].as_str(), Some("Changes requested."), "GitHub takes no request for changes without a text");
    }
}
