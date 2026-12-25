//! Choosing agents: which one a task, a variant or a project's new tasks
//! run, and a task carried on by another agent. Nothing of it shows while
//! there is one agent profile.

use std::{cell::RefCell, path::Path, rc::Rc};

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::Notification,
    v_flex,
};
use gpui_kit::*;

use super::Workspace;
use crate::task::Who;
use crate::{agents, state};

/// A button with the chosen agent's name; its menu has the others.
pub fn picker(id: impl Into<ElementId>, chosen: Rc<RefCell<String>>) -> impl IntoElement {
    picker_then(id, chosen, |_, _| {})
}

/// The same, `then` told when another agent is chosen.
pub fn picker_then(id: impl Into<ElementId>, chosen: Rc<RefCell<String>>, then: impl Fn(&mut Window, &mut App) + 'static) -> impl IntoElement {
    let profiles = state::with_settings(|s| s.agents.clone());
    let name = profiles.iter().find(|p| p.id == *chosen.borrow()).map_or_else(|| "Agent".to_string(), |p| p.name.clone());
    let then = Rc::new(then);
    Button::new(id).xsmall().outline().label(format!("{name} ▾")).tooltip("The agent that runs it").dropdown_menu(move |mut menu, _, _| {
        for profile in &profiles {
            let (id, chosen, then) = (profile.id.clone(), chosen.clone(), then.clone());
            let checked = *chosen.borrow() == id;
            menu = menu.item(PopupMenuItem::new(profile.name.clone()).checked(checked).on_click(move |_, window, cx| {
                let other = *chosen.borrow() != id;
                *chosen.borrow_mut() = id.clone();
                if other {
                    then(window, cx);
                }
                window.refresh();
            }));
        }
        menu
    })
}

/// An agent picked in the new-task dialog: its profile id, with a chat
/// agent's model for this task after a tab (`claude\tmodel=sonnet`).
pub fn pick_profile(pick: &str) -> String {
    pick.split('\t').next().unwrap_or_default().to_string()
}

pub fn pick_choices(pick: &str) -> Vec<(String, String)> {
    pick.split('\t').skip(1).filter_map(|c| c.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// The model a chat agent's new task starts with, when that agent has
/// shown its models before: none for one that has not, or a terminal one.
pub fn model_picker(id: impl Into<ElementId>, chosen: Rc<RefCell<String>>) -> Option<impl IntoElement> {
    let pick = chosen.borrow().clone();
    let profile = state::with_settings(|s| s.profile(&pick_profile(&pick)).cloned())?;
    let option = profile.offered.iter().find(|o| o.category == "model").filter(|_| profile.acp)?.clone();
    let picked = pick_choices(&pick).into_iter().find(|(k, _)| *k == option.id).map(|(_, v)| v);
    let usual = profile.choices.get(&option.id).cloned().unwrap_or_else(|| option.current.clone());
    let values = Rc::new(option.values.clone());
    let name_of = {
        let values = values.clone();
        move |value: &str| values.iter().find(|v| v.value == value).map_or(value.to_string(), |v| v.name.clone())
    };
    let label = match &picked {
        Some(value) => name_of(value),
        None => format!("{} (as last time)", name_of(&usual)),
    };
    let profile_id = profile.id.clone();
    Some(Button::new(id).xsmall().ghost().label(format!("{label} ▾")).tooltip("The model this task starts with; the agent's own default is what you chose last in its chat").dropdown_menu(move |mut menu, _, _| {
        menu = menu.scrollable(true).max_h(px(420.));
        let (as_before, chosen_before) = (profile_id.clone(), chosen.clone());
        menu = menu.item(PopupMenuItem::new(format!("As last time: {}", name_of(&usual))).checked(picked.is_none()).on_click(move |_, window, _| {
            *chosen_before.borrow_mut() = as_before.clone();
            window.refresh();
        }));
        menu = menu.separator();
        for value in values.iter() {
            let (chosen, set) = (chosen.clone(), format!("{}\t{}={}", profile_id, option.id, value.value));
            menu = menu.item(PopupMenuItem::new(value.name.clone()).checked(picked.as_deref() == Some(value.value.as_str())).on_click(move |_, window, _| {
                *chosen.borrow_mut() = set.clone();
                window.refresh();
            }));
        }
        menu
    }))
}

/// What the agent that carries a task on is told first: the task, what
/// the one before said last, and where to look for what was done.
pub fn handoff(title: &str, prompt: &str, before: &str, said: Option<&str>, base: Option<&str>) -> String {
    let mut text = format!(
        "You are continuing a task that another agent ({before}) started in this worktree; it has stopped. Its work so far is in this branch: read `git log` and `git diff {}` (and `git status` for what is not committed) to see what was done before you go on.\n\nThe task: {title}\n",
        base.unwrap_or("the branch's base")
    );
    if !prompt.trim().is_empty() && prompt.trim() != title.trim() {
        text.push_str(&format!("\nAs it was given:\n<task>\n{}\n</task>\n", prompt.trim()));
    }
    if let Some(said) = said.map(str::trim).filter(|s| !s.is_empty()) {
        text.push_str(&format!("\nWhat {before} said last:\n<previous>\n{said}\n</previous>\n"));
    }
    text.push_str("\nCarry on from where it stopped; say first, in a few lines, what you found done and what is left.");
    text
}

/// The same for a question: what was asked, and where the conversation so
/// far is, there being no work in git to read it from.
fn question_handoff(q: &state::QuestionState, before: &str, said: Option<&str>, conversation: Option<&str>) -> String {
    let mut text = format!("You are taking over a question that another agent ({before}) was answering in this folder; it has stopped.\n\nThe question: {}\n", q.title);
    if !q.prompt.trim().is_empty() {
        let cut = if q.prompt.chars().count() >= super::questions::ASKED_KEPT { " (its start)" } else { "" };
        text.push_str(&format!("\nAs it was asked{cut}:\n<question>\n{}\n</question>\n", q.prompt.trim()));
    }
    if let Some(file) = conversation {
        text.push_str(&format!("\nThe whole conversation so far is in {file}: read what you need of it.\n"));
    }
    if let Some(said) = said.map(str::trim).filter(|s| !s.is_empty()) {
        text.push_str(&format!("\nWhat {before} said last:\n<previous>\n{said}\n</previous>\n"));
    }
    text.push_str("\nIf it is not answered yet, answer it. If it is, say in a line or two where it stands, and wait for what you are asked next.");
    text
}

/// A file the next agent can read a question's conversation in: the
/// agent's own, else a chat's written out into the folder's `.ideae/in/`.
/// Not for the UI thread.
fn conversation_file(root: &Path, who: &agents::SessionRef, n: u32) -> Option<String> {
    if let Some(file) = who.id.as_ref().and_then(|_| who.own_transcript(root)) {
        return Some(file.display().to_string());
    }
    if !who.profile.acp {
        return None;
    }
    let journal = crate::hostfs::read(&crate::acp::journal_found(root, Who::Question(n).tag().as_deref())).ok()?;
    let text = crate::acp::told_as_text(&String::from_utf8_lossy(&journal))?;
    crate::attach::write(root, &[crate::attach::Attachment::text(format!("question-{n}.md"), text)]).0.pop()
}

impl Workspace {
    /// The agent new tasks of a project run, by profile id: its own
    /// choice, else its space's, else the default.
    pub fn project_agent(&self, pi: usize) -> String {
        let chosen = self.projects.get(pi).map(|p| p.values().agent.clone());
        state::with_settings(|s| chosen.filter(|id| s.profile(id).is_some()).or_else(|| s.default_profile().map(|p| p.id.clone())).unwrap_or_default())
    }

    /// The project's own choice of agent; none for its space's or the default.
    pub fn set_project_agent(&mut self, pi: usize, agent: Option<String>, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get(pi) else { return };
        let settings = crate::layers::Overrides { agent, ..p.settings.clone() };
        self.set_project_settings(pi, settings, cx);
    }

    /// The agent a new task of the project gets where the project is: on another machine, of the profiles there.
    /// Empty for the window's own (`--agent`), as its tasks' profile has it.
    pub fn usual_agent(&self, pi: usize) -> String {
        if self.agent_override.is_some() {
            return String::new();
        }
        let Some(p) = self.projects.get(pi) else { return String::new() };
        if !crate::hosts::is_remote(&p.path) {
            return self.project_agent(pi);
        }
        let (all, default) = agents::profiles_for(&p.path);
        agents::resolve(&all, &[], Some(&p.values().agent), &default).map(|p| p.id.clone()).unwrap_or_default()
    }

    /// Whether a task's row shows the mark of the agent it runs, `id`: as Settings has it, by default where it is
    /// not the project's usual one, or its variants run different ones.
    pub fn marks_agent(&self, pi: usize, ti: usize, id: &str, cx: &App) -> bool {
        let set = state::with_settings(|s| match s.agent_marks.as_str() {
            "always" => Some(true),
            "never" => Some(false),
            _ => None,
        });
        if let Some(shown) = set {
            return shown;
        }
        let usual = self.usual_agent(pi);
        // The window's own agent runs in every task: nothing to tell apart.
        if usual.is_empty() {
            return false;
        }
        if id != usual {
            return true;
        }
        let Some(t) = self.projects.get(pi).and_then(|p| p.tasks.get(ti)) else { return false };
        self.members(&t.group).into_iter().any(|(pi, ti)| self.task_profile_at(pi, ti, cx).is_some_and(|p| p.id != id))
    }

    /// Which agent a task runs now.
    pub fn task_profile(&self, path: &Path, cx: &App) -> Option<agents::Profile> {
        let (pi, ti) = self.find(path)?;
        self.task_profile_at(pi, ti, cx)
    }

    /// As `task_profile`, for a row the list has in hand.
    pub fn task_profile_at(&self, pi: usize, ti: usize, cx: &App) -> Option<agents::Profile> {
        let t = self.projects.get(pi)?.tasks.get(ti)?;
        if let Some(launch) = t.live.view.as_ref().and_then(|v| v.read(cx).agent.launch.clone()) {
            return Some(agents::as_now_marked(&t.path, launch.profile));
        }
        let last = t.sessions.last().map(|s| s.profile.clone()).unwrap_or_default();
        let project = self.projects[pi].values().agent.clone();
        let (all, default) = agents::profiles_for(&t.path);
        agents::resolve(&all, &[&last, &t.agent], Some(&project), &default).cloned()
    }

    fn open_question(&self, path: &Path, n: u32) -> Option<&state::QuestionState> {
        self.entry(path)?.questions.iter().find(|q| q.id == n && q.closed == 0)
    }

    /// Which agent `who` of a task is now.
    fn agent_profile(&self, path: &Path, who: Who, cx: &App) -> Option<agents::Profile> {
        let Who::Question(n) = who else { return self.task_profile(path, cx) };
        let launched = self.view_of(path).and_then(|v| v.read(cx).agent_of(who).and_then(|a| a.launch.as_ref().map(|l| l.profile.clone())));
        launched.or_else(|| agents::profile_of(path, &self.open_question(path, n)?.profile))
    }

    /// Asks which agent carries the task, or one of its questions, on.
    pub fn continue_with_dialog(&mut self, path: &Path, who: Who, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.agent_profile(path, who, cx);
        let others: Vec<agents::Profile> = state::with_settings(|s| s.agents.iter().filter(|p| Some(&p.id) != current.as_ref().map(|c| &c.id)).cloned().collect());
        // The profiles that can go on with the session itself.
        let session = self.agent_session(path, who, cx);
        let same: std::collections::HashSet<String> = others.iter().filter(|p| session.is_some() && current.as_ref().is_some_and(|c| agents::shares_sessions(c, p))).map(|p| p.id.clone()).collect();
        if others.is_empty() {
            return;
        }
        let chosen = Rc::new(RefCell::new(others[0].id.clone()));
        let (this, path) = (cx.weak_entity(), path.to_path_buf());
        let now = current.map_or_else(|| "No agent".to_string(), |c| c.name);
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let (chosen, this, path, now, same) = (chosen.clone(), this.clone(), path.clone(), now.clone(), same.clone());
            let picked = chosen.clone();
            dialog
                .title("Continue with another agent")
                .w(px(560.))
                .content(move |content, _, _| {
                    let native = same.contains(chosen.borrow().as_str());
                    content.child(
                        v_flex()
                            .gap_3()
                            .child(h_flex().gap_2().items_center().child(div().text_sm().child(format!("{now} stops; carrying on:"))).child(picker("continue-with", chosen.clone())))
                            .child(div().text_xs().text_color(muted).child(if native {
                                "The same agent, as a chat or in a terminal: it goes on with the same session, the whole conversation in its memory. If it cannot load it, it starts anew and is told where the work stands."
                            } else if who != Who::Main {
                                "The new agent starts a session of its own in the same folder. It is told the question, what the one before said last, and where to read their conversation. The question keeps its place."
                            } else {
                                "The new agent starts a session of its own in the same worktree. It is told the task, what the one before said last, and that git log and git diff show what was done. The earlier session stays recorded with the task."
                            })),
                    )
                })
                .footer(h_flex().justify_end().child(Button::new("continue-with-start").primary().label("Continue").on_click(move |_, window, cx| {
                    let id = picked.borrow().clone();
                    window.close_dialog(cx);
                    let _ = this.update(cx, |w, cx| w.continue_with(&path, who, &id, window, cx));
                })))
        });
    }

    /// The session an agent of the task runs, when it is known.
    fn agent_session(&self, path: &Path, who: Who, cx: &App) -> Option<String> {
        let launched = self.view_of(path).and_then(|v| v.read(cx).agent_of(who).and_then(|a| a.launch.as_ref().and_then(|l| l.session_id())));
        launched.or_else(|| match who {
            Who::Main => self.entry(path)?.sessions.last().and_then(|s| s.id.clone()),
            Who::Question(n) => self.open_question(path, n)?.session.clone(),
        })
    }

    /// Stops the agent `who` of a task and starts the profile `id` in its
    /// place, in a new session, told where the work or the question stands.
    pub fn continue_with(&mut self, path: &Path, who: Who, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = agents::profile_of(path, id) else { return };
        // On a host not connected yet: nothing is changed before its agent can start.
        if self.view_of(path).is_none() && self.waits_for_host(path, window, cx) {
            window.push_notification(Notification::info("Its host is being connected: choose the agent again once it is.".to_string()), cx);
            return;
        }
        let before = self.agent_profile(path, who, cx);
        let session = self.agent_session(path, who, cx);
        // The same agent's session, gone on with rather than told about.
        let resume = session.clone().filter(|_| before.as_ref().is_some_and(|b| agents::shares_sessions(b, &profile)));
        let Some(t) = self.entry(path) else { return };
        let question = match who {
            Who::Main => None,
            Who::Question(n) => match self.open_question(path, n) {
                Some(q) => Some(q.clone()),
                None => return,
            },
        };
        let (title, prompt, base) = (t.label(), t.prompt.clone(), Some(t.base.clone()).filter(|b| !b.is_empty()));
        let said = t.live.view.as_ref().and_then(|v| v.read(cx).agent_of(who)?.said.as_ref().map(|s| s.whole.to_string()));
        let from = match who {
            Who::Main => t.session_ref(),
            Who::Question(_) => before.clone().map(|profile| agents::SessionRef { profile, id: session }),
        };
        let unasked = question.is_none() && !t.group.is_empty();
        let before_name = before.map_or_else(|| "another agent".to_string(), |p| p.name);
        let root = path.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let text = {
                let root = root.clone();
                cx.background_spawn(async move {
                    // Its last words: as heard, else from its session's file.
                    // A question's only by its id: the latest in the folder is another's.
                    let said = said.or_else(|| from.as_ref().filter(|from| question.is_none() || from.id.is_some()).and_then(|from| from.last_answer(&root)));
                    match &question {
                        Some(q) => {
                            let said = said.or_else(|| Some(q.answer.clone()));
                            let file = from.as_ref().and_then(|from| conversation_file(&root, from, q.id));
                            question_handoff(q, &before_name, said.as_deref(), file.as_deref())
                        }
                        None => handoff(&title, &prompt, &before_name, said.as_deref(), base.as_deref()),
                    }
                })
                .await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let (session, start) = match resume.clone() {
                    Some(id) => (Some(id.clone()), agents::Start::Resume(id)),
                    None => {
                        let session = profile.adapter().chooses_session_id().then(agents::uuid);
                        (session.clone(), agents::Start::New(session))
                    }
                };
                let resumed = resume.is_some();
                let launch = agents::Launch { unasked, aside: who != Who::Main, ..agents::Launch::new(profile.clone(), start, crate::hosts::split(&root).map(|(host, _)| host)) };
                let Some(view) = (match who {
                    Who::Main => this.hand_task(&root, &profile, session, resumed, window, cx),
                    Who::Question(n) => this.hand_question(&root, n, &launch, session, window, cx),
                }) else {
                    return;
                };
                // A task loaded just now starts with it already; a question of one may still run its agent of before in the daemon.
                let fresh = who != Who::Main || view.read(cx).agent.launch.as_ref() != Some(&launch);
                // Told once it is there: a new agent starts after the old one's conversation is gone.
                let tell: crate::task::Then = Box::new(move |t, window, cx| match resumed {
                    // Its own session: it knows; a chat that cannot load it is told.
                    true => t.otherwise_tell(who, text, cx),
                    false => t.queue_prompt_to(who, text, true, window, cx),
                });
                view.update(cx, |t, cx| match fresh {
                    true => t.switch_agent(who, launch, tell, window, cx),
                    false => tell(t, window, cx),
                });
                if who == Who::Main {
                    this.switch(&root, window, cx);
                }
                this.save_later(cx);
                let what = if who == Who::Main { "task" } else { "question" };
                let how = if resumed { " in the same session" } else { "" };
                window.push_notification(Notification::info(format!("{} carries the {what} on{how}.", profile.name)), cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The task's agent recorded as `profile`'s from now on; its view, loaded if it did not run.
    fn hand_task(&mut self, root: &Path, profile: &agents::Profile, session: Option<String>, resumed: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<crate::task::TaskView>> {
        let entry = self.entry_mut(root)?;
        entry.sessions.push(state::AgentSession { profile: profile.id.clone(), id: session, started: state::now() });
        if let Some(view) = entry.live.view.clone() {
            return Some(view);
        }
        // Not running: it starts with the new agent, in a new
        // session or (not fresh) going on with the last.
        entry.fresh = !resumed;
        self.load(root, window, cx)
    }

    /// The question's agent recorded as `profile`'s from now on; its task's view, in view with it.
    fn hand_question(&mut self, root: &Path, n: u32, launch: &agents::Launch, session: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<crate::task::TaskView>> {
        // In view first: nothing is recorded where no agent can start.
        self.switch_for_tab(root, window, cx);
        let view = self.view_of(root)?;
        // Closed meanwhile: left so.
        let q = self.entry_mut(root)?.questions.iter_mut().find(|q| q.id == n && q.closed == 0)?;
        q.profile = launch.profile.id.clone();
        ideae_core::store::records::set_question_session(q, session);
        (q.asleep, q.unread, q.opened) = (false, false, state::now());
        let (title, subagent) = (q.title.clone(), q.asked_by.as_deref() == Some(root));
        self.asides.question_usage.remove(&(root.to_path_buf(), n));
        // Not there when its agent's profile was removed.
        view.update(cx, |t, _| {
            t.add_question(n, title.into(), launch.clone());
            if subagent {
                t.mark_subagent(n);
            }
        });
        Some(view)
    }
}

#[cfg(test)]
mod tests;
