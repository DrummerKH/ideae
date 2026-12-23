//! Agents' reports (hooks, notify, plugins: agent.rs) heard: by the task they are of, its agent's status, what
//! a turn's end sets going, what is told.

use super::*;

impl Workspace {
    /// Agents' reports, from the bridge's socket or from this machine's daemon where it runs the terminals: where
    /// they go, where they come from, the bridge, and the socket the agents are told.
    pub(super) fn listen_for_hooks() -> (
        async_channel::Sender<agent::HookEvent>,
        async_channel::Receiver<agent::HookEvent>,
        Option<agent::Bridge>,
        Option<String>,
    ) {
        let (hook_tx, hook_rx) = async_channel::unbounded::<agent::HookEvent>();
        let bridge_tx = hook_tx.clone();
        let bridge = agent::Bridge::start(move |event| {
            let _ = bridge_tx.send_blocking(event);
        })
        .inspect_err(|e| eprintln!("agent hooks off: {e}"))
        .ok();
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut hook_socket = bridge.as_ref().map(|b| b.socket.clone());
        // Terminals run in the daemon, which also takes the hooks. Without
        // one (Windows, or it would not start) they run in the window.
        #[cfg(unix)]
        if std::env::var_os("IDEAE_NO_DAEMON").is_none() {
            let live = hook_tx.clone();
            let to_event = |h: crate::daemon::proto::Hook, replayed: bool| agent::HookEvent {
                replayed: replayed.then_some(h.at),
                task: h.task.into(),
                agent: h.agent,
                event: h.event,
                message: h.message,
                kind: h.kind,
                file: h.file,
                said: h.said,
                session: h.session,
                guessed: false,
                sub: h.sub,
                worktree: h.worktree,
                call: h.call,
                plan: h.plan,
            };
            match crate::daemon::client::connect(move |h| {
                let _ = live.send_blocking(to_event(h, false));
            }) {
                Some((_, earlier)) => {
                    hook_socket = Some(crate::daemon::proto::socket_path().display().to_string());
                    for h in earlier {
                        let _ = hook_tx.send_blocking(to_event(h, true));
                    }
                }
                None => eprintln!("daemon unavailable: terminals run in the window"),
            }
        }
        (hook_tx, hook_rx, bridge, hook_socket)
    }

    /// The last word of an agent no longer there (another took its place, it
    /// was cleared): not the state of the one that runs, nor its session.
    pub(super) fn of_a_session_before(&self, event: &agent::HookEvent) -> bool {
        if matches!(event.event.as_str(), "SessionStart" | "UserPromptSubmit") {
            return false;
        }
        let Some(id) = event.session.as_deref().filter(|id| !id.is_empty()) else { return false };
        let Some(entry) = self.entry(&event.task) else { return false };
        match crate::task::Who::of_tag(event.agent.as_deref()) {
            crate::task::Who::Main => entry.sessions.split_last().is_some_and(|(now, before)| {
                // Gone back to in the same agent: one that tells only its turns' ends (Codex) says so with them.
                let ended = |s: &state::AgentSession| s.id.as_deref() == Some(id) && (event.event == "SessionEnd" || s.profile != now.profile);
                now.id.as_deref() != Some(id) && before.iter().any(ended)
            }),
            crate::task::Who::Question(n) => entry.questions.iter().find(|q| q.id == n).is_some_and(|q| {
                let ends_only = event.event == "Stop" && crate::agents::profile_of(&entry.path, &q.profile).is_some_and(|p| p.kind == crate::agents::Kind::Codex);
                !ends_only && q.session.as_deref() != Some(id) && q.before.iter().any(|s| s == id)
            }),
        }
    }

    pub(super) fn on_hook(&mut self, event: agent::HookEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.sub.child.is_some() {
            return self.subagent_heard(event, window, cx);
        }
        if self.children_see(&event, cx) {
            return;
        }
        if self.of_a_session_before(&event) {
            return;
        }
        // A turn begins: an agent that tells nothing of its subagents is watched for them.
        if event.event == "UserPromptSubmit" {
            // Once the event made it Working.
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| this.watch_children(cx));
            })
            .detach();
            if !event.sub.automatic && event.replayed.is_none() {
                self.put_away_child_tabs(&event.task, window, cx);
                if event.agent.is_none() {
                    self.close_answered_subagents(&event.task, window, cx);
                }
            }
        }
        if let crate::task::Who::Question(n) = crate::task::Who::of_tag(event.agent.as_deref()) {
            return self.question_heard(n, event, window, cx);
        }
        // Which session the agent runs: what a restart, or the next run, resumes.
        if let Some(id) = event.session.as_deref().filter(|id| !id.is_empty()) {
            self.learn_session(&event.task, id, cx);
        }
        self.worktree_heard(&event);
        self.plan_heard(&event, cx);
        // What you sent: said again across the project's tasks, offered to keep.
        if let (true, None, Some(prompt)) = (event.event == "UserPromptSubmit", event.replayed, event.said.as_deref()) {
            self.prompt_sent(&event.task.clone(), crate::task::Who::Main, prompt, false, cx);
        }
        if event.replayed.is_none() {
            self.watch_permission(&event);
        }
        let Some(status) = event.status() else { return };
        let Some((pi, ti)) = self.find(&event.task) else { return };
        let entry = &self.projects[pi].tasks[ti];
        let Some(view) = entry.live.view.clone() else { return };
        // Its end, of an agent put to sleep: it is not gone.
        if event.event == "SessionEnd" && view.read(cx).agent_slept() {
            return;
        }
        let group = (!entry.group.is_empty()).then(|| entry.group.clone());
        let mut label = format!("{} · {}", self.projects[pi].name, entry.label());
        let variant = variants::letter(entry.variant);
        // A group on its screen is in view with all its variants.
        let in_view = self.active.as_deref() == Some(event.task.as_path()) || (group.is_some() && self.active_group == group);
        // A question's or a file's tab in front of it: the task is in view, its agent is not.
        let in_view = in_view && (self.active_group.is_some() || view.read(cx).agent_in_sight(crate::task::Who::Main));
        let looked = in_view && window.is_window_active();
        // Heard again after a restart: new only when it came after the last look.
        let seen = looked || event.replayed.is_some_and(|at| at <= entry.seen_at);
        let was = view.read(cx).agent.status.clone();
        // The Notification about a question its PreToolUse told already: no second notice, the question kept.
        let status = if agent::asked_again(&was, &event) { was.clone() } else { status };
        if looked {
            self.projects[pi].tasks[ti].seen_at = state::now();
        }
        // A turn's end, not the reminder a minute later or a session's start.
        let turn_over = status == agent::AgentStatus::Done && matches!(was, agent::AgentStatus::Working | agent::AgentStatus::NeedsInput(_));
        // A message that waited for this goes out now: the agent is not done yet.
        let more_coming = turn_over && view.read(cx).has_queued_message();
        let (heard, looping) = view.update(cx, |t, cx| {
            let said = (t.agent.said.clone(), t.agent.asks.clone());
            let looping = t.agent.hear(&event, &status).then(|| t.agent.looping.clone()).flatten();
            if looping.is_some() {
                cx.emit(TaskEvent::Changed);
            }
            t.agent.guessed = event.guessed;
            t.set_agent_status(crate::task::Who::Main, status.clone(), seen, cx);
            let before = t.agent_shown();
            t.follow_agent(&event.event, event.file.as_deref());
            match event.event.as_str() {
                "PreToolUse" if status == agent::AgentStatus::Working => t.agent.doing = event.message.clone(),
                "UserPromptSubmit" => t.agent.doing = Some("Thinking".into()),
                _ => {}
            }
            if t.agent_shown() != before {
                cx.emit(TaskEvent::Changed);
                cx.notify();
            }
            if turn_over && event.replayed.is_none() {
                // What went out now may be review comments the agent has yet to read: looked at after the next turn.
                let delivered = t.deliver_queued(crate::task::Who::Main, window, cx);
                t.reload_own_pages(cx);
                t.pick_up_results(cx);
                if !delivered {
                    t.recheck_review(cx);
                }
                // In view, what it did is looked at next: a review's language servers index the project now.
                t.warm_language_servers(cx);
            }
            (said != (t.agent.said.clone(), t.agent.asks.clone()), looping)
        });
        // Not stopped: a run of the same call may be meant. Told, as a question would be.
        if let Some(doing) = looping.filter(|_| !seen && event.replayed.is_none() && !window.is_window_active() && state::settings().notifications) {
            let (tx, path) = (self.open_task_tx.clone(), event.task.clone());
            crate::desktop::notify_with(&label, &format!("Goes round in circles: {doing}"), move || {
                let _ = tx.send_blocking((path, None));
            });
        }
        // A variant at work again: what the judge said is of before.
        if let (Some(group), "UserPromptSubmit") = (&group, event.event.as_str()) {
            if self.groups.judges.contains_key(group) {
                self.group_changed(group);
            }
        }
        // To the minute: an agent reports every tool it uses, and each new
        // second here would have the state written again.
        let last = &mut self.projects[pi].tasks[ti].last_active;
        if state::now().saturating_sub(*last) >= 60 || turn_over {
            *last = state::now();
        }
        if turn_over && event.replayed.is_none() && !more_coming {
            self.after_turn(&event.task, window, cx);
            self.name_ticket_task(&event.task, window, cx);
            self.name_chat(&event.task, window, cx);
        }
        if turn_over {
            self.projects[pi].tasks[ti].done_at = state::now();
            self.refresh_variant_info(true, window, cx);
            self.refresh_usage(window, cx);
            if let Some(group) = &group {
                self.refresh_touched(true, window, cx);
                if event.replayed.is_none() && !more_coming && self.group_settled(group, cx) {
                    self.group_came_through(group, window, cx);
                }
            }
        }
        // Out of sight while presenting: nothing is told now, all of it at the end.
        let hidden = !self.shows(pi, ti);
        if hidden && status.is_attention() && status != was && event.replayed.is_none() {
            self.hold_notice(&event.task);
        }
        // Not while the window is in front: the sidebar says it there, in Needs you.
        if status.is_attention() && !seen && !hidden && !window.is_window_active() && status != was && event.replayed.is_none() && state::settings().notifications {
            let said = self.said_shown(&view, cx);
            let words = state::with_settings(|s| s.notify_said && s.show_said) && !self.is_presenting();
            let body = match (&status, &group) {
                (agent::AgentStatus::NeedsInput(_), Some(_)) => {
                    label = format!("{label} · {variant}");
                    Some(crate::said::notice(&status, said.as_deref(), words))
                }
                // A group tells when it is ready to look at: after the judge (variants.rs).
                (_, Some(_)) => None,
                (_, None) => Some(crate::said::notice(&status, said.as_deref(), words)),
            };
            if let Some(body) = body {
                let (tx, path) = (self.open_task_tx.clone(), event.task.clone());
                crate::desktop::notify_with(&label, &body, move || {
                    let _ = tx.send_blocking((path, None));
                });
            }
        }
        // The rest reaches the list through the task, when it shows another way.
        if status != was || turn_over || heard {
            cx.notify();
        }
    }

    /// The agent reported its session id: kept as the task's latest
    /// session's, the one resumed. Claude Code's `/clear` starts another:
    /// the one before stays in the task's history, for Insights.
    fn learn_session(&mut self, task: &Path, id: &str, cx: &mut Context<Self>) {
        let Some(entry) = self.entry_mut(task) else { return };
        if !ideae_core::store::records::learn_session(&mut entry.sessions, id, state::now()) {
            return;
        }
        if let Some(view) = entry.live.view.clone() {
            view.update(cx, |t, _| t.agent.learned_session(id));
        }
    }
}
