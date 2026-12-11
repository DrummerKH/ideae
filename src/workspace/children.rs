//! Subagents a task's agents start for parts of their work (Claude Code's
//! `Agent` tool): heard by their hooks, read from their files, a row each
//! under the agent that started it for as long as it matters: at work, or
//! done since that agent was last given a prompt. An agent whose turn ends
//! with some still at work in the background keeps working for them: its
//! turn is over once they have reported back.

use super::*;
use crate::task::Who;
use ideae_core::children::Reader;
use ideae_core::children::{Child, Spent};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

/// How long an agent that waited for its subagents is given to take up
/// what they reported, before its turn counts as over without it.
const TAKEN_UP: Duration = Duration::from_secs(20);
/// How often the files of subagents at work are read again.
const POLL: Duration = Duration::from_secs(5);
/// ideae's update_plan as Claude Code names it: a subagent may call it too.
pub(super) const PLAN_TOOL: &str = "mcp__ideae__update_plan";

impl Workspace {
    /// The call is a subagent's (its hook told so before): its plan is its own part's, not the task's.
    pub(super) fn a_child_s_plan(&mut self, root: &Path, args: &serde_json::Value) -> bool {
        let call = ideae_core::hook::call_of(PLAN_TOOL, args);
        let Some(entry) = self.entry_mut(root) else { return false };
        let Some(at) = entry.child_plans.iter().position(|(c, _)| *c == call) else { return false };
        entry.child_plans.remove(at);
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChildState {
    Running,
    Done,
    /// Its agent ended before it did.
    Interrupted,
}

/// A subagent, as the task shows it.
#[derive(Clone, Debug)]
pub struct ChildRow {
    /// The task's agent that started it.
    pub who: Who,
    /// What its files say; its id alone until they are read.
    pub child: Child,
    pub state: ChildState,
    /// Its tool call under way, in words.
    pub doing: Option<String>,
    /// What it reported when it ended.
    pub said: Option<String>,
    /// When it ended, Unix seconds.
    pub ended: u64,
    /// The files its edits changed, as its transcript tells.
    pub files: Vec<String>,
    /// Its tokens by model.
    pub spent: BTreeMap<String, Spent>,
    /// Its agent is paid for by the token: what it cost is told in money.
    pub by_token: bool,
    /// What its agent says it cost (OpenCode), USD.
    pub usd: f64,
}

impl ChildRow {
    fn new(who: Who, id: &str) -> Self {
        ChildRow::of(who, Child { id: id.to_string(), started: state::now(), ..Default::default() }, ChildState::Running)
    }

    fn of(who: Who, child: Child, state: ChildState) -> Self {
        ChildRow { who, child, state, doing: None, said: None, ended: 0, files: Vec::new(), spent: BTreeMap::new(), by_token: false, usd: 0. }
    }

    /// A subagent known by its files alone (its worktree's): ended when
    /// they say so, else at work while it writes.
    pub fn of_files(who: Who, child: Child) -> Self {
        let state = if child.finished {
            ChildState::Done
        } else if state::now().saturating_sub(child.last) < 120 {
            ChildState::Running
        } else {
            ChildState::Interrupted
        };
        let ended = if state == ChildState::Running { 0 } else { child.last };
        ChildRow { ended, ..ChildRow::of(who, child, state) }
    }

    /// What it is called: what it was asked to do, else its kind.
    pub fn title(&self) -> String {
        self.child.about.clone().or_else(|| self.child.kind.clone()).unwrap_or_else(|| "Subagent".to_string())
    }

    /// What it cost: money when its agent is paid by the token (as the
    /// list prices say), else the tokens it used. None before any.
    pub fn cost(&self) -> Option<String> {
        let tokens = |s: &Spent| crate::insights::tokens::Tokens { input: s.input, cache_write: s.cache_write, cache_write_1h: s.cache_write_1h, cache_read: s.cache_read, output: s.output };
        if self.usd >= 0.005 {
            return Some(format!("${:.2}", self.usd));
        }
        if self.spent.is_empty() {
            return None;
        }
        if self.by_token {
            let usd: Option<f64> = self.spent.iter().map(|(model, s)| crate::insights::tokens::estimate(model, &tokens(s))).sum();
            if let Some(usd) = usd {
                return Some(if usd < 0.01 { "<$0.01".to_string() } else { format!("${usd:.2}") });
            }
        }
        let n: u64 = self.spent.values().map(|s| tokens(s).shown()).sum();
        Some(match n {
            0..1000 => format!("{n} tokens"),
            1000..1_000_000 => format!("{}k tokens", n / 1000),
            _ => format!("{:.1}M tokens", n as f64 / 1e6),
        })
    }

    /// How long it ran, or runs.
    pub fn took(&self) -> String {
        let end = match self.state {
            ChildState::Running => state::now(),
            _ if self.ended > 0 => self.ended,
            _ => self.child.last.max(self.child.started),
        };
        ideae_core::children::took(end.saturating_sub(self.child.started))
    }
}

/// The task's agents whose sessions' subagents can be read here: which
/// agent, its profile, its session.
type Sessions = Vec<(Who, String, String, u64)>;

impl Workspace {
    /// A hook of a subagent's (its start, its tool calls, its stop).
    pub(super) fn child_heard(&mut self, event: agent::HookEvent, cx: &mut Context<Self>) {
        let Some(id) = event.sub.child.clone() else { return };
        let Some(entry) = self.entry_mut(&event.task) else { return };
        // Paused, or gone with its turn: what its dying agent still tells is of none shown.
        if entry.view.is_none() || entry.children_gone.contains(&id) {
            return;
        }
        // An agent of the harness's own: of no kind, never started (after a turn, Claude Code tells a
        // SubagentStop of one). One known goes on, whatever its later events leave out.
        if event.sub.kind.is_none() && !entry.children.iter().any(|r| r.child.id == id) {
            return;
        }
        let who = Who::of_tag(event.agent.as_deref());
        // What its calls do in the task counts as its agent's: a worktree it makes, the files it writes, a permission it waits for.
        if event.replayed.is_none() {
            self.watch_permission(&event);
        }
        if let Some(made) = event.worktree.as_deref().map(PathBuf::from).filter(|made| *made != event.task)
            && let Some((pi, _)) = self.find(&event.task)
        {
            self.projects[pi].made_by_agents.insert(made, event.task.clone());
        }
        if let (Some(file), Some(view)) = (event.file.as_deref().filter(|_| event.event == "PreToolUse"), self.entry_mut(&event.task).and_then(|e| e.view.clone())) {
            view.update(cx, |t, cx| {
                match who {
                    Who::Main => t.follow_agent("PreToolUse", Some(file)),
                    Who::Question(n) => {
                        t.mark_written(n, file);
                    }
                }
                cx.notify();
            });
        }
        let Some(entry) = self.entry_mut(&event.task) else { return };
        if let (true, None, Some(call)) = (event.event == "PreToolUse" && event.tool() == Some(PLAN_TOOL), event.replayed, &event.call) {
            entry.child_plans.retain(|(_, at)| at.elapsed() < std::time::Duration::from_secs(120));
            entry.child_plans.push((call.clone(), std::time::Instant::now()));
        }
        let at = match entry.children.iter().position(|r| r.child.id == id) {
            Some(at) => at,
            // A stop heard again on a window's return is of this turn (the daemon forgets those of before): shown done.
            None => {
                entry.children.push(ChildRow::new(who, &id));
                entry.children.len() - 1
            }
        };
        let row = &mut entry.children[at];
        if row.child.kind.is_none() {
            row.child.kind = event.sub.kind.clone();
        }
        if row.child.about.is_none() {
            row.child.about = event.sub.about.clone();
        }
        if row.child.parent.is_none() {
            row.child.parent = event.sub.parent.clone();
        }
        if let Some(transcript) = event.sub.transcript.as_deref().filter(|t| !t.is_empty()) {
            // A remote task's agent names it there: keyed as the window reads it.
            let transcript = PathBuf::from(transcript);
            row.child.transcript = if crate::hosts::is_remote(&transcript) { transcript } else { crate::hostfs::rekey(&event.task, transcript) };
        }
        match event.event.as_str() {
            "SubagentStop" => {
                row.state = ChildState::Done;
                row.ended = state::now();
                row.doing = None;
                row.said = event.said.clone().or(row.said.take());
            }
            "PreToolUse" => {
                row.state = ChildState::Running;
                row.doing = event.message.clone();
            }
            "PostToolUse" => {
                row.state = ChildState::Running;
                row.doing = None;
            }
            _ => row.state = ChildState::Running,
        }
        let ended = event.event == "SubagentStop";
        if matches!(event.event.as_str(), "SubagentStart" | "SubagentStop") {
            self.scan_children(&event.task, cx);
        }
        if ended {
            self.settle_later(&event.task, who, cx);
        }
        self.tell_child_tabs(&event.task, cx);
        self.watch_children(cx);
        cx.notify();
    }

    /// The task's open subagent tabs told what their rows are now.
    fn tell_child_tabs(&mut self, task: &Path, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(task) else { return };
        let rows = self.projects[pi].tasks[ti].children.clone();
        // Its own tabs, and those of its subagents' worktrees.
        let views: Vec<_> = self.projects[pi]
            .tasks
            .iter()
            .filter(|t| t.path == task || t.side.as_ref().is_some_and(|s| s.child.as_ref().is_some_and(|c| rows.iter().any(|r| r.child.id == c.id))))
            .filter_map(|t| t.view.clone())
            .collect();
        for view in views {
            view.update(cx, |t, cx| t.children_changed(&rows, cx));
        }
    }

    /// A subagent's worktree, opened: its transcript in front, as its
    /// agent's task knows it, else as its files tell.
    pub(super) fn show_side_child(&mut self, path: &Path, view: &Entity<TaskView>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let Some(side) = self.projects[pi].tasks[ti].side.clone() else { return };
        let Some(child) = side.child else { return };
        let parent = side.parent.and_then(|parent| self.entry_mut(&parent).map(|e| (e.children.iter().find(|r| r.child.id == child.id).cloned(), e.sessions.last().map(|s| s.profile.clone()))));
        let row = match parent {
            Some((Some(known), _)) => known,
            from => {
                // Paid as the agent of the task it came from is.
                let from = from.and_then(|(_, profile)| profile);
                let by_token = crate::agents::profiles_for(path).0.iter().find(|p| from.as_ref() == Some(&p.id)).is_some_and(|p| super::insights::billing(p) == crate::insights::tokens::Billing::Tokens);
                ChildRow { by_token, ..ChildRow::of_files(Who::Main, child) }
            }
        };
        view.update(cx, |t, cx| t.open_child(row, window, cx));
    }

    /// An agent's own hook, seen for its subagents first: a turn that ends
    /// with some at work in the background is not over (true: the event
    /// goes no further); a prompt of yours puts away those done.
    pub(super) fn children_see(&mut self, event: &agent::HookEvent, cx: &mut Context<Self>) -> bool {
        let who = Who::of_tag(event.agent.as_deref());
        let Some(entry) = self.entry_mut(&event.task) else { return false };
        match event.event.as_str() {
            "Stop" if !event.sub.waiting.is_empty() => {
                for waiting in &event.sub.waiting {
                    let row = match entry.children.iter().position(|r| r.child.id == waiting.id) {
                        Some(at) => &mut entry.children[at],
                        None => {
                            entry.children.push(ChildRow::new(who, &waiting.id));
                            entry.children.last_mut().expect("pushed")
                        }
                    };
                    // Its stop may have come first (each hook is a process of its own): not at work again.
                    if row.state != ChildState::Done && row.state != ChildState::Interrupted {
                        row.state = ChildState::Running;
                    }
                    row.child.background = true;
                    row.child.kind = row.child.kind.take().or(waiting.kind.clone());
                    row.child.about = row.child.about.take().or(waiting.about.clone());
                }
                entry.waiting.retain(|(w, _)| *w != who);
                entry.waiting.push((who, event.said.clone()));
                let n = event.sub.waiting.len();
                let doing = format!("Waiting for {n} agent{}", if n == 1 { "" } else { "s" });
                if let Some(view) = entry.view.clone() {
                    view.update(cx, |t, cx| {
                        if let Some(agent) = t.agent_of_mut(who) {
                            agent.doing = Some(doing);
                        }
                        cx.emit(TaskEvent::Changed);
                        cx.notify();
                    });
                }
                let task = event.task.clone();
                self.tell_child_tabs(&task, cx);
                self.scan_children(&task, cx);
                self.watch_children(cx);
                // All ended already: over as soon as it would be.
                self.settle_later(&task, who, cx);
                cx.notify();
                return true;
            }
            "UserPromptSubmit" => {
                entry.waiting.retain(|(w, _)| *w != who);
                if !event.sub.automatic && event.replayed.is_none() {
                    let before = entry.children.len();
                    if entry.children_gone.len() > 1000 {
                        entry.children_gone.clear();
                    }
                    let gone = &mut entry.children_gone;
                    entry.children.retain(|r| {
                        let keep = r.who != who || r.state == ChildState::Running;
                        if !keep {
                            gone.insert(r.child.id.clone());
                        }
                        keep
                    });
                    if entry.children.len() != before {
                        cx.notify();
                    }
                }
            }
            // At work again (what they reported taken up), whether its harness told a prompt or not.
            "Stop" | "PreToolUse" | "PostToolUse" => entry.waiting.retain(|(w, _)| *w != who),
            "SessionEnd" => {
                entry.waiting.retain(|(w, _)| *w != who);
                for row in entry.children.iter_mut().filter(|r| r.who == who && r.state == ChildState::Running) {
                    row.state = ChildState::Interrupted;
                    row.ended = state::now();
                    row.doing = None;
                }
                let task = event.task.clone();
                self.tell_child_tabs(&task, cx);
                cx.notify();
            }
            _ => {}
        }
        false
    }

    /// The last of an agent's subagents in the background ended: if it
    /// does not take up what they said soon, its turn is over as it is.
    fn settle_later(&mut self, task: &Path, who: Who, cx: &mut Context<Self>) {
        let settled = move |e: &TaskEntry| e.waiting.iter().any(|(w, _)| *w == who) && !e.children.iter().any(|r| r.who == who && r.state == ChildState::Running);
        if !self.entry_mut(task).is_some_and(|e| settled(e)) {
            return;
        }
        let task = task.to_path_buf();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TAKEN_UP).await;
            let _ = this.update(cx, |this, _| {
                let Some(entry) = this.entry_mut(&task).filter(|e| settled(e)) else { return };
                // As its harness would have told it: its turn over, with what it said when it ended.
                let said = entry.waiting.iter().find(|(w, _)| *w == who).and_then(|(_, said)| said.clone());
                let stop = agent::HookEvent { task: task.clone(), agent: who.tag(), event: "Stop".into(), said, ..Default::default() };
                let _ = this.hook_tx.try_send(stop);
            });
        })
        .detach();
    }

    /// Reads again, in the background, what the files of the task's
    /// agents' sessions say of their subagents: what each was asked, its
    /// model, whether it ended.
    pub(super) fn scan_children(&mut self, task: &Path, cx: &mut Context<Self>) {
        let live = self.live_agents(task, cx);
        let Some(entry) = self.entry_mut(task) else { return };
        if entry.scanning_children {
            return;
        }
        // A remote task's sessions are not listed here: its subagents are those its hooks told of.
        let remote = crate::hosts::is_remote(&entry.path);
        let mut sessions: Sessions = Vec::new();
        if let Some(s) = entry.sessions.last() {
            if let Some(id) = &s.id {
                sessions.push((Who::Main, s.profile.clone(), id.clone(), s.started));
            }
        }
        for q in entry.questions.iter().filter(|q| q.closed == 0) {
            if let Some(id) = &q.session {
                sessions.push((Who::Question(q.id), q.profile.clone(), id.clone(), q.created));
            }
        }
        if sessions.is_empty() || (remote && entry.children.is_empty()) {
            return;
        }
        entry.scanning_children = true;
        let root = entry.path.clone();
        let mut readers = std::mem::take(&mut entry.child_readers);
        // Those its hooks told of, with their transcripts (OpenCode's are listed nowhere else).
        let told: Vec<(String, PathBuf)> = entry.children.iter().filter(|r| !r.child.transcript.as_os_str().is_empty()).map(|r| (r.child.id.clone(), r.child.transcript.clone())).collect();
        let gone = entry.children_gone.clone();
        let read = cx.background_spawn(async move {
            let found = if remote { Vec::new() } else { read_children(&root, &sessions) };
            // Read on: those listed, and one that may be at work and would be (children_found keeps no other).
            let listed: Vec<(String, PathBuf)> = found
                .iter()
                .filter(|(who, c, _)| readers.contains_key(&c.id) || (!c.finished && live.contains(who) && !gone.contains(&c.id)))
                .map(|(_, c, _)| (c.id.clone(), c.transcript.clone()))
                .collect();
            for (id, transcript) in told.into_iter().chain(listed).filter(|(_, t)| !t.as_os_str().is_empty()) {
                let reader = readers.entry(id).or_insert_with(|| Reader::of(&transcript));
                let _ = reader.read_by(&transcript, |offset| crate::hostfs::read_from(&transcript, offset));
            }
            (found, readers)
        });
        let task = task.to_path_buf();
        cx.spawn(async move |this, cx| {
            let (found, readers) = read.await;
            let _ = this.update(cx, |this, cx| {
                this.children_found(&task, found, readers, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn children_found(&mut self, task: &Path, found: Vec<(Who, Child, bool)>, mut readers: HashMap<String, Reader>, cx: &mut Context<Self>) {
        let live = self.live_agents(task, cx);
        let Some(entry) = self.entry_mut(task) else { return };
        entry.scanning_children = false;
        let mut ended = Vec::new();
        for (who, child, by_token) in found {
            match entry.children.iter_mut().find(|r| r.child.id == child.id) {
                Some(row) => {
                    if child.finished && row.state == ChildState::Running {
                        row.state = ChildState::Done;
                        row.ended = child.last;
                        row.doing = None;
                        if !ended.contains(&who) {
                            ended.push(who);
                        }
                    }
                    let kind = row.child.kind.take();
                    let about = row.child.about.take();
                    row.child = Child { kind: child.kind.clone().or(kind), about: child.about.clone().or(about), ..child };
                    row.by_token = by_token;
                }
                // One not heard of: at work for an agent at work (its hooks
                // came before ideae listened, or there are none).
                None if !child.finished && live.contains(&who) && !entry.children_gone.contains(&child.id) => {
                    entry.children.push(ChildRow { by_token, ..ChildRow::of(who, child, ChildState::Running) });
                }
                None => {}
            }
        }
        // What their transcripts tell: the files they changed, what they
        // cost, and what one does that has no hooks.
        readers.retain(|id, _| entry.children.iter().any(|r| r.child.id == *id));
        for row in entry.children.iter_mut() {
            let Some(reader) = readers.get(&row.child.id) else { continue };
            row.files.clone_from(&reader.files);
            row.spent.clone_from(&reader.spent);
            row.usd = reader.usd;
            if row.state == ChildState::Running && row.doing.is_none() {
                row.doing.clone_from(&reader.doing);
            }
            // Its turn over, as its transcript says (Codex, OpenCode), where no hook told.
            if row.state == ChildState::Running && reader.over == Some(true) {
                row.state = ChildState::Done;
                row.ended = if row.child.last > 0 { row.child.last } else { state::now() };
                row.doing = None;
                if !ended.contains(&row.who) {
                    ended.push(row.who);
                }
            }
        }
        entry.child_readers = readers;
        // Their end read from their files, not told by a hook: their agent's wait may be over.
        for who in ended {
            self.settle_later(task, who, cx);
        }
        self.end_orphans(task, cx);
        self.tell_child_tabs(task, cx);
        self.watch_children(cx);
    }

    /// The task's agents at work: at a turn, or waiting for their subagents.
    fn live_agents(&mut self, task: &Path, cx: &App) -> Vec<Who> {
        let Some(entry) = self.entry_mut(task) else { return Vec::new() };
        let Some(view) = entry.view.clone() else { return Vec::new() };
        let t = view.read(cx);
        [Who::Main]
            .into_iter()
            .chain(entry.questions.iter().filter(|q| q.closed == 0).map(|q| Who::Question(q.id)))
            .filter(|w| entry.waiting.iter().any(|(x, _)| x == w) || t.agent_of(*w).is_some_and(|a| a.status == agent::AgentStatus::Working))
            .collect()
    }

    /// Subagents whose agent is gone (paused, closed, ended without
    /// saying): not at work any more.
    fn end_orphans(&mut self, task: &Path, cx: &mut Context<Self>) {
        let Some(entry) = self.entry_mut(task) else { return };
        if !entry.children.iter().any(|r| r.state == ChildState::Running) {
            return;
        }
        let view = entry.view.clone();
        let gone = |who: Who| match &view {
            None => true,
            Some(view) => match who {
                Who::Question(n) if entry.questions.iter().all(|q| q.id != n || q.closed != 0) => true,
                who => view.read(cx).agent_of(who).is_none_or(|a| a.status == agent::AgentStatus::Exited),
            },
        };
        let orphans: Vec<Who> = entry.children.iter().filter(|r| r.state == ChildState::Running).map(|r| r.who).filter(|w| gone(*w)).collect();
        if orphans.is_empty() {
            return;
        }
        entry.waiting.retain(|(w, _)| !orphans.contains(w));
        for row in entry.children.iter_mut().filter(|r| r.state == ChildState::Running && orphans.contains(&r.who)) {
            row.state = ChildState::Interrupted;
            row.ended = state::now();
            row.doing = None;
        }
        cx.notify();
    }

    /// While a subagent is at work somewhere, its files are read again now
    /// and then: an agent with no hooks for them tells nothing of their end.
    /// Tasks whose subagents' files are read again: those with one at
    /// work, and those whose agent works and tells of none (Codex: its
    /// subagents are found by their files alone).
    fn watched(&self, cx: &App) -> Vec<PathBuf> {
        let profiles = crate::state::with_settings(|s| s.agents.iter().filter(|p| p.kind == crate::agents::Kind::Codex).map(|p| p.id.clone()).collect::<Vec<_>>());
        self.projects
            .iter()
            .flat_map(|p| p.tasks.iter())
            .filter(|t| {
                let codex_works = |who: Who, profile: &str| profiles.iter().any(|p| p == profile) && t.view.as_ref().is_some_and(|v| v.read(cx).agent_of(who).is_some_and(|a| a.status == agent::AgentStatus::Working));
                t.children.iter().any(|r| r.state == ChildState::Running)
                    || (!crate::hosts::is_remote(&t.path)
                        && (t.sessions.last().is_some_and(|s| codex_works(Who::Main, &s.profile)) || t.questions.iter().filter(|q| q.closed == 0).any(|q| codex_works(Who::Question(q.id), &q.profile))))
            })
            .map(|t| t.path.clone())
            .collect()
    }

    pub(super) fn watch_children(&mut self, cx: &mut Context<Self>) {
        let any = !self.watched(cx).is_empty();
        if !any {
            self.children_poll = Task::ready(());
            self.children_polling = false;
            return;
        }
        if self.children_polling {
            return;
        }
        self.children_polling = true;
        self.children_poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let more = this
                    .update(cx, |this, cx| {
                        let tasks = this.watched(cx);
                        for task in &tasks {
                            this.end_orphans(task, cx);
                            this.scan_children(task, cx);
                        }
                        // The time each one has run, in its row.
                        if !tasks.is_empty() {
                            cx.notify();
                        }
                        let more = !tasks.is_empty();
                        if !more {
                            this.children_polling = false;
                        }
                        more
                    })
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        });
    }

    /// The rows under an agent's: its subagents to show.
    pub fn children_of(&self, pi: usize, ti: usize, who: Who) -> Vec<&ChildRow> {
        self.projects[pi].tasks[ti].children.iter().filter(|r| r.who == who).collect()
    }

    /// Opens a subagent's transcript in its task.
    pub fn open_child(&mut self, task: &Path, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.entry_mut(task).and_then(|e| e.children.iter().find(|r| r.child.id == id).cloned()) else { return };
        self.switch_for_tab(task, window, cx);
        if let Some(view) = self.entry_mut(task).and_then(|e| e.view.clone()) {
            view.update(cx, |t, cx| t.open_child(row, window, cx));
        }
    }
}

/// The subagents of these sessions, as their files say, oldest first.
fn read_children(root: &Path, sessions: &Sessions) -> Vec<(Who, Child, bool)> {
    let profiles = crate::agents::profiles_for(root).0;
    let mut out = Vec::new();
    for (who, profile, id, started) in sessions {
        // A chat agent's come from its host, by their sessions' ids: not again from Claude Code's files.
        let Some(profile) = profiles.iter().find(|p| p.id == *profile).filter(|p| !p.acp) else { continue };
        let by_token = super::insights::billing(profile) == crate::insights::tokens::Billing::Tokens;
        let children = match profile.kind {
            crate::agents::Kind::Claude | crate::agents::Kind::Glm => {
                let Some(config) = crate::agents::claude::config_dir(profile) else { continue };
                ideae_core::children::claude::list(&config.join("projects").join(crate::agents::claude::project_dir(root)).join(id))
            }
            crate::agents::Kind::Codex => {
                let Some(home) = crate::agents::codex::home(profile) else { continue };
                ideae_core::children::codex::list(&home, id, *started)
            }
            // OpenCode's are told by its plugin, with their transcripts.
            _ => continue,
        };
        // Billed by the token: Claude Code on a key; Codex is told in tokens.
        let by_token = by_token && profile.kind != crate::agents::Kind::Codex;
        out.extend(children.into_iter().map(|c| (*who, c, by_token)));
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::{ChildState, Workspace};
    use crate::agent::{AgentStatus, HookEvent};
    use crate::state::{self, ProjectState, State, TaskState};
    use crate::task::Who;
    use ideae_core::status::{Sub, Waiting};

    /// A task's agent starts a subagent in the background and ends its
    /// turn: it still works, for it; the subagent's row is under it, its
    /// tool calls its own, its transcript in a tab. Its report taken up,
    /// the turn is over; your next prompt puts its row away. One whose
    /// report is never taken up ends the wait on its own.
    ///
    /// `cargo test -- --ignored agents_start_subagents` after changing children.rs or the hooks of subagents.
    #[gpui_kit::test]
    #[ignore]
    fn agents_start_subagents(cx: &mut gpui_kit::TestAppContext) {
        use crate::agents::Profile;
        use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
        use std::os::unix::fs::PermissionsExt as _;
        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        cx.executor().allow_parking();
        let dir = std::env::temp_dir().join(format!("ideae-subagents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        assert!(std::process::Command::new("sh").arg("-ec").arg("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; echo one > f.txt; git add f.txt; git commit -qm base").current_dir(&dir).status().unwrap().success());
        let repo = dir.join("repo").canonicalize().unwrap();
        let claude = dir.join("bin").join("claude");
        std::fs::write(&claude, "#!/bin/sh\n[ \"$1\" = -p ] && exit 0\nexec cat > /dev/null\n").unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set before anything of the app reads them.
        unsafe {
            std::env::set_var("IDEAE_STATE", dir.join("state.json"));
            std::env::set_var("IDEAE_NO_DAEMON", "1");
        }
        // Its subagent's files, where Claude Code keeps them for this profile.
        let config = dir.join("claude");
        let session = config.join("projects").join(crate::agents::claude::project_dir(&repo)).join("s-main");
        std::fs::create_dir_all(session.join("subagents")).unwrap();
        std::fs::write(session.join("subagents/agent-c1.meta.json"), r#"{"agentType":"Explore","description":"Find the login form","requestShape":"background","model":"claude-haiku-5-5"}"#).unwrap();
        let lines = [
            serde_json::json!({"type":"user","isSidechain":true,"agentId":"c1","timestamp":"2026-12-11T10:00:00Z","message":{"role":"user","content":"Find where the login form is"}}),
            serde_json::json!({"type":"assistant","isSidechain":true,"agentId":"c1","message":{"model":"claude-haiku-5-5","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":repo.join("f.txt")}}]}}),
        ];
        std::fs::write(session.join("subagents/agent-c1.jsonl"), lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();

        // A question of the task's whose agent is Codex: its subagents are found by their rollouts alone.
        let question = state::QuestionState { id: 4, title: "Why".into(), profile: "codex".into(), session: Some("t-q".into()), created: state::now(), ..Default::default() };
        let main = TaskState { path: repo.clone(), main: true, questions: vec![question], ..Default::default() };
        let saved = State { projects: vec![ProjectState { path: repo.clone(), tasks: vec![main], ..Default::default() }], ..Default::default() };
        std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
        let mut settings = state::Settings { notifications: false, pr_status: false, ..Default::default() };
        let mut profile = Profile { command: claude.display().to_string(), ..Profile::claude_code() };
        profile.env.insert("CLAUDE_CONFIG_DIR".into(), config.display().to_string());
        let codex_home = dir.join("codex");
        let mut codex = Profile { id: "codex".into(), name: "Codex".into(), kind: crate::agents::Kind::Codex, command: claude.display().to_string(), ..Profile::default() };
        codex.env.insert("CODEX_HOME".into(), codex_home.display().to_string());
        settings.agents = vec![profile, codex];
        state::set_settings(settings);
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_cn::init(cx);
            crate::theme::init(cx);
        });
        let (handle, workspace) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), None, None, window, cx))).expect("a test window")
        });
        let step = |cx: &mut gpui_kit::TestAppContext, act: &mut dyn FnMut(&mut Workspace, &mut gpui_kit::Window, &mut gpui_kit::Context<Workspace>)| {
            cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| act(w, window, cx))).unwrap();
            cx.run_until_parked();
        };
        let wait = |cx: &mut gpui_kit::TestAppContext, what: &str, done: &mut dyn FnMut(&mut gpui_kit::TestAppContext) -> bool| {
            for _ in 0..1500 {
                cx.run_until_parked();
                if done(cx) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                cx.executor().advance_clock(std::time::Duration::from_millis(100));
            }
            panic!("waited in vain for {what}");
        };
        let hook = |event: &str| HookEvent { task: repo.clone(), event: event.into(), ..Default::default() };
        let of = |event: &str, child: &str| HookEvent { sub: Sub { child: Some(child.into()), kind: Some("Explore".into()), ..Default::default() }, ..hook(event) };
        let status = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, cx| w.projects[0].tasks[0].view.as_ref().map(|v| (v.read(cx).agent.status.clone(), v.read(cx).agent.doing.clone())));
        let rows = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, _| w.projects[0].tasks[0].children.iter().map(|r| (r.child.id.clone(), r.state, r.child.about.clone(), r.doing.clone())).collect::<Vec<_>>());

        step(cx, &mut |w, window, cx| w.switch(&repo, window, cx));
        wait(cx, "the task's view", &mut |cx| status(cx).is_some());
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { session: Some("s-main".into()), ..hook("SessionStart") }, window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Fix the login form".into()), ..hook("UserPromptSubmit") }, window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { message: Some("Delegating: Find the login form".into()), ..hook("PreToolUse") }, window, cx));
        // Started: its row, what it was asked read from its files.
        step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStart", "c1"), window, cx));
        wait(cx, "its files read", &mut |cx| rows(cx).first().is_some_and(|r| r.2.is_some()));
        // What it does, from its transcript till its hooks say.
        assert_eq!(rows(cx), [("c1".to_string(), ChildState::Running, Some("Find the login form".to_string()), Some("Reading f.txt".to_string()))]);
        assert!(workspace.update(cx, |w, _| w.children_polling), "its files read again while it works");
        // Claude Code's own after a turn: of no kind, never started: no row. One known goes on without its kind.
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { sub: Sub { child: Some("a9f1".into()), ..Default::default() }, ..hook("SubagentStop") }, window, cx));
        assert_eq!(rows(cx).len(), 1, "not the harness's own");
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { sub: Sub { child: Some("c1".into()), ..Default::default() }, message: Some("Reading f.txt".into()), ..hook("PreToolUse") }, window, cx));
        assert_eq!(rows(cx)[0].1, ChildState::Running);
        // The agent's turn ends with it at work: not over.
        let stop = HookEvent { said: Some("Started it.".into()), sub: Sub { waiting: vec![Waiting { id: "c1".into(), kind: Some("Explore".into()), about: None }], ..Default::default() }, ..hook("Stop") };
        step(cx, &mut |w, window, cx| w.on_hook(stop.clone(), window, cx));
        assert_eq!(status(cx), Some((AgentStatus::Working, Some("Waiting for 1 agent".into()))));
        // Its tool calls are its own.
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { message: Some("Reading form.rs".into()), ..of("PreToolUse", "c1") }, window, cx));
        assert_eq!(rows(cx)[0].3.as_deref(), Some("Reading form.rs"));
        assert_eq!(status(cx), Some((AgentStatus::Working, Some("Waiting for 1 agent".into()))), "the agent's own doing untouched");
        // Even one is folded under a row of them all (as Settings has it at first); opened, its row; a click opens its transcript.
        let shown = |cx: &mut gpui_kit::TestAppContext, id: String| {
            cx.update_window(handle.into(), |_, window, cx| {
                use gpui_kit::test::TestWindowExt as _;
                window.render_frame(cx);
                window.try_find(gpui_kit::SharedString::from(id)).is_some()
            })
            .unwrap()
        };
        assert!(shown(cx, format!("children-{}-Main", repo.display())) && !shown(cx, format!("child-{}-c1", repo.display())), "one, folded");
        step(cx, &mut |w, _, cx| {
            w.children_folds.insert((repo.clone(), Who::Main), true);
            cx.notify();
        });
        assert!(shown(cx, format!("child-{}-c1", repo.display())), "the subagent's row");
        step(cx, &mut |w, _, cx| {
            w.children_folds.remove(&(repo.clone(), Who::Main));
            cx.notify();
        });
        step(cx, &mut |w, window, cx| w.open_child(&repo, "c1", window, cx));
        let entries = |cx: &mut gpui_kit::TestAppContext| {
            workspace.update(cx, |w, cx| {
                let view = w.projects[0].tasks[0].view.clone().unwrap();
                view.read(cx).child_entries(cx)
            })
        };
        wait(cx, "its transcript in its tab", &mut |cx| entries(cx) == Some(2));
        assert_eq!(workspace.update(cx, |w, cx| w.projects[0].tasks[0].view.as_ref().unwrap().read(cx).front_row(cx)), crate::task::FrontRow::Child(crate::task::child_key("c1")));
        // It grows: read on.
        let more = serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"one"}]}});
        let edit = serde_json::json!({"type":"assistant","message":{"id":"m2","model":"claude-haiku-5-5","usage":{"input_tokens":1500,"output_tokens":500},"content":[{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":repo.join("f.txt"),"old_string":"one","new_string":"two"}}]}});
        let edited = serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"e1","content":"ok"}]}});
        let report = serde_json::json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"SubagentHandback","input":{"message":"In f.txt."}}]}});
        let mut f = std::fs::OpenOptions::new().append(true).open(session.join("subagents/agent-c1.jsonl")).unwrap();
        std::io::Write::write_all(&mut f, format!("{more}\n{edit}\n{edited}\n{report}\n").as_bytes()).unwrap();
        wait(cx, "its report", &mut |cx| entries(cx) == Some(4));
        // What it changed and what it cost, as its transcript tells: in its tab.
        let shown = |cx: &mut gpui_kit::TestAppContext| {
            workspace.update(cx, |w, cx| {
                let view = w.projects[0].tasks[0].view.clone().unwrap();
                view.read(cx).child_rows(cx).into_iter().next().map(|r| (r.files.clone(), r.cost()))
            })
        };
        assert_eq!(shown(cx), Some((vec![repo.join("f.txt").display().to_string()], Some("2k tokens".to_string()))), "a subscription's: tokens, not money");
        // Kept for a restart: opened again as it was.
        let saved = workspace.update(cx, |w, cx| w.projects[0].tasks[0].view.as_ref().unwrap().read(cx).session(cx));
        let tab = saved.tabs.iter().find(|t| t.kind == "child").expect("its tab saved");
        assert_eq!(tab.child.as_ref().map(|c| c.id.as_str()), Some("c1"));
        step(cx, &mut |w, window, cx| {
            let view = w.projects[0].tasks[0].view.clone().unwrap();
            view.update(cx, |t, cx| {
                t.close_child_tabs(window, cx);
                assert_eq!(t.child_entries(cx), None);
                t.restore(&saved, window, cx);
            });
        });
        wait(cx, "its tab back", &mut |cx| entries(cx) == Some(4));

        // It ends, its report taken up by a turn of the harness's: not yours, and then the turn is over.
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("In f.txt.".into()), ..of("SubagentStop", "c1") }, window, cx));
        assert_eq!(rows(cx)[0].1, ChildState::Done);
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { sub: Sub { automatic: true, ..Default::default() }, ..hook("UserPromptSubmit") }, window, cx));
        assert_eq!(rows(cx).len(), 1, "a turn of the harness's puts nothing away");
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("It is in f.txt.".into()), ..hook("Stop") }, window, cx));
        assert_eq!(status(cx).map(|s| s.0), Some(AgentStatus::Done));
        // Your next prompt: done ones go.
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Now fix it".into()), ..hook("UserPromptSubmit") }, window, cx));
        assert!(rows(cx).is_empty(), "{:?}", rows(cx));

        // One whose report is never taken up: the wait ends on its own, with what the agent said.
        let stop2 = HookEvent { said: Some("Started the tests.".into()), sub: Sub { waiting: vec![Waiting { id: "c2".into(), kind: None, about: Some("Run the tests".into()) }], ..Default::default() }, ..hook("Stop") };
        step(cx, &mut |w, window, cx| w.on_hook(stop2.clone(), window, cx));
        assert_eq!(status(cx).map(|s| s.0), Some(AgentStatus::Working));
        assert_eq!(rows(cx)[0].2.as_deref(), Some("Run the tests"));
        step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStop", "c2"), window, cx));
        cx.executor().advance_clock(super::TAKEN_UP + std::time::Duration::from_secs(1));
        wait(cx, "the turn over", &mut |cx| status(cx).is_some_and(|s| s.0 == AgentStatus::Done));
        let said = workspace.update(cx, |w, cx| w.projects[0].tasks[0].view.as_ref().unwrap().read(cx).agent.said.as_ref().map(|s| s.whole.to_string()));
        assert_eq!(said.as_deref(), Some("Started the tests."));
        assert!(!workspace.update(cx, |w, _| w.children_polling), "none at work: no polling, and the next one starts it again");
        // Its stop heard before the turn's end that still lists it (two processes): not at work again, and the turn over.
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Again".into()), ..hook("UserPromptSubmit") }, window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStart", "c41"), window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStop", "c41"), window, cx));
        let late = HookEvent { said: Some("Started c41.".into()), sub: Sub { waiting: vec![Waiting { id: "c41".into(), kind: None, about: None }], ..Default::default() }, ..hook("Stop") };
        step(cx, &mut |w, window, cx| w.on_hook(late.clone(), window, cx));
        assert!(rows(cx).iter().any(|r| r.0 == "c41" && r.1 == ChildState::Done), "{:?}", rows(cx));
        cx.executor().advance_clock(super::TAKEN_UP + std::time::Duration::from_secs(1));
        wait(cx, "that turn over", &mut |cx| status(cx).is_some_and(|s| s.0 == AgentStatus::Done));
        // Its report taken up with no prompt told: the agent's own calls end the wait, no end of the turn made up.
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Once more".into()), ..hook("UserPromptSubmit") }, window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStart", "c51"), window, cx));
        let waits = HookEvent { sub: Sub { waiting: vec![Waiting { id: "c51".into(), kind: None, about: None }], ..Default::default() }, ..hook("Stop") };
        step(cx, &mut |w, window, cx| w.on_hook(waits.clone(), window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStop", "c51"), window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { message: Some("Editing form.rs".into()), ..hook("PreToolUse") }, window, cx));
        cx.executor().advance_clock(super::TAKEN_UP + std::time::Duration::from_secs(1));
        step(cx, &mut |_, _, _| {});
        assert_eq!(status(cx).map(|s| s.0), Some(AgentStatus::Working), "at work on what it reported");
        // A subagent that waits for you: its agent does too, until it goes on.
        let asks = HookEvent { kind: Some("permission_prompt".into()), message: Some("Claude needs your permission to use Bash".into()), ..of("Notification", "c61") };
        assert!(asks.child_asks());
        step(cx, &mut |w, window, cx| w.on_hook(asks.clone(), window, cx));
        assert!(matches!(status(cx).map(|s| s.0), Some(AgentStatus::NeedsInput(_))), "{:?}", status(cx));
        step(cx, &mut |w, window, cx| w.on_hook(of("PostToolUse", "c61"), window, cx));
        assert_eq!(status(cx).map(|s| s.0), Some(AgentStatus::Working));
        step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStop", "c61"), window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Done.".into()), ..hook("Stop") }, window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { said: Some("Next".into()), ..hook("UserPromptSubmit") }, window, cx));
        assert!(rows(cx).is_empty(), "{:?}", rows(cx));
        // A question's subagents are under it, not the task's.
        let asked = HookEvent { agent: Some("q-3".into()), ..of("SubagentStart", "c3") };
        step(cx, &mut |w, window, cx| w.on_hook(asked.clone(), window, cx));
        workspace.update(cx, |w, _| {
            assert_eq!(w.children_of(0, 0, Who::Question(3)).len(), 1);
            assert!(w.children_of(0, 0, Who::Main).iter().all(|r| r.child.id != "c3"));
        });
        // Its question is not there (closed): the subagent is not at work any more.
        step(cx, &mut |w, _, cx| w.end_orphans(&repo, cx));
        workspace.update(cx, |w, _| assert_eq!(w.children_of(0, 0, Who::Question(3))[0].state, ChildState::Interrupted));
        // Several: one row for them all, folded; opened, each.
        step(cx, &mut |w, window, cx| {
            w.on_hook(of("SubagentStart", "c4"), window, cx);
            w.on_hook(of("SubagentStart", "c5"), window, cx);
        });
        let found = |cx: &mut gpui_kit::TestAppContext, id: String| {
            cx.update_window(handle.into(), |_, window, cx| {
                use gpui_kit::test::TestWindowExt as _;
                window.render_frame(cx);
                window.try_find(gpui_kit::SharedString::from(id)).is_some()
            })
            .unwrap()
        };
        let fold = format!("children-{}-Main", repo.display());
        assert!(found(cx, fold.clone()), "the row of them all");
        assert!(!found(cx, format!("child-{}-c4", repo.display())), "folded");
        step(cx, &mut |w, _, cx| {
            w.children_folds.insert((repo.clone(), Who::Main), true);
            cx.notify();
        });
        assert!(found(cx, format!("child-{}-c4", repo.display())) && found(cx, format!("child-{}-c5", repo.display())), "opened");

        // Codex tells nothing of its subagents till their turn ends: while its agent works, their rollouts are read.
        let now = state::now();
        let z = (now / 86_400) as i64 + 719_468;
        let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
        let day = codex_home.join(format!("sessions/{:04}/{m:02}/{d:02}", yoe + era * 400 + i64::from(m <= 2)));
        std::fs::create_dir_all(&day).unwrap();
        let rollout = day.join("rollout-2026-12-11T10-00-00-t-kid.jsonl");
        let line = |kind: &str, payload: serde_json::Value| format!("{}\n", serde_json::json!({ "timestamp": "2026-12-11T10:00:00Z", "type": kind, "payload": payload }));
        let source = serde_json::json!({ "subagent": { "thread_spawn": { "parent_thread_id": "t-q", "depth": 1, "agent_role": "explorer" } } });
        std::fs::write(&rollout, [line("session_meta", serde_json::json!({ "id": "t-kid", "source": source })), line("response_item", serde_json::json!({ "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "Read the docs" }] })), line("event_msg", serde_json::json!({ "type": "task_started" }))].concat()).unwrap();
        step(cx, &mut |w, window, cx| w.on_hook(HookEvent { agent: Some("q-4".into()), session: Some("t-q".into()), ..hook("UserPromptSubmit") }, window, cx));
        let kid = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, _| w.children_of(0, 0, Who::Question(4)).first().map(|r| (r.child.id.clone(), r.state, r.child.about.clone(), r.child.kind.clone())));
        wait(cx, "the Codex subagent found", &mut |cx| kid(cx).is_some());
        assert_eq!(kid(cx), Some(("t-kid".to_string(), ChildState::Running, Some("Read the docs".to_string()), Some("explorer".to_string()))));
        let mut f = std::fs::OpenOptions::new().append(true).open(&rollout).unwrap();
        std::io::Write::write_all(&mut f, line("event_msg", serde_json::json!({ "type": "task_complete", "last_agent_message": "Read." })).as_bytes()).unwrap();
        wait(cx, "its end read from its rollout", &mut |cx| kid(cx).is_some_and(|k| k.1 == ChildState::Done));

        // One given a worktree of its own: listed among the agents' worktrees under the task, as what it was
        // asked; opened, its transcript in front, no agent started.
        let own = repo.join(".claude/worktrees/agent-c6");
        std::fs::write(session.join("subagents/agent-c6.meta.json"), serde_json::json!({"agentType":"general-purpose","description":"Try the other parser","worktreePath":own,"finished":true}).to_string()).unwrap();
        std::fs::write(session.join("subagents/agent-c6.jsonl"), format!("{}\n", serde_json::json!({"type":"user","timestamp":"2026-12-11T10:00:00Z","message":{"content":"Try it"}}))).unwrap();
        assert!(std::process::Command::new("git").args(["worktree", "add", "-q", "-b", "agent-c6"]).arg(&own).current_dir(&repo).status().unwrap().success());
        step(cx, &mut |w, window, cx| w.sync_worktrees(window, cx));
        wait(cx, "its worktree under the task", &mut |cx| {
            workspace.update(cx, |w, _| w.projects[0].tasks.iter().any(|t| t.path == own && t.label() == "Try the other parser" && t.side.as_ref().is_some_and(|s| s.child.is_some())))
        });
        step(cx, &mut |w, window, cx| w.switch(&own, window, cx));
        let side_tab = |cx: &mut gpui_kit::TestAppContext| {
            workspace.update(cx, |w, cx| {
                let t = w.projects[0].tasks.iter().find(|t| t.path == own)?;
                let view = t.view.as_ref()?.read(cx);
                Some((view.child_entries(cx), view.front_row(cx), !t.sessions.is_empty()))
            })
        };
        wait(cx, "its transcript", &mut |cx| side_tab(cx).is_some_and(|s| s.0 == Some(1)));
        let (_, front, agent) = side_tab(cx).unwrap();
        assert_eq!(front, crate::task::FrontRow::Child(crate::task::child_key("c6")), "in front");
        assert!(!agent, "no agent of its own: a shell");

        // Paused, its agents end and their subagents with them: no rows, none found again.
        step(cx, &mut |w, window, cx| w.stop(&repo, window, cx));
        workspace.update(cx, |w, _| {
            let t = &w.projects[0].tasks[0];
            assert!(t.view.is_none() && t.children.is_empty(), "no subagents of a paused task");
            assert!(t.children_gone.contains("c4"));
        });
        // What its dying agent still tells of them: none back.
        step(cx, &mut |w, window, cx| w.on_hook(of("PreToolUse", "c4"), window, cx));
        step(cx, &mut |w, window, cx| w.on_hook(of("SubagentStart", "c9"), window, cx));
        workspace.update(cx, |w, _| assert!(w.projects[0].tasks[0].children.is_empty() && w.projects[0].tasks[0].waiting.is_empty(), "none back, nothing waited for"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
