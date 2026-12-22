//! The records of a machine's work that its store keeps and the window
//! shows: what an agent started, a task's links, its questions, its agents'
//! sessions, its review notes. One definition, the window's and the store's.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

fn is_zero<T: Default + PartialEq>(n: &T) -> bool {
    *n == T::default()
}

/// One agent a task's agent started (workspace/crew.rs): a question
/// (`main`, `n`), a task (`path`), one proposed (`title`, `prompt`) or declined.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct CrewRecord {
    pub id: u32,
    pub parent: PathBuf,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(skip_serializing_if = "is_zero")]
    pub n: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    /// Started by a question's agent of the task (its tag, `q-3`); none, by the task's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// A proposal's project, another than its asker's (its path); whether it is not linked yet; whether it is a
    /// question to that project's agent (`prompt` the question, `context` asked with its asker's conversation).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<PathBuf>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub link: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub question: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub context: bool,
}

/// A task's link: a ticket, its pull or merge request, or any address
/// (an error's page, a thread). Its data, not a setting: kept with the
/// task and its archive, the integration's id and the address made then.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct TaskLink {
    /// "ticket", "pr" or "url".
    pub what: String,
    /// A ticket's key (`DEV-123`, `group/app#4`, `#4`), a request's `#12`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    /// The tracker's kind (`jira`), and the integration that owns the key.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tracker: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub integration: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// What reading it with your token found, when it was read: its title
    /// and status; `missing` when the tracker has no such ticket.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub status: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

impl TaskLink {
    pub fn is_ticket(&self) -> bool {
        self.what == "ticket"
    }
}

/// A question asked of an agent of its own beside a task's agent.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct QuestionState {
    /// Its number in the task, never taken again: `q-<id>` in its reports.
    pub id: u32,
    /// What it was asked, then the name its agent for quick questions gave it.
    pub title: String,
    /// The profile that answers, and its session, once known.
    pub profile: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Its sessions before that one (its agent cleared, another agent's), the oldest first,
    /// the latest [`SESSIONS_KEPT`]: what Insights reads of it too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<String>,
    /// Unix seconds.
    pub created: u64,
    /// When it was closed; open while 0.
    #[serde(skip_serializing_if = "is_zero")]
    pub closed: u64,
    /// When its last message was, yours or its agent's answer: to the minute.
    #[serde(skip_serializing_if = "is_zero")]
    pub active: u64,
    /// The files its agent wrote, in the task's folder: what it takes along
    /// when it becomes a task of its own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wrote: Vec<String>,
    /// Its agent ended with a pause of its task: it starts again when the
    /// question is opened, not with the task.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub asleep: bool,
    /// Its agent has answered and the answer was not looked at.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    /// Asked by the agent of this task (crew.rs): its answers are that
    /// agent's to read, not yours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_by: Option<PathBuf>,
    /// Its agent's last answer, to read from its row.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub answer: String,
    /// When its tab was last brought up: how recent it is among the tasks.
    #[serde(skip_serializing_if = "is_zero")]
    pub opened: u64,
    /// What it was asked, whole (its title becomes a name): found by a
    /// search, the prompt of the task it may become.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    /// The user's own note on it, as a task's.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub memo: String,
}

/// How many of a task's sessions are kept, the latest: the one it resumes
/// last, those before (another agent's, one its agent cleared) its history.
pub const SESSIONS_KEPT: usize = 32;

/// `id` as the session `sessions` runs now: the last one's, given its id
/// when it had none; after one of another id, a session of its own, those
/// past [`SESSIONS_KEPT`] gone. False when it was so already.
pub fn learn_session(sessions: &mut Vec<AgentSession>, id: &str, now: u64) -> bool {
    let Some(last) = sessions.last_mut() else { return false };
    match last.id.as_deref() {
        Some(known) if known == id => return false,
        None => last.id = Some(id.to_string()),
        Some(_) => {
            let profile = last.profile.clone();
            sessions.push(AgentSession { profile, id: Some(id.to_string()), started: now });
            let over = sessions.len().saturating_sub(SESSIONS_KEPT);
            sessions.drain(..over);
        }
    }
    true
}

/// The same for a question, whose sessions before its own are ids alone.
pub fn learn_question_session(q: &mut QuestionState, id: &str) -> bool {
    if q.session.as_deref() == Some(id) {
        return false;
    }
    set_question_session(q, Some(id.to_string()));
    true
}

/// `session` as the one the question's agent runs now (none: not known
/// yet), the one before kept among those of before.
pub fn set_question_session(q: &mut QuestionState, session: Option<String>) {
    if q.session == session {
        return;
    }
    if let Some(was) = std::mem::replace(&mut q.session, session) {
        q.before.push(was);
        let over = q.before.len().saturating_sub(SESSIONS_KEPT);
        q.before.drain(..over);
    }
}

#[cfg(test)]
#[test]
fn a_session_after_another_is_kept_beside_it() {
    let mut s = vec![AgentSession { profile: "claude".into(), id: None, started: 1 }];
    assert!(learn_session(&mut s, "a", 2));
    assert_eq!((s.len(), s[0].id.as_deref()), (1, Some("a")), "the first id is the session's own");
    assert!(!learn_session(&mut s, "a", 3));
    assert!(learn_session(&mut s, "b", 4), "a /clear");
    assert_eq!(s.iter().map(|x| (x.profile.as_str(), x.id.as_deref().unwrap(), x.started)).collect::<Vec<_>>(), [("claude", "a", 1), ("claude", "b", 4)]);
    for n in 0..40 {
        learn_session(&mut s, &format!("c{n}"), 5);
    }
    assert_eq!(s.len(), SESSIONS_KEPT);
    assert_eq!(s.last().unwrap().id.as_deref(), Some("c39"));
    assert!(!learn_session(&mut Vec::new(), "x", 1), "no session to learn of");

    let mut q = QuestionState::default();
    assert!(learn_question_session(&mut q, "q1") && q.before.is_empty());
    assert!(learn_question_session(&mut q, "q2") && !learn_question_session(&mut q, "q2"));
    assert_eq!((q.session.as_deref(), q.before.as_slice()), (Some("q2"), ["q1".to_string()].as_slice()));
    // Handed to an agent whose session is not known yet.
    set_question_session(&mut q, None);
    assert_eq!((q.session.as_deref(), q.before.len()), (None, 2));
    assert!(learn_question_session(&mut q, "q3") && q.before.len() == 2);
}

/// A session of an agent in a task.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct AgentSession {
    /// The profile it ran.
    pub profile: String,
    /// The agent's own id for it, once known: what is resumed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Unix seconds.
    pub started: u64,
}

/// A review comment on lines of the diff.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct ReviewNote {
    /// "path:12-14".
    pub location: String,
    pub code: String,
    pub language: String,
    pub text: String,
    /// Where it shows in the diff: under this line of the file.
    pub path: String,
    pub modified_side: bool,
    pub line: usize,
    /// Times it went to the agent; 0: not yet. It stays after, until you
    /// are done with it.
    #[serde(skip_serializing_if = "is_zero")]
    pub sent: u32,
    /// After the agent's turn: whether the code it is on is gone or
    /// changed (true), or still there as it was (false), moved to where it
    /// is now. None: not looked at since it was sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
    /// A finding the task's agent reported (`report_findings`), not yours.
    #[serde(skip_serializing_if = "is_zero")]
    pub from_agent: bool,
    /// How much it matters, as the agent judged: blocker, major, minor, nit.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub severity: String,
    /// A finding of the task's reviewer (its agent's name), not yours nor
    /// its agent's.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reviewer: String,
    /// A reviewer's finding you have not kept yet: it goes with no Send
    /// until you keep it (or it went back to the agent by itself).
    #[serde(skip_serializing_if = "is_zero")]
    pub proposed: bool,
    /// Made By commit: the commit its lines are of, "a1b2c3d Its subject".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub commit: String,
}

impl ReviewNote {
    /// The first line it is on, when it is on more than one: from its
    /// location ("path:12-14").
    pub fn start(&self) -> Option<usize> {
        let (_, lines) = self.location.rsplit_once(':')?;
        let (start, _) = lines.split_once('-')?;
        start.parse().ok().filter(|s| *s < self.line)
    }
}

#[cfg(test)]
#[test]
fn a_review_note_is_found_where_its_code_went() {
    let note = ReviewNote { code: "let a = 1;\nlet b = 2;\n".into(), line: 8, sent: 1, ..Default::default() };
    // Moved down by lines written above it; the nearer of two copies.
    assert_eq!(note.find_in("x\nlet a = 1;\nlet b = 2;\ny\nz\nw\nq\nlet a = 1;\nlet b = 2;\n"), Some(9));
    assert_eq!(note.find_in("fn f() {}\n"), None, "changed: not there");
    assert!(!note.open() && ReviewNote { changed: Some(false), ..note.clone() }.open());
}

impl ReviewNote {
    /// To go with the next Send: never sent, or sent and its code is still
    /// as it was after the agent's turn.
    pub fn open(&self) -> bool {
        !self.proposed && (self.sent == 0 || self.changed == Some(false))
    }

    /// Where its code is in `text` (the file now): the place nearest to
    /// where it was, its end line; none when the code is no longer there.
    pub fn find_in(&self, text: &str) -> Option<usize> {
        let code = self.code.trim_end_matches('\n');
        if code.trim().is_empty() {
            return None;
        }
        let span = code.matches('\n').count();
        text.match_indices(code)
            .map(|(at, _)| text.as_bytes().iter().take(at).filter(|&&b| b == b'\n').count() + 1 + span)
            .min_by_key(|end| end.abs_diff(self.line))
    }
}

