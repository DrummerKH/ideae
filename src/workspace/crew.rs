//! Agents a task's agent starts through ideae's MCP server: a subagent
//! beside it in its worktree, asked a question (it can only read, so it
//! starts at once; of a linked project, beside that one's main thread), or
//! a task of its own, which the user allows first.
//! The agent gets an id at once and waits for what that one says with
//! `wait_for`, as long as it likes, in calls of a few minutes each; a
//! task's work it reads with `agent_changes`.
//!
//! A question's agent of the task proposes tasks too, under the task, and
//! reaches only those it started: it shares the task's folder and token, and
//! is told apart by its tag. None of them starts agents of its own: not a
//! question an agent asked, not the agent of a task an agent started. Their
//! ids are kept in the state, the latest hundred: an agent resumed after a
//! restart can still wait for them.

use super::*;
use std::collections::HashMap;
use crate::agent::AgentStatus;
use crate::mcp::{Answer, Request};
use crate::task::{AgentState, Who};

/// Agents one task's agent has at work at once, at most.
const MOST: usize = 4;
/// How long a `wait_for` waits, unless told; at most.
const WAIT: u64 = 300;
const WAIT_MOST: u64 = 600;

#[derive(Clone, PartialEq)]
enum Child {
    /// Being asked: its number comes once its agent is set up.
    Asking,
    Question { main: PathBuf, n: u32 },
    /// Waiting for the user to allow it, in Needs you.
    Proposed(Proposal),
    Task(PathBuf),
    Declined,
    /// It could not be started: why.
    Failed(String),
}

/// A task an agent proposes, or a question to the agent of a project not
/// linked with its own: what waits for the user to allow it.
#[derive(Clone, PartialEq, Default)]
struct Proposal {
    title: String,
    /// What its agent is told: the task's prompt, or the question.
    prompt: String,
    /// The project it is for, by its path; none, the asking task's own.
    project: Option<PathBuf>,
    /// That project not linked with the asking one: allowed, linked too, unless only this once.
    link: bool,
    /// A question to that project's agent, asked with its asker's conversation when `context`; else a task.
    question: bool,
    context: bool,
}

/// What the user answered a proposal.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Allow {
    No,
    Once,
    /// Its project linked with the asking one too.
    AndLink,
}

/// Where an agent's `ask_agent` or `start_task` goes: its own project, a linked one, or one to link first.
enum Target {
    Here(usize),
    Linked(usize),
    Unlinked(usize),
}

struct Started {
    parent: PathBuf,
    /// A question's agent of `parent` that started it (its tag); none, the task's own.
    by: Option<String>,
    child: Child,
    /// When it was last told something: what it says after that is its
    /// answer. None when known from the state, after a restart: what it said
    /// last is its answer then.
    told: Option<std::time::Instant>,
    /// A chat's question closed once answered: all it said.
    whole: Option<String>,
}

#[derive(Default)]
pub struct Crew {
    next: u32,
    started: HashMap<u32, Started>,
    /// Projects a task's agent named that the user would not link, by name: not asked again.
    refused: std::collections::HashSet<(PathBuf, String)>,
}

/// What one started is at, as `wait_for` tells it.
enum Now {
    Busy(String),
    Over(String),
}

impl Workspace {
    /// `ask_agent` of project `pi`'s agent, its id given (by the store; none: the window's own).
    #[allow(clippy::too_many_arguments)]
    fn ask_for_crew(&mut self, parent: PathBuf, pi: usize, question: String, with_context: bool, given: Option<u32>, answer: async_channel::Sender<Answer>, window: &mut Window, cx: &mut Context<Self>) {
        if self.find(&parent).is_none() {
            let _ = answer.try_send(Answer::error("This task is not open in ideae now."));
            return;
        }
        let id = self.crew.add(parent.clone(), None, Child::Asking, given);
        self.begin_question(id, parent, pi, question, with_context, window, cx);
        let _ = answer.try_send(Answer::ok(format!("Asked, as id {id}. wait_for with id {id} gives its answer.")));
    }

    /// The question of id `id` asked of a subagent of the task at `parent`;
    /// of another project `pi`, beside its main thread, told whose agent asks.
    #[allow(clippy::too_many_arguments)]
    fn begin_question(&mut self, id: u32, parent: PathBuf, pi: usize, question: String, with_context: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(started) = self.crew.started.get_mut(&id) {
            started.child = Child::Asking;
        }
        let question = match self.find(&parent) {
            Some((own, ti)) if own != pi => format!("Asked by the agent of the task «{}» in the project {}:\n\n{question}", self.projects[own].tasks[ti].label(), self.projects[own].name),
            _ => question,
        };
        let by = parent.clone();
        let then: questions::AskedThen = Box::new(move |this, main, n, _, cx| {
            if let Some(q) = n.and_then(|n| this.entry_mut(main).and_then(|e| e.questions.iter_mut().find(|q| q.id == n))) {
                q.asked_by = Some(by.clone());
            }
            if let (Some(n), true, Some(view)) = (n, by == main, this.view_of(main)) {
                view.update(cx, |t, cx| {
                    t.mark_subagent(n);
                    cx.notify();
                });
            }
            if let Some(started) = this.crew.started.get_mut(&id) {
                started.child = match n {
                    Some(n) => Child::Question { main: main.to_path_buf(), n },
                    None => Child::Failed("It could not be asked: no agent to ask it (ideae: Settings → Agents).".into()),
                };
                started.told = Some(std::time::Instant::now());
            }
            cx.notify();
        });
        self.ask_for_agent(&parent, pi, question, with_context, then, window, cx);
        self.save_later(cx);
    }

    /// A question about to be closed: all its chat said, for the agent that asked.
    pub(super) fn keep_whole_answer(&mut self, path: &Path, n: u32, cx: &App) {
        let said = self.view_of(path).and_then(|v| v.read(cx).chat_said(Who::Question(n), cx));
        for started in self.crew.started.values_mut() {
            if matches!(&started.child, Child::Question { main, n: of } if main == path && *of == n) {
                started.whole = said.clone();
            }
        }
    }

    /// Where all that the agent of id `id` said last is.
    fn whole_of(&self, id: u32, cx: &App) -> Option<Whole> {
        let started = self.crew.started.get(&id)?;
        let (path, who) = match &started.child {
            Child::Question { main, n } => (main, Who::Question(*n)),
            Child::Task(path) => (path, Who::Main),
            _ => return None,
        };
        if let Some(said) = started.whole.clone().or_else(|| self.view_of(path)?.read(cx).chat_said(who, cx)) {
            return Some(Whole::Said(said));
        }
        let entry = self.entry(path)?;
        let session = match who {
            Who::Main => entry.session_ref()?,
            Who::Question(n) => {
                let q = entry.questions.iter().find(|q| q.id == n)?;
                crate::agents::SessionRef { profile: crate::agents::profile_of(path, &q.profile)?, id: Some(q.session.clone()?) }
            }
        };
        (!session.profile.acp).then(|| Whole::Written(session, path.clone()))
    }

    /// One a task's agent started, from its step in the chat: in view.
    pub(super) fn show_started(&mut self, parent: &Path, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        match self.crew.started.get(&id).filter(|s| s.parent == parent).map(|s| s.child.clone()) {
            Some(Child::Question { main, n }) => match self.entry(&main).and_then(|e| e.questions.iter().find(|q| q.id == n)).map(|q| q.closed) {
                Some(0) => self.show_question(&main, n, window, cx),
                Some(_) => self.reopen_question(&main, n, window, cx),
                None => window.push_notification(Notification::info("It is gone: closed long ago."), cx),
            },
            Some(Child::Task(path)) => self.switch_for_tab(&path, window, cx),
            _ => window.push_notification(Notification::info("It is not there to be shown."), cx),
        }
    }

    /// Where an agent of the task at `parent` means by `project`: none, its own.
    fn target(&self, parent: &Path, project: Option<&str>) -> Result<Target, String> {
        let (pi, _) = self.find(parent).ok_or("This task is not open in ideae now.")?;
        let Some(name) = project else { return Ok(Target::Here(pi)) };
        if self.projects[pi].name.to_lowercase() == name.to_lowercase() {
            return Ok(Target::Here(pi));
        }
        // One that is not and one the user would not link are told alike: which projects there are is not told by it.
        let not_open = format!("No project called {name} is open to you: projects lists those that are, and the user can link another.");
        let several = || format!("Several projects are called {name}: the user links the one meant (Settings → the project → Linked projects).");
        let named = self.named(pi, name);
        // A linked one of the name wherever it is, before one of its space that is not.
        let linked: Vec<usize> = named.iter().copied().filter(|&b| self.is_linked(pi, b)).collect();
        match linked.as_slice() {
            [b] => return Ok(Target::Linked(*b)),
            [] => {}
            _ => return Err(several()),
        }
        if self.crew.refused.contains(&(parent.to_path_buf(), name.to_lowercase())) {
            return Err(not_open);
        }
        let space = &self.projects[pi].space;
        let near: Vec<usize> = named.iter().copied().filter(|&b| space.is_some() && &self.projects[b].space == space).collect();
        match if near.is_empty() { named.as_slice() } else { near.as_slice() } {
            [] => Err(not_open),
            [b] => Ok(Target::Unlinked(*b)),
            _ => Err(several()),
        }
    }

    /// `ask_agent`, `start_task`, `wait_for`, `tell_agent`, for the task whose
    /// worktree the request names (its token was checked).
    pub(super) fn on_crew(&mut self, request: Request, answer: async_channel::Sender<Answer>, window: &mut Window, cx: &mut Context<Self>) {
        let reply = |a: Answer| {
            let _ = answer.try_send(a);
        };
        let parent = request.root.clone();
        let text = |key: &str| request.args.get(key).and_then(serde_json::Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let id = request.args.get("id").and_then(serde_json::Value::as_u64).map(|id| id as u32);
        // Turned off since the agent started: its server still lists the tools.
        if !state::with_settings(|s| s.agents_start_agents) {
            return reply(Answer::error("The user has not allowed agents to start other agents (ideae: Settings → Agents)."));
        }
        // A question's agent shares its folder, and so its token, with the main thread's:
        // told apart by its tag, it reaches only what it started.
        let by = request.agent.clone();
        let mine = |s: &Started| s.parent == parent && s.by == by;
        match request.tool.as_str() {
            "ask_agent" if by.is_some() => reply(Answer::error("A question's agent cannot ask other agents; start_task proposes a task to the user.")),
            "ask_agent" => {
                let Some(question) = text("question") else { return reply(Answer::error("No question given.")) };
                if let Err(why) = self.may_start(&request, cx) {
                    return reply(Answer::error(why));
                }
                let target = match self.target(&parent, text("project").as_deref()) {
                    Ok(target) => target,
                    Err(why) => return reply(Answer::error(why)),
                };
                let with_context = request.args.get("with_my_context").and_then(serde_json::Value::as_bool).unwrap_or(false);
                // By its path across the wait: the list may change meanwhile.
                let (linked, there) = match target {
                    Target::Here(pi) | Target::Linked(pi) => (true, self.projects[pi].path.clone()),
                    Target::Unlinked(pi) => (false, self.projects[pi].path.clone()),
                };
                // A conversation is carried between folders of one machine, not to another.
                if with_context && !same_machine(&parent, &there) {
                    return reply(Answer::error("with_my_context reaches no project on another machine: ask without it, and put in the question what its agent needs to know."));
                }
                // Its id the machine's store's (another window's agents ask too), given off the UI thread.
                cx.spawn_in(window, async move |this, cx| {
                    let given = cx.background_spawn(async { crate::machine::reserve(None) }).await;
                    let _ = this.update_in(cx, |this, window, cx| match this.project_at(&there) {
                        None => {
                            let _ = answer.try_send(Answer::error("That project is no longer open in ideae."));
                        }
                        Some(pi) if linked => this.ask_for_crew(parent, pi, question, with_context, given, answer, window, cx),
                        Some(pi) => {
                            let (name, path) = (this.projects[pi].name.clone(), this.projects[pi].path.clone());
                            let proposal = Proposal { title: format!("Ask the agent of {name}"), prompt: question, project: Some(path), link: true, question: true, context: with_context };
                            let id = this.crew.add(parent.clone(), None, Child::Proposed(proposal), given);
                            this.tell_proposals(&parent, window, cx);
                            this.propose_task(&parent, &format!("a question to the agent of {name}"), window, cx);
                            this.save_later(cx);
                            let _ = answer.try_send(Answer::ok(format!(
                                "{name} is not linked with this project: the user is asked to let you ask, as id {id}. wait_for with id {id} tells whether it was allowed, and then its answer."
                            )));
                        }
                    });
                })
                .detach();
            }
            "projects" => match self.may_reach(&request) {
                Ok(()) => self.on_projects(request, answer, window, cx),
                Err(why) => reply(Answer::error(why)),
            },
            "start_task" => {
                let (Some(title), Some(prompt)) = (text("title"), text("prompt")) else { return reply(Answer::error("A title and a prompt are needed.")) };
                if let Err(why) = self.may_start(&request, cx) {
                    return reply(Answer::error(why));
                }
                let (project, link) = match self.target(&parent, text("project").as_deref()) {
                    Ok(Target::Here(_)) => (None, false),
                    Ok(Target::Linked(pi)) => (Some(self.projects[pi].path.clone()), false),
                    Ok(Target::Unlinked(pi)) => (Some(self.projects[pi].path.clone()), true),
                    Err(why) => return reply(Answer::error(why)),
                };
                cx.spawn_in(window, async move |this, cx| {
                    let given = cx.background_spawn(async { crate::machine::reserve(None) }).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        let proposal = Proposal { title: title.clone(), prompt, project, link, ..Default::default() };
                        let id = this.crew.add(parent.clone(), by, Child::Proposed(proposal), given);
                        this.tell_proposals(&parent, window, cx);
                        this.propose_task(&parent, &title, window, cx);
                        this.save_later(cx);
                        let _ = answer.try_send(Answer::ok(format!(
                            "Proposed to the user, as id {id}. wait_for with id {id} tells whether it was allowed, and then what its agent says when its turn ends."
                        )));
                    });
                })
                .detach();
            }
            "wait_for" => {
                let Some(id) = id.filter(|id| self.crew.started.get(id).is_some_and(mine)) else {
                    return reply(Answer::error("No agent of that id was started by this task's agent."));
                };
                let seconds = request.args.get("timeout_seconds").and_then(serde_json::Value::as_u64).unwrap_or(WAIT).clamp(1, WAIT_MOST);
                let until = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
                cx.spawn_in(window, async move |this, cx| {
                    loop {
                        let now = this.update(cx, |w, cx| w.child_now(id, cx)).ok().flatten();
                        let said = match now {
                            None => Answer::error("It is gone."),
                            Some(Now::Over(text)) => {
                                let whole = match this.update(cx, |w, cx| w.whole_of(id, cx)).ok().flatten() {
                                    Some(Whole::Written(session, root)) => cx.background_spawn(crate::procs::on_thread(move || session.last_answer(&root))).await,
                                    Some(Whole::Said(text)) => Some(text),
                                    None => None,
                                };
                                Answer::ok(whole_answer(text, whole))
                            }
                            Some(Now::Busy(doing)) if std::time::Instant::now() >= until => {
                                Answer::ok(format!("Still at it: {doing}. Call wait_for with id {id} again to wait longer."))
                            }
                            Some(Now::Busy(_)) if answer.is_closed() => return,
                            Some(Now::Busy(_)) => {
                                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                                continue;
                            }
                        };
                        let _ = answer.try_send(said);
                        return;
                    }
                })
                .detach();
            }
            "agent_changes" => {
                let Some(started) = id.and_then(|id| self.crew.started.get(&id)).filter(|s| mine(s)) else {
                    return reply(Answer::error("No agent of that id was started by this task's agent."));
                };
                let Child::Task(path) = started.child.clone() else {
                    return reply(Answer::error("Only a task changes files: a question only reads."));
                };
                let Some(base) = self.entry_mut(&path).map(|e| e.live.view.as_ref().and_then(|v| v.read(cx).base_ref().map(str::to_string))) else {
                    return reply(Answer::error("The task is gone: archived or deleted."));
                };
                cx.background_spawn(crate::procs::on_thread(move || {
                    let _ = answer.try_send(match changes_of(&path, base.as_deref().unwrap_or("origin/HEAD")) {
                        Ok(text) => Answer::ok(text),
                        Err(e) => Answer::error(e),
                    });
                }))
                .detach();
            }
            "tell_agent" => {
                let Some(message) = text("message") else { return reply(Answer::error("No message given.")) };
                let Some(started) = id.and_then(|id| self.crew.started.get(&id)).filter(|s| mine(s)) else {
                    return reply(Answer::error("No agent of that id was started by this task's agent."));
                };
                let told = match started.child.clone() {
                    Child::Question { main, n } if self.entry(&main).is_some_and(|e| !e.questions.iter().any(|q| q.id == n && q.closed == 0)) => {
                        return reply(Answer::error("It is closed: ask anew with ask_agent, and say what it needs to know."));
                    }
                    Child::Question { main, n } => self.entry_mut(&main).and_then(|e| e.live.view.clone()).map(|view| {
                        view.update(cx, |t, cx| {
                            if t.question_asleep(n) {
                                t.show_question(n, window, cx);
                            }
                            t.queue_prompt_to(Who::Question(n), message, true, window, cx);
                        });
                        true
                    }),
                    // Asleep or not started, it is started and given the message once up;
                    // stopped, it is not there to take it.
                    Child::Task(path) => self.entry_mut(&path).and_then(|e| e.live.view.clone()).map(|view| {
                        view.update(cx, |t, cx| {
                            if t.agent_slept() {
                                t.wake_agent_now(window, cx);
                            }
                            match t.agent.status {
                                AgentStatus::Unknown => {
                                    t.queue_prompt(message, true, window, cx);
                                    true
                                }
                                _ => !matches!(t.message_agent(message, window, cx), crate::task::Told::Not),
                            }
                        })
                    }),
                    Child::Asking | Child::Proposed(_) => return reply(Answer::error("It has not started yet: wait_for first.")),
                    Child::Declined => return reply(Answer::error("The user declined it.")),
                    Child::Failed(why) => return reply(Answer::error(why)),
                };
                match told {
                    None => return reply(Answer::error("It is not open in ideae now.")),
                    Some(false) => return reply(Answer::error("Its agent has stopped: the user can start it again in its task.")),
                    Some(true) => {}
                }
                let asked = id.and_then(|id| self.crew.started.get_mut(&id)).and_then(|started| {
                    started.told = Some(std::time::Instant::now());
                    match &started.child {
                        Child::Question { main, n } => Some((main.clone(), *n)),
                        _ => None,
                    }
                });
                // The answer before is none to this, a restart between or not.
                if let Some(q) = asked.and_then(|(main, n)| self.entry_mut(&main).and_then(|e| e.questions.iter_mut().find(|q| q.id == n))) {
                    q.answer.clear();
                    self.save_later(cx);
                }
                reply(Answer::ok("Sent. wait_for gives its answer."));
            }
            other => reply(Answer::error(format!("ideae has no tool {other}"))),
        }
    }

    /// Only a task's own agent or one of its questions the user asked, not
    /// one an agent started, and not too many at work at once.
    fn may_start(&self, request: &Request, cx: &App) -> Result<(), String> {
        self.may_reach(request)?;
        let ids: Vec<u32> = self.crew.started.iter().filter(|(_, s)| s.parent == request.root).map(|(id, _)| *id).collect();
        let busy = ids.into_iter().filter(|id| matches!(self.child_now(*id, cx), Some(Now::Busy(_)))).count();
        if busy >= MOST {
            return Err(format!("{MOST} agents you started are at work already: wait for them first."));
        }
        Ok(())
    }

    /// Only a task's own agent or one of its questions the user asked, not one an agent started.
    fn may_reach(&self, request: &Request) -> Result<(), String> {
        let (pi, ti) = self.find(&request.root).ok_or("This task is not open in ideae now.")?;
        let entry = &self.projects[pi].tasks[ti];
        if entry.spawned_by.is_some() {
            return Err("An agent started by another agent cannot start more.".into());
        }
        if let Some(tag) = &request.agent {
            let question = entry.questions.iter().find(|q| Some(q.id) == question_of(tag)).ok_or("This question is not open in ideae now.")?;
            if question.asked_by.is_some() {
                return Err("An agent started by another agent cannot start more.".into());
            }
        }
        Ok(())
    }

    /// Told: the proposal waits in Needs you and over its agent's tab, where it is allowed or declined when you get
    /// to it; nothing comes over what you do.
    fn propose_task(&mut self, parent: &Path, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        let by = self.entry(parent).map(|t| t.label()).unwrap_or_default();
        let in_sight = self.entry(parent).and_then(|t| t.live.view.as_ref()).is_some_and(|v| v.read(cx).tab_ask_keys(PROPOSAL).iter().any(|key| v.read(cx).tab_ask_in_sight(key)));
        self.tell_waiting(parent, "A task proposed", format!("The agent of {by} asks to start a task: {title}. It waits in Needs you."), in_sight, window, cx);
    }

    /// The task at `root`'s proposals, as they are now, each a question over its agent's tab (`task::TabAsk`), answered
    /// there as in the list; one answered or gone taken away. A task out of view has its agent's tab put in front.
    pub(super) fn tell_proposals(&self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.entry(root).and_then(|t| t.live.view.clone()) else { return };
        // Each with the name of the project it is for, when another than its asker's.
        let mut proposals: Vec<(u32, Proposal, Option<String>)> = self
            .crew
            .started
            .iter()
            .filter(|(_, s)| s.parent == root)
            .filter_map(|(id, s)| match &s.child {
                Child::Proposed(p) => Some((*id, p.clone(), p.project.as_ref().map(|path| self.projects.iter().find(|b| &b.path == path).map_or_else(|| path.display().to_string(), |b| b.name.clone())))),
                _ => None,
            })
            .collect();
        proposals.sort_by_key(|p| p.0);
        // Over the tab of the agent that proposed it: a question's, or the task's own.
        let by: HashMap<u32, Who> = proposals.iter().map(|(id, _, _)| (*id, self.crew.started.get(id).and_then(|s| s.by.as_deref()).and_then(question_of).map_or(Who::Main, Who::Question))).collect();
        let who_of = move |id: u32| by.get(&id).copied().unwrap_or(Who::Main);
        let in_view = self.active.as_deref() == Some(root);
        let ws = cx.weak_entity();
        view.update(cx, |t, cx| {
            let keys: Vec<SharedString> = proposals.iter().map(|(id, _, _)| format!("{PROPOSAL}{id}").into()).collect();
            for there in t.tab_ask_keys(PROPOSAL) {
                if !keys.contains(&there) {
                    t.take_tab_ask(&there, cx);
                }
            }
            let new: Option<u32> = proposals.iter().zip(&keys).find(|(_, key)| !t.tab_ask_keys(key).contains(key)).map(|(p, _)| p.0);
            for ((id, proposal, project), key) in proposals.into_iter().zip(keys) {
                if t.tab_ask_keys(&key).contains(&key) {
                    continue;
                }
                let ws = ws.clone();
                let draw = Rc::new(move |_: &crate::task::TaskView, cx: &mut Context<crate::task::TaskView>| proposal_card(id, &proposal, project.as_deref(), ws.clone(), cx));
                t.put_tab_ask(crate::task::TabAsk { key, who: who_of(id), draw }, cx);
            }
            if let Some(id) = new.filter(|_| !in_view) {
                t.front_for_ask(who_of(id), window, cx);
            }
        });
    }

    /// Told that what a task's agent asks waits in Needs you: in the window by a notice (none where the task is in
    /// view and `shows_itself` there), out of it by the system's; nothing while presenting without the task, all of
    /// that at the end.
    pub(super) fn tell_waiting(&mut self, root: &Path, title: &'static str, told: String, shows_itself: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.find(root).is_some_and(|(pi, ti)| !self.shows(pi, ti)) {
            self.hold_notice(root);
            return;
        }
        if window.is_window_active() {
            if !(shows_itself && self.active.as_deref() == Some(root)) {
                window.push_notification(Notification::info(told).title(title), cx);
            }
        } else if state::settings().notifications {
            let (tx, path) = (self.open_task_tx.clone(), root.to_path_buf());
            crate::desktop::notify_with(title, &told, move || {
                let _ = tx.send_blocking((path, None));
            });
        }
    }

    /// Tasks proposed by agents, and questions to the agents of projects not
    /// linked yet, waiting for an answer: id, whose agent, title (with its
    /// project's name, another's), prompt.
    pub(crate) fn proposals(&self) -> Vec<(u32, PathBuf, String, String)> {
        let mut all: Vec<_> = self
            .crew
            .started
            .iter()
            .filter_map(|(id, s)| match &s.child {
                Child::Proposed(p) => {
                    let there = p.project.as_ref().filter(|_| !p.question).and_then(|path| self.projects.iter().find(|b| &b.path == path));
                    let title = there.map_or_else(|| p.title.clone(), |b| format!("{}: {}", b.name, p.title));
                    Some((*id, s.parent.clone(), title, p.prompt.clone()))
                }
                _ => None,
            })
            .collect();
        all.sort_by_key(|p| p.0);
        all
    }

    /// Allowed, the task is made out of view, its agent sent the prompt; or
    /// the question asked. Start in a list allows it this once.
    pub(crate) fn answer_proposal(&mut self, id: u32, allowed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.answer_proposal_as(id, if allowed { Allow::Once } else { Allow::No }, window, cx);
    }

    /// As [`Self::answer_proposal`]; `AndLink`, its project is linked with the asking one too.
    pub(crate) fn answer_proposal_as(&mut self, id: u32, allow: Allow, window: &mut Window, cx: &mut Context<Self>) {
        let Some(started) = self.crew.started.get(&id) else { return };
        let Child::Proposed(p) = started.child.clone() else { return };
        let parent = started.parent.clone();
        let asker = self.find(&parent).map(|(pi, _)| pi);
        let there = match &p.project {
            Some(path) => self.projects.iter().position(|b| &b.path == path),
            None => asker,
        };
        if allow == Allow::No && p.link {
            // Not asked again for this task, by that name.
            if let Some(bi) = there {
                self.crew.refused.insert((parent.clone(), self.projects[bi].name.to_lowercase()));
            }
        }
        if let (Allow::AndLink, Some(a), Some(b)) = (allow, asker, there) {
            self.link_projects(a, b, cx);
        }
        let child = match (allow, there) {
            (Allow::No, _) => Child::Declined,
            (_, None) => Child::Failed("Its project is gone from ideae.".into()),
            (_, Some(pi)) if p.question => {
                self.begin_question(id, parent.clone(), pi, p.prompt, p.context, window, cx);
                self.tell_proposals(&parent, window, cx);
                cx.notify();
                return;
            }
            (_, Some(pi)) => {
                // Another project's: told whose agent asked for it, which follows its work.
                let prompt = match self.find(&parent) {
                    Some((own, ti)) if own != pi => format!(
                        "The agent of the task «{}» in the project {} asked for this task and follows your work: what you say at the end of a turn goes to it.\n\n{}",
                        self.projects[own].tasks[ti].label(),
                        self.projects[own].name,
                        p.prompt
                    ),
                    _ => p.prompt,
                };
                let before = self.projects[pi].tasks.len();
                // Sent: its agent's task, nobody to press Enter.
                self.made_aside = true;
                self.create_worktree_task(pi, p.title, prompt, vec![String::new()], Vec::new(), true, Vec::new(), window, cx);
                self.made_aside = false;
                match self.projects[pi].tasks.get_mut(before) {
                    Some(entry) => {
                        entry.spawned_by = Some(parent.clone());
                        Child::Task(entry.path.clone())
                    }
                    None => Child::Declined,
                }
            }
        };
        if let Some(started) = self.crew.started.get_mut(&id) {
            started.child = child;
            started.told = Some(std::time::Instant::now());
        }
        self.tell_proposals(&parent, window, cx);
        self.save_later(cx);
        cx.notify();
    }

    /// Pause or Archive of a task whose agent started tasks: asked first
    /// whether they go too (they would run on with nobody asking for them).
    pub(crate) fn end_with_children(&mut self, path: &Path, archive: bool, window: &mut Window, cx: &mut Context<Self>) {
        let end = move |w: &mut Self, p: &Path, window: &mut Window, cx: &mut Context<Self>| if archive { w.archive_task(p, window, cx) } else { w.close_task(p, window, cx) };
        let children: Vec<PathBuf> = self
            .projects
            .iter()
            .flat_map(|p| &p.tasks)
            .filter(|t| t.spawned_by.as_deref() == Some(path) && t.live.busy.is_none() && (archive || t.live.view.is_some()))
            .map(|t| t.path.clone())
            .collect();
        // Archive asks of an agent at work already (one waiting for its subagents is).
        let working = if archive { 0 } else { self.entry_mut(path).map_or(0, |e| e.live.children.iter().filter(|r| r.state == crate::workspace::children::ChildState::Running).count()) };
        if children.is_empty() && working > 0 {
            let (this, path) = (cx.weak_entity(), path.to_path_buf());
            let title = format!("Pause while {}?", if working == 1 { "a subagent works".to_string() } else { format!("{working} subagents work") });
            let ask = crate::dialogs::Ask::new(title, "Pause", crate::dialogs::Danger::No).told("Its agent started them for parts of its work. They stop with it; what they did so far stays in the worktree.");
            crate::dialogs::confirm(window, cx, this, ask, move |w, window, cx| end(w, &path, window, cx));
            return;
        }
        if children.is_empty() {
            return end(self, path, window, cx);
        }
        let (verb, n) = (if archive { "Archive" } else { "Pause" }, children.len());
        let this = cx.weak_entity();
        let path = path.to_path_buf();
        let title = format!("{verb} the {} its agent started too?", if n == 1 { "task".to_string() } else { format!("{n} tasks") });
        let ask = crate::dialogs::Ask::new(title, format!("{verb} them too"), crate::dialogs::Danger::No)
            .told("They were started for this task's work. Left alone, they go on as tasks of their own.")
            .cancel("Only this one");
        let alone = path.clone();
        crate::dialogs::confirm_or(
            window,
            cx,
            this,
            ask,
            move |w, window, cx| {
                for child in &children {
                    end(w, child, window, cx);
                }
                end(w, &path, window, cx);
            },
            move |w, window, cx| end(w, &alone, window, cx),
        );
    }

    fn child_now(&self, id: u32, cx: &App) -> Option<Now> {
        let started = self.crew.started.get(&id)?;
        Some(match started.child.clone() {
            Child::Asking => Now::Busy("being set up".into()),
            Child::Proposed(_) => Now::Busy("waiting for the user to allow it".into()),
            Child::Declined => Now::Over("The user declined it.".into()),
            Child::Failed(why) => Now::Over(why),
            Child::Question { main, n } => {
                let (pi, ti) = self.find(&main)?;
                let entry = &self.projects[pi].tasks[ti];
                let kept = match entry.questions.iter().find(|q| q.id == n) {
                    Some(q) if q.closed == 0 => q,
                    // Closed once answered, as the user went on; closed at a later message, that has no answer.
                    Some(q) if !q.answer.is_empty() => return Some(Now::Over(q.answer.clone())),
                    _ => return Some(Now::Over("The user closed this question.".into())),
                };
                // After a restart its answer is the one kept, its agent maybe not running.
                let answered = (started.told.is_none() && !kept.answer.is_empty()).then(|| kept.answer.clone());
                let agent = entry.live.view.as_ref().and_then(|v| v.read(cx).questions.iter().find(|q| q.id == n).map(|q| (state_of(&q.agent, started.told), q.agent.status.clone())));
                match (agent, answered) {
                    // At work on something told before: not the answer kept.
                    (Some((now, AgentStatus::Working | AgentStatus::NeedsInput(_))), _) => now,
                    (Some((Now::Busy(_), _)), Some(answer)) | (None, Some(answer)) => Now::Over(answer),
                    (Some((now, _)), _) => now,
                    (None, None) => Now::Busy("not running now".into()),
                }
            }
            Child::Task(path) => {
                let Some((pi, ti)) = self.find(&path) else { return Some(Now::Over("The task is gone: archived or deleted.".into())) };
                let entry = &self.projects[pi].tasks[ti];
                match &entry.live.view {
                    Some(view) if entry.live.busy.is_none() => state_of(&view.read(cx).agent, started.told),
                    None if entry.live.busy.is_none() => Now::Over("Its task is paused; agent_changes shows its work.".into()),
                    _ => Now::Busy("its worktree being made".into()),
                }
            }
        })
    }
}

impl Crew {
    /// As kept in the state: one being asked is not, it has no number yet.
    pub fn records(&self) -> Vec<state::CrewRecord> {
        let mut all: Vec<state::CrewRecord> = self
            .started
            .iter()
            .filter_map(|(&id, s)| {
                let record = state::CrewRecord { id, parent: s.parent.clone(), by: s.by.clone(), ..Default::default() };
                Some(match &s.child {
                    Child::Asking | Child::Failed(_) => return None,
                    Child::Question { main, n } => state::CrewRecord { kind: "question".into(), path: Some(main.clone()), n: *n, ..record },
                    // Another project's, or a question: a kind an older build sharing the store skips, not one it would start here.
                    Child::Proposed(p) => state::CrewRecord {
                        kind: if p.project.is_some() || p.question { "proposed_in" } else { "proposed" }.into(),
                        title: p.title.clone(),
                        prompt: p.prompt.clone(),
                        project: p.project.clone(),
                        link: p.link,
                        question: p.question,
                        context: p.context,
                        ..record
                    },
                    Child::Task(path) => state::CrewRecord { kind: "task".into(), path: Some(path.clone()), ..record },
                    Child::Declined => state::CrewRecord { kind: "declined".into(), ..record },
                })
            })
            .collect();
        all.sort_by_key(|r| r.id);
        let old = all.len().saturating_sub(100);
        all.drain(..old);
        all
    }

    pub fn from_records(records: &[state::CrewRecord]) -> Self {
        let mut crew = Crew::default();
        for r in records {
            let child = match (r.kind.as_str(), &r.path) {
                ("question", Some(main)) => Child::Question { main: main.clone(), n: r.n },
                ("task", Some(path)) => Child::Task(path.clone()),
                ("proposed" | "proposed_in", _) => Child::Proposed(Proposal { title: r.title.clone(), prompt: r.prompt.clone(), project: r.project.clone(), link: r.link, question: r.question, context: r.context }),
                ("declined", _) => Child::Declined,
                _ => continue,
            };
            crew.started.insert(r.id, Started { parent: r.parent.clone(), by: r.by.clone(), child, told: None, whole: None });
            crew.next = crew.next.max(r.id);
        }
        crew
    }

    /// `given`: its id, by the machine's store; none, the next of this window's.
    fn add(&mut self, parent: PathBuf, by: Option<String>, child: Child, given: Option<u32>) -> u32 {
        // Ids go on from the highest kept, never given twice.
        let id = given.filter(|id| !self.started.contains_key(id)).unwrap_or(self.next + 1);
        self.next = self.next.max(id);
        self.started.insert(id, Started { parent, by, child, told: Some(std::time::Instant::now()), whole: None });
        id
    }

    /// The records another window keeps (by way of the store): theirs in;
    /// this window's own kept that are under way (being asked), not yet
    /// brought to the store (not in `before`, what it had of the store) or
    /// changed here since (a proposal allowed, not yet brought).
    pub fn take_in(&mut self, records: &[state::CrewRecord], before: &[state::CrewRecord]) {
        let theirs = Crew::from_records(records);
        let mine: std::collections::HashMap<u32, state::CrewRecord> = self.records().into_iter().map(|r| (r.id, r)).collect();
        let had = |id: &u32| before.iter().find(|r| r.id == *id);
        let changed_here = |id: &u32| mine.get(id).is_some_and(|m| had(id) != Some(m));
        self.started.retain(|id, s| theirs.started.contains_key(id) || matches!(s.child, Child::Asking | Child::Failed(_)) || had(id).is_none() || changed_here(id));
        for (id, started) in theirs.started {
            if changed_here(&id) {
                continue;
            }
            let same = self.started.get(&id).is_some_and(|m| m.parent == started.parent && m.by == started.by && m.child == started.child);
            if !same {
                self.started.insert(id, started);
            }
        }
        self.next = self.next.max(theirs.next);
    }
}

/// The question a tag names (`q-3`, as [`Who::tag`] gives it).
pub(super) fn question_of(tag: &str) -> Option<u32> {
    tag.strip_prefix("q-")?.parse().ok()
}

/// A task's commits since it left `base`, its diff against that point
/// (what is not committed too) and its new files; the diff cut to a size
/// an agent reads. Not on the UI thread.
fn changes_of(root: &Path, base: &str) -> Result<String, String> {
    const MOST: usize = 60_000;
    // Where the task is: on another machine, there.
    let git = |args: &[&str]| crate::git::git_ok(root, args);
    let fork = git(&["merge-base", "HEAD", base]).map(|s| s.trim().to_string()).unwrap_or_else(|_| "HEAD".into());
    let log = git(&["log", "--format=%h %s", &format!("{fork}..HEAD")])?;
    let stat = git(&["diff", "--stat", &fork])?;
    let diff = git(&["diff", &fork])?;
    let new = git(&["ls-files", "--others", "--exclude-standard"])?;
    let mut text = format!("Branch work since {base} ({fork:.10}), in {}:\n\nCommits:\n{}\n", root.display(), if log.trim().is_empty() { "none\n" } else { &log });
    text.push_str(&format!("Changed files:\n{}\n", if stat.trim().is_empty() { "none\n" } else { &stat }));
    if !new.trim().is_empty() {
        text.push_str(&format!("New files not added:\n{new}\n"));
    }
    if diff.chars().count() > MOST {
        text.push_str(&format!("The diff, its start (read the files for the rest):\n{}\n", diff.chars().take(MOST).collect::<String>()));
    } else if !diff.is_empty() {
        text.push_str(&format!("The diff:\n{diff}"));
    }
    Ok(text)
}

/// Its turn over since it was last told something, or a question for the
/// user: what it said. Else what it is doing. Known from the state (`told`
/// none), a turn over is the last one.
/// Where all of an answer is; a row keeps its start alone, made plain.
enum Whole {
    Said(String),
    /// In its transcript: this session of that folder's.
    Written(crate::agents::SessionRef, PathBuf),
}

/// `whole` when it is what `shown` is the start of, else `shown`, said to be cut if it is.
fn whole_answer(shown: String, whole: Option<String>) -> String {
    let start: String = shown.trim_end_matches('…').chars().take(60).collect();
    let same = |w: &String| w.trim_start().starts_with(start.trim()) || crate::said::plain(w).starts_with(start.trim());
    match whole.filter(same) {
        Some(whole) => whole,
        None if shown.ends_with('…') => format!("{shown}\n\n[ideae has only the start of this answer: tell_agent or ask_agent for the rest.]"),
        None => shown,
    }
}

fn state_of(agent: &AgentState, told: Option<std::time::Instant>) -> Now {
    let said = |s: Option<&crate::said::Said>| s.map(|s| s.whole.to_string());
    match &agent.status {
        AgentStatus::NeedsInput(message) => Now::Over(format!("It asks the user: {}", said(agent.asks.as_ref()).unwrap_or_else(|| message.clone()))),
        AgentStatus::Done if told.is_none_or(|told| agent.heard_at.is_some_and(|at| at > told)) => {
            Now::Over(said(agent.said.as_ref()).unwrap_or_else(|| "It ended its turn without a word.".into()))
        }
        AgentStatus::Exited => Now::Over("Its agent has stopped.".into()),
        _ => Now::Busy(agent.doing.clone().unwrap_or_else(|| "at work".into())),
    }
}

#[cfg(test)]
#[path = "crew/tests/take_in.rs"]
mod take_in_tests;

#[cfg(all(test, unix))]
#[path = "crew/tests/crew.rs"]
mod tests;

/// The keys of proposals among the questions over a tab: `proposal-` and its id.
const PROPOSAL: &str = "proposal-";

/// A proposal over its agent's tab: what the new task is to be, or the
/// question to another project's agent; Start or Decline, and for a project
/// not linked yet, whether to link it or allow this once.
fn proposal_card(id: u32, p: &Proposal, project: Option<&str>, ws: WeakEntity<Workspace>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, mono, code_ground) = (theme.muted_foreground, theme.mono_font_family.clone(), theme.muted);
    let answer = move |allow: Allow| {
        let ws = ws.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = ws.update(cx, |w, cx| w.answer_proposal_as(id, allow, window, cx));
        }
    };
    let heading = match (project, p.question, p.link) {
        (Some(name), true, _) => format!("The agent asks to ask the agent of {name}, a project not linked with this one"),
        (Some(name), false, true) => format!("The agent proposes a task in {name}, a project not linked with this one"),
        (Some(name), false, false) => format!("The agent proposes a task in {name}"),
        (None, _, _) => "The agent proposes a task of its own".to_string(),
    };
    let told = match (p.question, p.link) {
        (true, _) => "Asked beside that project's main thread, its agent only reads, and its answer goes to this agent. Linked, both ways, agents of either ask the other's and propose tasks there from now on.",
        (false, true) => "Started, it is a task of that project: a new worktree and branch from its base, with an agent told this, whose answers go to this agent. Linked, both ways, agents of either ask the other's and propose tasks there from now on.",
        (false, false) => "Started, it is a task of its own: a new worktree and branch from the base, with an agent told this.",
    };
    let (once, linked) = if p.question { ("Only this question", "Link and ask") } else { ("Only this one", "Link and start") };
    let buttons = h_flex()
        .gap_2()
        .child(Button::new(("proposal-card-decline", id)).small().label("Decline").on_click(answer(Allow::No)))
        .when(p.link, |row| {
            row.child(Button::new(("proposal-card-once", id)).small().label(once).on_click(answer(Allow::Once)))
                .child(Button::new(("proposal-card-link", id)).small().primary().label(linked).on_click(answer(Allow::AndLink)))
        })
        .when(!p.link, |row| row.child(Button::new(("proposal-card-start", id)).small().primary().label("Start").on_click(answer(Allow::Once))));
    v_flex()
        .id(("proposal-card", id))
        .gap_2()
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(heading))
        .when(!p.question, |card| card.child(div().text_sm().child(p.title.clone())))
        .child(
            div()
                .id(("proposal-prompt", id))
                .max_h(px(240.))
                .overflow_y_scroll()
                .p_2()
                .rounded(px(4.))
                .bg(code_ground)
                .font_family(mono)
                .text_sm()
                .whitespace_normal()
                .child(crate::copying::text(("proposal-prompt-text", id), SharedString::from(p.prompt.clone()))),
        )
        .child(h_flex().gap_2().items_end().child(div().flex_1().min_w_0().text_xs().text_color(muted).child(told)).child(buttons))
        .into_any_element()
}

/// Whether two paths are of one machine: both here, or both of one host.
pub(super) fn same_machine(a: &Path, b: &Path) -> bool {
    crate::hosts::split(a).map(|(host, _)| host) == crate::hosts::split(b).map(|(host, _)| host)
}
