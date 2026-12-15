//! A task opened, switched to, left, closed, renamed; a tab of it shown from the sidebar.

use super::*;

impl Workspace {
    /// Starts a task: its terminals, agent and watchers.
    pub(super) fn load(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<TaskView>> {
        self.restoring.retain(|p| p != path);
        if self.entry_mut(path).is_some_and(|e| e.live.view.is_none()) && self.waits_for_host(path, window, cx) {
            return None;
        }
        let socket = self.hook_socket.clone();
        let entry = self.entry_mut(path)?;
        if let Some(view) = &entry.live.view {
            return Some(view.clone());
        }
        if entry.live.busy.is_some() {
            return None;
        }
        let launch = self.launch_for(path);
        let slot = self.port_slot_for(path);
        if let Some((pi, _)) = self.find(path) {
            crate::project_config::register(path, &self.projects[pi].path);
            // Added since the layers were last put together: what applies to it, before its task reads it.
            if !self.projects[pi].resolved_once {
                self.resolve_projects(cx);
            }
        }
        let entry = self.entry_mut(path)?;
        let (root, branch, session, pr, links, review) = (entry.path.clone(), entry.branch.clone(), entry.session.clone(), entry.live.pr.clone(), entry.links.clone(), entry.review);
        let commit_key = self.find(path).and_then(|(pi, ti)| self.commit_key(pi, ti));
        let fill = self.used.usage.get(path).map_or(0., |(_, usage)| usage.fill());
        let main = self.entry_mut(path).is_some_and(|entry| entry.main);
        let chat = self.find(path).is_some_and(|(pi, _)| self.projects[pi].chats);
        let kept: Vec<String> = self.find(path).map(|(pi, _)| self.projects[pi].hints_off.iter().filter_map(|key| key.strip_prefix(automation::KEPT_BRANCH)).map(str::to_string).collect()).unwrap_or_default();
        let lsp_off = self.find(path).is_some_and(|(pi, _)| !self.projects[pi].values().language_servers);
        let review_steps = self.find(path).map(|(pi, _)| (crate::task::reviewer::ReviewWhen::of(&self.projects[pi].values().review_steps), self.projects[pi].values().review_to_agent));
        let hint = self.find(path).filter(|_| !main).and_then(|(pi, _)| base_hint(pr.as_ref(), &self.projects[pi].values().base));
        // Its agent goes on as the task opens when it ran when this was saved
        // (the last run's, coming back) or the task is new; paused or asleep,
        // it starts when its tab is in front (`TaskView::wake_agent`). The main
        // thread never opened is paused until then.
        let slept = session.tabs.iter().any(|tab| tab.kind == "slept-agent");
        let start = session.agent_runs() && !(main && session.tabs.is_empty());
        // Never shown yet: a review's first look is laid out for it.
        let first_look = review && session.tabs.is_empty();
        let view = cx.new(|cx| {
            let mut t = TaskView::new(root, branch, launch, start, socket, slot, links, window, cx);
            // Put to sleep in the last run: it resumes when the task is shown.
            t.set_agent_slept(slept);
            t.context_fill = fill;
            // Servers start when the task comes into view (switch).
            t.lsp_asleep = true;
            // Before the tabs: a question's is restored by what is known of it.
            if let Some(entry) = self.entry(path) {
                self.give_questions(entry, &mut t);
            }
            t.set_commit_key(commit_key, window, cx);
            t.restore(&session, window, cx);
            t.set_base_hint(hint);
            t.pr = pr;
            t.review = review;
            t.main_thread = main;
            t.set_chat(chat, cx);
            t.kept_branches = kept;
            t.lsp_off = lsp_off;
            if let Some((when, rounds)) = review_steps {
                t.set_review(when, rounds);
            }
            t
        });
        cx.subscribe_in(&view, window, |this, view, event: &TaskEvent, window, cx| this.on_task_event(view, event, window, cx)).detach();
        if first_look {
            let beside = state::settings().review_changes_beside;
            view.update(cx, |t, cx| t.lay_out_review(beside, window, cx));
        }
        let entry = self.entry_mut(path)?;
        entry.live.view = Some(view.clone());
        self.show_side_child(path, &view, window, cx);
        // Proposals of its agent's of before, over its tab.
        self.tell_proposals(path, window, cx);
        let entry = self.entry_mut(path)?;
        // Come back while nobody looked: what a restore does on the spot.
        if let Some(told) = entry.woke.take() {
            if !told.is_empty() {
                view.update(cx, |t, cx| t.queue_prompt(told, true, window, cx));
            }
            self.task_made(path, window, cx);
            self.save_later(cx);
        }
        Some(view)
    }

    /// The task's port slot, given now if it has none: 0 for the main
    /// checkout, else the lowest one no other task of the project holds.
    fn port_slot_for(&mut self, path: &Path) -> u32 {
        let Some((pi, ti)) = self.find(path) else { return 0 };
        let tasks = &self.projects[pi].tasks;
        if tasks[ti].main || tasks[ti].port_slot > 0 {
            return tasks[ti].port_slot;
        }
        let taken: std::collections::HashSet<u32> = tasks.iter().map(|t| t.port_slot).collect();
        let slot = (1..).find(|s| !taken.contains(s)).unwrap_or(1);
        self.projects[pi].tasks[ti].port_slot = slot;
        slot
    }

    /// No task in the window: the one in hand goes out of view, and goes on.
    pub fn leave_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active_group = None;
        if let Some(old) = self.active_view() {
            old.update(cx, |t, cx| {
                t.autosave_all(cx);
                t.set_visible(false, window, cx)
            });
        }
        if let Some(old) = self.active.take().and_then(|a| self.entry_mut(&a)) {
            old.live.left_view = Some(std::time::Instant::now());
        }
        cx.notify();
    }

    /// The window came to the front or left it: what is in view was looked at
    /// until now, and on coming back is looked at again.
    pub(super) fn looked_at_in_view(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = state::now();
        let looked: Vec<PathBuf> = match &self.active_group {
            Some(group) => self.members(group).into_iter().map(|(pi, ti)| self.projects[pi].tasks[ti].path.clone()).collect(),
            None => self.active.iter().cloned().collect(),
        };
        // A group's screen shows each variant's agent.
        let group = self.active_group.is_some();
        for path in looked {
            let Some(entry) = self.entry_mut(&path) else { continue };
            entry.seen_at = now;
            if let Some(view) = entry.live.view.clone().filter(|_| window.is_window_active()) {
                view.update(cx, |t, cx| {
                    // Behind a question's or a file's tab, what its agent did is not looked at.
                    if t.unseen && (group || t.agent_in_sight(crate::task::Who::Main) || t.agentless()) {
                        t.unseen = false;
                        cx.notify();
                    }
                });
            }
        }
    }

    /// The task in view, as it was left: its agent, paused or asleep, starts if its tab is in front.
    pub fn switch(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_as(path, true, window, cx);
    }

    /// The task in view for a tab the caller brings to the front (a file kept
    /// in the sidebar, a question): its agent starts only if that is its own.
    pub(crate) fn switch_for_tab(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_as(path, false, window, cx);
    }

    fn switch_as(&mut self, path: &Path, wake: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry_mut(path).is_some_and(|e| e.live.view.is_none()) && self.waits_for_host(path, window, cx) {
            // Not reached at once (no remote projects here): nothing to wait for in view.
            if self.entry(path).is_none_or(|e| e.live.busy.is_none()) {
                return;
            }
            // In view while its host is connected: what is typed waits for its agent there.
            if self.entry(path).is_some_and(|e| e.live.pending.is_none()) {
                self.making(path, true, false, window, cx);
            } else {
                self.show_pending(path, window, cx);
            }
            return;
        }
        // Made, waiting for a pause in typing: now.
        if let Some((prompt, files)) = self.entry_mut(path).and_then(|e| e.live.pending.as_mut()).and_then(|p| p.ready.take()) {
            self.finish_made(path, prompt, files, window, cx);
            return;
        }
        // Being made (or removed): in view as it is, not left for the task before.
        if self.entry(path).is_some_and(|e| e.live.view.is_none() && e.live.busy.is_some()) {
            self.show_pending(path, window, cx);
            return;
        }
        self.active_group = None;
        if self.active.as_deref() != Some(path) {
            if let Some(old) = self.active_view() {
                old.update(cx, |t, cx| {
                    t.autosave_all(cx);
                    t.set_visible(false, window, cx)
                });
            }
            if let Some(old) = self.active.clone().and_then(|a| self.entry_mut(&a)) {
                old.live.left_view = Some(std::time::Instant::now());
                if window.is_window_active() {
                    old.seen_at = state::now();
                }
            }
        }
        let Some(view) = self.load(path, window, cx) else { return };
        self.active = Some(path.to_path_buf());
        if let Some(entry) = self.entry_mut(path) {
            entry.last_active = state::now();
            entry.seen_at = state::now();
        }
        view.update(cx, |t, cx| {
            t.wake_language_servers(cx);
            if wake {
                t.wake_agent(window, cx);
            }
            t.set_visible(true, window, cx);
            t.warm_language_servers(cx);
            // Shown on a question's or a file's tab, what its agent did waits for its own.
            if t.agent_in_sight(crate::task::Who::Main) || t.agentless() {
                t.unseen = false;
            }
        });
        // A question in front is read by coming into view.
        let front = view.read(cx).questions_in_front();
        if let Some(entry) = self.entry_mut(path) {
            for q in entry.questions.iter_mut().filter(|q| front.contains(&q.id)) {
                q.unread = false;
            }
        }
        self.refresh_prs(true, window, cx);
        cx.notify();
    }

    /// Pauses a task: its agent, terminals and servers stop, its teardown
    /// runs; its worktree and tabs stay for the next start, a click away.
    pub fn close_task(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.entry(path).and_then(|t| t.live.view.clone()) else {
            return;
        };
        let files = view.read(cx).sql_at_risk(cx);
        let again = path.to_path_buf();
        if self.ask_losing_sql(files, window, cx, move |w, window, cx| w.stop(&again, window, cx)) {
            return;
        }
        let (own, note) = (view.read(cx).agent_busy(), view.read(cx).question_pause_note());
        if own || note.is_some() {
            let mut told = String::new();
            if own {
                told.push_str("It is in the middle of a turn. ");
            }
            told.push_str("The task's terminals are stopped too.");
            if let Some(note) = note {
                told.push(' ');
                told.push_str(note);
            }
            let told = SharedString::from(told);
            let this = cx.weak_entity();
            let path = path.to_path_buf();
            crate::dialogs::confirm(window, cx, this, crate::dialogs::Ask::new("Stop the agent?", "Stop", crate::dialogs::Danger::No).told(told), move |this, window, cx| this.stop(&path, window, cx));
            return;
        }
        self.stop(path, window, cx);
    }

    /// A new title for a task; its branch and worktree stay as they are.
    pub fn rename_task_dialog(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entry_mut(path) else { return };
        // The main thread unnamed shows its agent's name or its branch: kept as a title, it would not follow them.
        let current = if entry.main { entry.title.clone() } else { entry.label() };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Task title"));
        input.update(cx, |i, cx| {
            i.set_value(current, window, cx);
            i.select_all(window, cx);
        });
        let path = path.to_path_buf();
        let apply = {
            let (input, path) = (input.clone(), path.clone());
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                // Empty: named as by default again (by its agent, its branch).
                let title = input.read(cx).value().trim().to_string();
                // The variants of a task are one task by name.
                let group = this.entry_mut(&path).map(|entry| entry.group.clone()).unwrap_or_default();
                for entry in this.projects.iter_mut().flat_map(|p| &mut p.tasks) {
                    if entry.path == path || (!group.is_empty() && entry.group == group) {
                        entry.title = title.clone();
                    }
                }
                this.save_later(cx);
                window.close_dialog(cx);
                cx.notify();
            }
        };
        let this = cx.weak_entity();
        let focused = std::rc::Rc::new(std::cell::Cell::new(false));
        window.open_dialog(cx, move |dialog, _, _| {
            let (input, focused, this, apply) = (input.clone(), focused.clone(), this.clone(), apply.clone());
            dialog
                .title("Rename task")
                .w(px(480.))
                // Enter in the input reaches the dialog.
                .on_ok({
                    let (this, apply) = (this.clone(), apply.clone());
                    move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| apply(this, window, cx));
                        false
                    }
                })
                .content(move |content, window, cx| {
                    if !focused.replace(true) {
                        let input = input.clone();
                        window.defer(cx, move |window, cx| input.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    content.child(
                        v_flex()
                            .gap_1()
                            .child(Input::new(&input))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("The branch keeps its name. Empty: the name its agent gives it.")),
                    )
                })
                .footer(h_flex().justify_end().child(Button::new("rename-task").primary().label("Rename").on_click(
                    move |_, window, cx| {
                        let apply = apply.clone();
                        let _ = this.update(cx, |w, cx| apply(w, window, cx));
                    },
                )))
        });
    }

    /// One of the tasks of the last run, its view still to be made.
    pub(crate) fn coming_back(&self, path: &Path) -> bool {
        self.restoring.iter().any(|p| p == path)
    }

    /// A task marked a review by hand, or not one any more: one made outside
    /// Review… is a colleague's branch too. Push then asks first, and Review
    /// again and Mark reviewed are offered.
    pub fn toggle_review(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(entry) = self.entry_mut(path) else { return };
        entry.review = !entry.review;
        let (review, view) = (entry.review, entry.live.view.clone());
        if let Some(view) = view {
            view.update(cx, |t, cx| t.set_as_review(review, cx));
        }
        self.save_later(cx);
        cx.notify();
    }

    pub fn toggle_star(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(entry) = self.entry_mut(path) {
            entry.starred = !entry.starred;
        }
        self.save_later(cx);
        cx.notify();
    }

    /// Opens the project's own worktree as a task, adding it to the list.
    pub fn open_main(&mut self, project: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get_mut(project) else { return };
        if !p.tasks.iter().any(|t| t.main) {
            p.tasks.insert(
                0,
                TaskEntry {
                    rec: crate::state::TaskRecord {
                        path: p.path.clone(),
                        // The task tells its branch once it has read it.
                        branch: String::new(),
                        title: String::new(),
                        main: true,
                        starred: false,
                        last_active: 0,
                        port_slot: 0,
                        ..Default::default()
                    },
                    session: TaskSession::default(),
                    ..Default::default()
                },
            );
        }
        p.collapsed = false;
        let path = p.path.clone();
        self.switch(&path, window, cx);
        self.in_view(cx, |t, cx| t.show_view(0, window, cx));
        // Its branch, for the list.
        self.sync_worktrees(window, cx);
    }

    /// What starts the agent of a task, and its session recorded: a task
    /// just made begins one (under an id the app chooses, when the agent
    /// takes one); another resumes its latest, by id when known, else the
    /// latest in its folder. The command line's agent goes over Settings;
    /// an agent's own worktree gets none, a shell for looking.
    fn launch_for(&mut self, path: &Path) -> Option<crate::agents::Launch> {
        use crate::agents::{Launch, Start};
        let (pi, ti) = self.find(path)?;
        let project_agent = self.projects[pi].values().agent.clone();
        let t = &mut self.projects[pi].tasks[ti];
        if t.live.side.is_some() {
            return None;
        }
        // The variants of a task: the same question in every one of them is what nobody sits through.
        let unasked = !t.group.is_empty();
        let profile = match &self.agent_override {
            Some(None) => return None,
            Some(Some(command)) => crate::agents::Profile { id: String::new(), ..crate::agents::Profile::from_command(command) },
            None => {
                let (agents, default) = crate::agents::profiles_for(&t.path);
                let last = t.sessions.last().map(|s| s.profile.clone()).unwrap_or_default();
                crate::agents::resolve(&agents, &[&last, &t.agent], Some(&project_agent), &default)?.clone()
            }
        };
        let same = t.sessions.last().is_some_and(|s| s.profile == profile.id);
        let start = if t.fresh && same {
            // Recorded already and never run (Continue with another agent).
            Start::New(t.sessions.last().and_then(|s| s.id.clone()))
        } else if same && t.asked > 0 && t.sessions.last().is_some_and(|s| s.id.is_none()) {
            // The latest session in the folder may be a question's.
            Start::New(None)
        } else if same {
            crate::agents::start_of(t.sessions.last())
        } else if !t.fresh && t.sessions.is_empty() && t.asked == 0 {
            // A task of before sessions were kept: as then, and its id is learned from the agent.
            t.sessions.push(state::AgentSession { profile: profile.id.clone(), id: None, started: state::now() });
            Start::Last
        } else {
            let id = profile.adapter().chooses_session_id().then(crate::agents::uuid);
            t.sessions.push(state::AgentSession { profile: profile.id.clone(), id: id.clone(), started: state::now() });
            Start::New(id)
        };
        t.fresh = false;
        Some(Launch { unasked, options: t.choices.clone(), ..Launch::new(profile, start, crate::hosts::split(path).map(|(host, _)| host)) })
    }

    /// A tab shown in the sidebar under its task: the task in view, the tab in front.
    pub fn show_kept(&mut self, path: &Path, kept: &state::Kept, window: &mut Window, cx: &mut Context<Self>) {
        if self.find(path).is_none() {
            return;
        }
        self.switch_for_tab(path, window, cx);
        // Not switched to (its host still connecting, the task busy): not shown in the task in view instead.
        if self.active.as_deref() != Some(path) {
            return;
        }
        self.in_view(cx, |t, cx| t.show_kept(kept, window, cx));
    }

    /// No longer shown in the sidebar, from its row there.
    pub fn unkeep(&mut self, path: &Path, kept: &state::Kept, cx: &mut Context<Self>) {
        let Some(entry) = self.entry_mut(path) else { return };
        match entry.live.view.clone() {
            Some(view) => view.update(cx, |t, cx| t.unkeep(kept, cx)),
            None => {
                entry.session.kept.retain(|k| k.path != kept.path || k.url != kept.url);
                self.save_later(cx);
                cx.notify();
            }
        }
    }

    /// Shows the task at `path` with its agent in front; one with no agent
    /// running (paused, or none of its own) as it was left, the tab last in
    /// front: its work is a file or a page.
    pub fn focus_task(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        // A group that is done is looked at as a whole; a variant that asks
        // something is answered in its own agent.
        let entry = &self.projects[pi].tasks[ti];
        let asks = entry.live.view.as_ref().is_some_and(|v| matches!(v.read(cx).agent.status, agent::AgentStatus::NeedsInput(_)));
        if !entry.group.is_empty() && !asks {
            let group = entry.group.clone();
            return self.open_group(&group, window, cx);
        }
        self.show_task(path, window, cx);
    }

    /// The tab of every process, in the task in view: the window's one, so
    /// another task's is closed.
    pub fn show_resources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.active_view() else { return };
        for other in self.projects.iter().flat_map(|p| &p.tasks).filter_map(|t| t.live.view.clone()).filter(|v| *v != view) {
            other.update(cx, |t, cx| t.drop_resources(window, cx));
        }
        let (mon, me) = (self.sysmon.clone(), cx.weak_entity());
        view.update(cx, |t, cx| t.show_resources(mon, me, window, cx));
    }

    /// The task in view, its agent in front; one with no agent running as it was left.
    pub fn show_task(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let entry = &self.projects[pi].tasks[ti];
        // A task of the last run not opened yet is not paused: its agent starts as it opens.
        let agentless = (entry.paused() && !self.coming_back(path)) || entry.live.view.as_ref().is_some_and(|v| v.read(cx).agentless());
        self.switch(path, window, cx);
        if agentless {
            return;
        }
        self.in_view(cx, |t, cx| t.show_view(0, window, cx));
    }
}
