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
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

/// How long an agent that waited for its subagents is given to take up
/// what they reported, before its turn counts as over without it.
const TAKEN_UP: Duration = Duration::from_secs(20);
/// How often the files of subagents at work are read again.
const POLL: Duration = Duration::from_secs(5);
/// ideae's update_plan as Claude Code names it: a subagent may call it too.
pub(super) const PLAN_TOOL: &str = "mcp__ideae__update_plan";

impl Workspace {
    /// A subagent's report, not the agent's: its row's alone, unless it waits for you (then its agent's
    /// too, until the subagent goes on).
    pub(super) fn subagent_heard(&mut self, event: agent::HookEvent, window: &mut Window, cx: &mut Context<Self>) {
        let asks = event.child_asks();
        let own = agent::HookEvent { sub: Default::default(), ..event.clone() };
        let who = crate::task::Who::of_tag(event.agent.as_deref());
        let held = !asks
            && matches!(event.event.as_str(), "PreToolUse" | "PostToolUse")
            && self.entry_mut(&event.task).and_then(|e| e.live.view.clone()).is_some_and(|v| v.read(cx).agent_of(who).is_some_and(|a| matches!(a.status, agent::AgentStatus::NeedsInput(_))));
        self.child_heard(event, cx);
        if asks {
            self.on_hook(own, window, cx);
        } else if held {
            self.on_hook(agent::HookEvent { event: "PostToolUse".into(), call: None, file: None, message: None, said: None, ..own }, window, cx);
        }
    }

    /// The call is a subagent's (its hook told so before): its plan is its own part's, not the task's.
    pub(super) fn a_child_s_plan(&mut self, root: &Path, args: &serde_json::Value) -> bool {
        let call = ideae_core::hook::call_of(PLAN_TOOL, args);
        let Some(entry) = self.entry_mut(root) else { return false };
        let Some(at) = entry.live.child_plans.iter().position(|(c, _)| *c == call) else { return false };
        entry.live.child_plans.remove(at);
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
    /// Tokens in its context, and how many fit, where its agent says.
    pub context: Option<(u64, u64)>,
    /// Its hooks told of it: over as they say, not as its transcript's turn reads.
    pub heard: bool,
}

impl ChildRow {
    fn new(who: Who, id: &str) -> Self {
        ChildRow { heard: true, ..ChildRow::of(who, Child { id: id.to_string(), started: state::now(), ..Default::default() }, ChildState::Running) }
    }

    fn of(who: Who, child: Child, state: ChildState) -> Self {
        ChildRow { who, child, state, doing: None, said: None, ended: 0, files: Vec::new(), spent: BTreeMap::new(), by_token: false, usd: 0., context: None, heard: false }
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
        if self.usd > 0. {
            return Some(ideae_core::acp::money(self.usd, "USD"));
        }
        if self.spent.is_empty() {
            return None;
        }
        if self.by_token {
            let usd: Option<f64> = self.spent.iter().map(|(model, s)| crate::insights::tokens::estimate(model, s)).sum();
            if let Some(usd) = usd {
                return Some(ideae_core::acp::money(usd, "USD"));
            }
        }
        let n: u64 = self.spent.values().map(|s| s.shown()).sum();
        Some(match n {
            0..1000 => format!("{n} tokens"),
            1000..1_000_000 => format!("{}k tokens", n / 1000),
            _ => format!("{:.1}M tokens", n as f64 / 1e6),
        })
    }

    /// How full its context is: `10k of 200k in context`.
    pub fn in_context(&self) -> Option<String> {
        let (used, size) = self.context?;
        Some(match size {
            0 => format!("{} in context", crate::usage::tokens(used)),
            size => format!("{} of {} in context", crate::usage::tokens(used), crate::usage::tokens(size)),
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
        if entry.live.view.is_none() || entry.live.children_gone.contains(&id) {
            return;
        }
        entry.live.children_ended.remove(&id);
        // An agent of the harness's own: of no kind, never started (after a turn, Claude Code tells a
        // SubagentStop of one). One known goes on, whatever its later events leave out.
        if event.sub.kind.is_none() && !entry.live.children.iter().any(|r| r.child.id == id) {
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
        if let (Some(file), Some(view)) = (event.file.as_deref().filter(|_| event.event == "PreToolUse"), self.entry_mut(&event.task).and_then(|e| e.live.view.clone())) {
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
            entry.live.child_plans.retain(|(_, at)| at.elapsed() < std::time::Duration::from_secs(120));
            entry.live.child_plans.push((call.clone(), std::time::Instant::now()));
        }
        let at = match entry.live.children.iter().position(|r| r.child.id == id) {
            Some(at) => at,
            // A stop heard again on a window's return is of this turn (the daemon forgets those of before): shown done.
            None => {
                entry.live.children.push(ChildRow::new(who, &id));
                entry.live.children.len() - 1
            }
        };
        let row = &mut entry.live.children[at];
        row.heard = true;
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
        let rows = self.projects[pi].tasks[ti].live.children.clone();
        // Its own tabs, and those of its subagents' worktrees.
        let views: Vec<_> = self.projects[pi]
            .tasks
            .iter()
            .filter(|t| t.path == task || t.live.side.as_ref().is_some_and(|s| s.child.as_ref().is_some_and(|c| rows.iter().any(|r| r.child.id == c.id))))
            .filter_map(|t| t.live.view.clone())
            .collect();
        for view in views {
            view.update(cx, |t, cx| t.children_changed(&rows, cx));
        }
    }

    /// A prompt of yours put rows away: their tabs go with them.
    pub(super) fn put_away_child_tabs(&mut self, task: &Path, window: &mut Window, cx: &mut Context<Self>) {
        // A subagent's own worktree has its transcript for what it is.
        let Some(entry) = self.entry(task).filter(|e| e.live.side.is_none()) else { return };
        let Some(view) = entry.live.view.clone() else { return };
        let rows: Vec<String> = entry.live.children.iter().map(|r| r.child.id.clone()).collect();
        view.update(cx, |t, cx| t.put_away_children(&rows, window, cx));
    }

    /// A subagent's worktree, opened: its transcript in front, as its
    /// agent's task knows it, else as its files tell.
    pub(super) fn show_side_child(&mut self, path: &Path, view: &Entity<TaskView>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let Some(side) = self.projects[pi].tasks[ti].live.side.clone() else { return };
        let Some(child) = side.child else { return };
        let parent = side.parent.and_then(|parent| self.entry_mut(&parent).map(|e| (e.live.children.iter().find(|r| r.child.id == child.id).cloned(), e.sessions.last().map(|s| s.profile.clone()))));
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
                    let row = match entry.live.children.iter().position(|r| r.child.id == waiting.id) {
                        Some(at) => &mut entry.live.children[at],
                        None => {
                            entry.live.children.push(ChildRow::new(who, &waiting.id));
                            entry.live.children.last_mut().expect("pushed")
                        }
                    };
                    // Told of now: over as its hooks say. One over by its transcript's turn alone is at work after all.
                    let by_turn = !std::mem::replace(&mut row.heard, true) && row.state == ChildState::Done && !row.child.finished;
                    // Its stop may have come first (each hook is a process of its own): not at work again.
                    if by_turn || (row.state != ChildState::Done && row.state != ChildState::Interrupted) {
                        row.state = ChildState::Running;
                    }
                    row.child.background = true;
                    row.child.kind = row.child.kind.take().or(waiting.kind.clone());
                    row.child.about = row.child.about.take().or(waiting.about.clone());
                }
                entry.live.waiting.retain(|(w, _)| *w != who);
                entry.live.waiting.push((who, event.said.clone()));
                let n = event.sub.waiting.len();
                let doing = format!("Waiting for {n} agent{}", if n == 1 { "" } else { "s" });
                if let Some(view) = entry.live.view.clone() {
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
                entry.live.waiting.retain(|(w, _)| *w != who);
                if !event.sub.automatic && event.replayed.is_none() {
                    let before = entry.live.children.len();
                    if entry.live.children_gone.len() > 1000 {
                        entry.live.children_gone.clear();
                    }
                    if entry.live.children_ended.len() > 1000 {
                        entry.live.children_ended.clear();
                    }
                    let gone = &mut entry.live.children_gone;
                    entry.live.children.retain(|r| {
                        let keep = r.who != who || r.state == ChildState::Running;
                        if !keep {
                            gone.insert(r.child.id.clone());
                        }
                        keep
                    });
                    if entry.live.children.len() != before {
                        cx.notify();
                    }
                }
            }
            // At work again (what they reported taken up), whether its harness told a prompt or not.
            "Stop" | "PreToolUse" | "PostToolUse" => entry.live.waiting.retain(|(w, _)| *w != who),
            "SessionEnd" => {
                entry.live.waiting.retain(|(w, _)| *w != who);
                for row in entry.live.children.iter_mut().filter(|r| r.who == who && r.state == ChildState::Running) {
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
        let settled = move |e: &TaskEntry| e.live.waiting.iter().any(|(w, _)| *w == who) && !e.live.children.iter().any(|r| r.who == who && r.state == ChildState::Running);
        if !self.entry_mut(task).is_some_and(|e| settled(e)) {
            return;
        }
        let task = task.to_path_buf();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TAKEN_UP).await;
            let _ = this.update(cx, |this, _| {
                let Some(entry) = this.entry_mut(&task).filter(|e| settled(e)) else { return };
                // As its harness would have told it: its turn over, with what it said when it ended.
                let said = entry.live.waiting.iter().find(|(w, _)| *w == who).and_then(|(_, said)| said.clone());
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
        if entry.live.scanning_children {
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
        if sessions.is_empty() || (remote && entry.live.children.is_empty()) {
            return;
        }
        entry.live.scanning_children = true;
        let root = entry.path.clone();
        let mut readers = std::mem::take(&mut entry.live.child_readers);
        // Those its hooks told of, with their transcripts (OpenCode's are listed nowhere else).
        let told: Vec<(String, PathBuf)> = entry.live.children.iter().filter(|r| !r.child.transcript.as_os_str().is_empty()).map(|r| (r.child.id.clone(), r.child.transcript.clone())).collect();
        let gone: HashSet<String> = entry.live.children_gone.union(&entry.live.children_ended).cloned().collect();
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
        entry.live.scanning_children = false;
        let mut ended = Vec::new();
        for (who, child, by_token) in found {
            match entry.live.children.iter_mut().find(|r| r.child.id == child.id) {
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
                // came before ideae listened, or there are none), unless its
                // transcript ends its turn.
                None if !child.finished && live.contains(&who) && !entry.live.children_gone.contains(&child.id) && !entry.live.children_ended.contains(&child.id) => {
                    match readers.get(&child.id) {
                        Some(r) if r.turn_ended => {
                            entry.live.children_ended.insert(child.id);
                        }
                        // Not read by this scan (its agent at work since it began): left to the next.
                        None if !child.transcript.as_os_str().is_empty() => {}
                        _ => entry.live.children.push(ChildRow { by_token, ..ChildRow::of(who, child, ChildState::Running) }),
                    }
                }
                None => {}
            }
        }
        // What their transcripts tell: the files they changed, what they
        // cost, and what one does that has no hooks.
        readers.retain(|id, _| entry.live.children.iter().any(|r| r.child.id == *id));
        for row in entry.live.children.iter_mut() {
            let Some(reader) = readers.get(&row.child.id) else { continue };
            row.files.clone_from(&reader.files);
            row.spent.clone_from(&reader.spent);
            row.usd = reader.usd;
            row.context = reader.context;
            if row.state == ChildState::Running && row.doing.is_none() {
                row.doing.clone_from(&reader.doing);
            }
            // Its turn over, as its transcript says (Codex, OpenCode) where no hook told; Claude Code's turn, of one its
            // hooks never told of.
            if row.state == ChildState::Running && (reader.over == Some(true) || (!row.heard && reader.turn_ended)) {
                row.state = ChildState::Done;
                row.ended = if row.child.last > 0 { row.child.last } else { state::now() };
                row.doing = None;
                if !ended.contains(&row.who) {
                    ended.push(row.who);
                }
            }
        }
        entry.live.child_readers = readers;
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
        let Some(view) = entry.live.view.clone() else { return Vec::new() };
        let t = view.read(cx);
        [Who::Main]
            .into_iter()
            .chain(entry.questions.iter().filter(|q| q.closed == 0).map(|q| Who::Question(q.id)))
            .filter(|w| entry.live.waiting.iter().any(|(x, _)| x == w) || t.agent_of(*w).is_some_and(|a| a.status == agent::AgentStatus::Working))
            .collect()
    }

    /// Subagents whose agent is gone (paused, closed, ended without
    /// saying): not at work any more.
    fn end_orphans(&mut self, task: &Path, cx: &mut Context<Self>) {
        let Some(entry) = self.entry_mut(task) else { return };
        if !entry.live.children.iter().any(|r| r.state == ChildState::Running) {
            return;
        }
        let view = entry.live.view.clone();
        let gone = |who: Who| match &view {
            None => true,
            Some(view) => match who {
                Who::Question(n) if entry.questions.iter().all(|q| q.id != n || q.closed != 0) => true,
                who => view.read(cx).agent_of(who).is_none_or(|a| a.status == agent::AgentStatus::Exited),
            },
        };
        let orphans: Vec<Who> = entry.live.children.iter().filter(|r| r.state == ChildState::Running).map(|r| r.who).filter(|w| gone(*w)).collect();
        if orphans.is_empty() {
            return;
        }
        entry.live.waiting.retain(|(w, _)| !orphans.contains(w));
        for row in entry.live.children.iter_mut().filter(|r| r.state == ChildState::Running && orphans.contains(&r.who)) {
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
                let codex_works = |who: Who, profile: &str| profiles.iter().any(|p| p == profile) && t.live.view.as_ref().is_some_and(|v| v.read(cx).agent_of(who).is_some_and(|a| a.status == agent::AgentStatus::Working));
                t.live.children.iter().any(|r| r.state == ChildState::Running)
                    || (!crate::hosts::is_remote(&t.path)
                        && (t.sessions.last().is_some_and(|s| codex_works(Who::Main, &s.profile)) || t.questions.iter().filter(|q| q.closed == 0).any(|q| codex_works(Who::Question(q.id), &q.profile))))
            })
            .map(|t| t.path.clone())
            .collect()
    }

    pub(super) fn watch_children(&mut self, cx: &mut Context<Self>) {
        let any = !self.watched(cx).is_empty();
        if !any {
            self.polling.children_poll = Task::ready(());
            self.polling.children_polling = false;
            return;
        }
        if self.polling.children_polling {
            return;
        }
        self.polling.children_polling = true;
        self.polling.children_poll = cx.spawn(async move |this, cx| {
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
                            this.polling.children_polling = false;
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
        self.projects[pi].tasks[ti].live.children.iter().filter(|r| r.who == who).collect()
    }

    /// Opens a subagent's transcript in its task.
    pub fn open_child(&mut self, task: &Path, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.entry_mut(task).and_then(|e| e.live.children.iter().find(|r| r.child.id == id).cloned()) else { return };
        self.switch_for_tab(task, window, cx);
        if let Some(view) = self.entry_mut(task).and_then(|e| e.live.view.clone()) {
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

/// Subagents' files read again while some are at work.
pub(super) struct Polling {
    /// Reads them again while some are at work.
    pub(super) children_poll: Task<()>,
    pub(super) children_polling: bool,
}

impl Default for Polling {
    fn default() -> Self {
        Self {
            children_poll: Task::ready(()),
            children_polling: Default::default(),
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
