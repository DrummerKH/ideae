use super::*;

// ---------------------------------------------------------------- terminal

pub struct TermView {
    /// Held, not detached: a global's observer is dropped only when the
    /// global changes next, and the zoom seldom does.
    _zoom: gpui_kit::Subscription,
    pub(super) id: SharedString,
    pub state: Entity<TerminalState>,
    /// Its session in the daemon, when the program runs there.
    pub(super) session: Option<String>,
    /// Numbers shells within the task, for their session after a restart.
    pub(super) seq: usize,
    /// The agent's terminal: a program other than the shell has run in it,
    /// so the shell at its prompt means the agent ended.
    pub(super) agent: bool,
    pub(super) ran: bool,
    /// The search bar (Ctrl+F), while open.
    pub(super) find: Option<Entity<gpui_kit::component::input::InputState>>,
    /// The `.ideae.toml` service it runs, if any.
    pub service: Option<String>,
}

impl TermView {
    pub(super) fn new(
        id: SharedString,
        state: Entity<TerminalState>,
        session: Option<String>,
        seq: usize,
        agent: bool,
        service: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        // One size for every terminal: the shared one when this one starts and
        // whenever it changes, and this one's own zoom keys (Ctrl+=) set it.
        Self::follow_zoom(&state, cx);
        let _zoom = cx.observe_global::<crate::zoom::Zoom>(|this, cx| Self::follow_zoom(&this.state, cx));
        cx.subscribe(&state, |this, state, event: &TerminalEvent, cx| match event {
            TerminalEvent::FontSizeChanged => {
                let size = f32::from(state.read(cx).font_size(cx));
                // The size this view was just given is not one chosen in it: kept
                // as chosen, it would be made larger again, and again.
                let given = f32::from(crate::zoom::size(crate::zoom::Kind::Terminal, cx));
                if (size - given).abs() >= 0.5 {
                    crate::zoom::set(crate::zoom::Kind::Terminal, Some(size / crate::zoom::scale(cx)), cx);
                }
            }
            TerminalEvent::ForegroundChanged => {
                if state.read(cx).foreground().is_some_and(|p| !p.is_shell()) {
                    this.ran = true;
                }
                cx.notify();
            }
            _ => {}
        })
        .detach();
        let ran = state.read(cx).foreground().is_some_and(|p| !p.is_shell());
        Self { _zoom, id, state, session, seq, agent, ran, find: None, service }
    }

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::InputState;
        let input = match &self.find {
            Some(input) => input.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in the terminal"));
                // What is selected is what you would look for.
                if let Some(text) = self.state.read(cx).selected_text().filter(|t| !t.contains('\n')) {
                    input.update(cx, |i, cx| i.set_value(text.clone(), window, cx));
                    self.state.update(cx, |s, cx| s.find(text, cx));
                }
                cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let needle = input.read(cx).value().to_string();
                        this.state.update(cx, |s, cx| s.find(needle, cx));
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        let older = !*shift;
                        this.state.update(cx, |s, cx| s.find_next(older, cx));
                    }
                    _ => {}
                })
                .detach();
                self.find = Some(input.clone());
                input
            }
        };
        input.update(cx, |i, cx| i.select_all(window, cx));
        input.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.state.update(cx, |s, cx| s.find("", cx));
        self.state.read(cx).focus_handle().clone().focus(window, cx);
        cx.notify();
    }

    pub(super) fn render_find(&self, input: Entity<gpui_kit::component::input::InputState>, cx: &mut Context<Self>) -> AnyElement {
        let state = self.state.read(cx).find_state().cloned();
        let empty = input.read(cx).value().is_empty();
        let count = match state {
            _ if empty => String::new(),
            Some(f) if f.total > 0 => match f.selected {
                // Numbered from the oldest, as they read top to bottom.
                Some(ix) => format!("{} of {}", f.total - ix, f.total),
                None => format!("{} matches", f.total),
            },
            _ => "No matches".into(),
        };
        h_flex()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, window, cx| {
                cx.stop_propagation();
                this.close_find(window, cx);
            }))
            .child(div().w(px(260.)).child(gpui_kit::component::input::Input::new(&input).small()))
            .child(div().min_w(px(80.)).text_xs().text_color(cx.theme().muted_foreground).child(count))
            .child(
                Button::new("find-newer")
                    .xsmall()
                    .ghost()
                    .icon(IconName::ArrowUp)
                    .tooltip("Newer match (Shift+Enter)")
                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.find_next(false, cx)))),
            )
            .child(
                Button::new("find-older")
                    .xsmall()
                    .ghost()
                    .icon(IconName::ArrowDown)
                    .tooltip("Older match (Enter)")
                    .on_click(cx.listener(|this, _, _, cx| this.state.update(cx, |s, cx| s.find_next(true, cx)))),
            )
            .child(div().flex_1())
            .child(
                Button::new("find-close")
                    .xsmall()
                    .ghost()
                    .label("×")
                    .tooltip("Close (Esc)")
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            )
            .into_any_element()
    }

    /// The agent's program is gone: its shell is back at the prompt, or the
    /// terminal itself ended.
    pub fn agent_ended(&self, cx: &App) -> bool {
        if !self.agent {
            return false;
        }
        let state = self.state.read(cx);
        Self::gone(state) || (self.ran && state.foreground().is_some_and(|p| p.is_shell()))
    }

    /// Nothing but the shell runs in the agent's terminal: so too after a
    /// restart of the window that attached to it with the agent long gone,
    /// which `agent_ended` does not tell, not having seen the agent run.
    pub fn agent_at_prompt(&self, cx: &App) -> bool {
        let state = self.state.read(cx);
        self.agent && (Self::gone(state) || state.foreground().is_some_and(|p| p.is_shell()))
    }

    /// The terminal's own program, the shell, is no more.
    pub(super) fn gone(state: &TerminalState) -> bool {
        use gpui_cn::terminal::TerminalStatus;
        state.is_closed() || matches!(state.status(), TerminalStatus::Exited(_) | TerminalStatus::Failed(_))
    }

    /// Stops the terminal's program, and with it everything in its session.
    pub fn end(view: &Entity<TermView>, cx: &mut App) {
        let (state, session) = {
            let v = view.read(cx);
            (v.state.clone(), v.session.clone())
        };
        state.update(cx, |s, cx| s.close(cx));
        #[cfg(unix)]
        if let Some(session) = session {
            if let Some(daemon) = crate::daemon::client::for_session(&session) {
                daemon.kill(&session);
            }
        }
        #[cfg(not(unix))]
        let _ = session;
    }

    #[cfg_attr(not(unix), allow(dead_code))]
    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    pub(super) fn follow_zoom(state: &Entity<TerminalState>, cx: &mut App) {
        // The theme's size when none is chosen and nothing makes it larger.
        let own = crate::zoom::current(cx).terminal.is_some() || crate::zoom::scale(cx) != 1.;
        let size = crate::zoom::size(crate::zoom::Kind::Terminal, cx);
        state.update(cx, |state, cx| match own {
            true => state.set_font_size(size, cx),
            false => state.reset_font_size(cx),
        });
    }
}

impl Render for TermView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let highlight = cx.theme().primary.opacity(0.15);
        let find = match self.find.clone() {
            Some(input) => Some(self.render_find(input, cx)),
            None => None,
        };
        v_flex()
            .size_full()
            .on_action(cx.listener(|this, _: &FindInTerminal, window, cx| this.open_find(window, cx)))
            // The menu bar's Edit items are the editor's actions: here they are the terminal's.
            .on_action(|_: &gpui_kit::component::input::Search, window, cx| window.dispatch_action(Box::new(FindInTerminal), cx))
            .on_action(|_: &gpui_kit::component::input::Copy, window, cx| window.dispatch_action(Box::new(gpui_cn::terminal::actions::Copy), cx))
            .on_action(|_: &gpui_kit::component::input::Paste, window, cx| window.dispatch_action(Box::new(gpui_cn::terminal::actions::Paste), cx))
            .on_action(|_: &gpui_kit::component::input::SelectAll, window, cx| window.dispatch_action(Box::new(gpui_cn::terminal::actions::SelectAll), cx))
            // A picture and no text cannot go through a terminal: Ctrl+V tells a
            // program such as Claude Code to take it from the clipboard itself.
            // Before the terminal's own Paste, which would send nothing.
            .capture_action(cx.listener(|this, _: &gpui_cn::terminal::actions::Paste, _, cx| {
                let Some(item) = cx.read_from_clipboard() else { return };
                if item.text().is_none() && item.entries.iter().any(|e| matches!(e, gpui_kit::ClipboardEntry::Image(_))) {
                    cx.stop_propagation();
                    this.state.update(cx, |state, cx| state.send_text("\u{16}", cx));
                }
            }))
            .children(find)
            .child(
        div()
            .id("terminal-drop")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            // Files dropped from a file manager: their paths, typed in as text.
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(highlight))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                let text = paths.paths().iter().map(|p| shell_quote(&p.display().to_string())).collect::<Vec<_>>().join(" ");
                this.type_dropped(text, window, cx);
            }))
            .child(crate::zoom::wheel(crate::zoom::Kind::Terminal))
            .child(Terminal::new(self.id.clone(), &self.state))
            // From the Files and Changes panels, relative to the task's worktree, where its terminals start.
            // A layer over the terminal: its own background would hide the highlight.
            .when(drag_active(cx) == Drag::Files, |area| {
                area.child(
                    div()
                        .id("terminal-files-drop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .drag_over::<DraggedFiles>(move |style, _, _, _| style.bg(highlight))
                        .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| {
                            cx.stop_propagation();
                            this.type_dropped(files.text(), window, cx);
                        })),
                )
            }),
        )
    }
}

impl TermView {
    fn type_dropped(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| s.paste_text(format!("{text} "), cx));
        self.state.read(cx).focus_handle().clone().focus(window, cx);
    }
}

pub(super) use ideae_core::shell::posix_if_needed as shell_quote;

impl TaskView {
    pub(super) fn make_terminal(
        root: &PathBuf,
        hook_socket: Option<&String>,
        term: Term,
        input: Option<String>,
        extra_env: Vec<(String, String)>,
        cwd: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabItem {
        let mut env: Vec<(String, String)> = extra_env;
        // A remote task's terminals run in its host's daemon, which takes
        // its reports there.
        let remote = crate::hosts::is_remote(root);
        #[cfg(unix)]
        let daemon = crate::daemon::client::for_path(root);
        #[cfg(not(unix))]
        let daemon: Option<()> = None;
        #[cfg(unix)]
        let remote_socket = daemon.as_ref().filter(|_| remote).and_then(|d| d.hook_socket());
        #[cfg(not(unix))]
        let remote_socket: Option<String> = None;
        let hook_socket = if remote { remote_socket.as_ref() } else { hook_socket };
        // Every terminal of the task can reach the hook socket, so a claude
        // started by hand reports too once given the settings file.
        if let Some(socket) = hook_socket {
            env.push((crate::agent::SOCK_ENV.into(), socket.clone()));
            env.push((crate::agent::TASK_ENV.into(), root.display().to_string()));
        }
        // Set either way: an ideae started from an agent's terminal inherits "agent".
        let role = match &term {
            Term::Service { .. } => "service",
            Term::Agent(_) => "agent",
            Term::Shell { .. } => "terminal",
        };
        if let Term::Agent(who) = &term {
            env.extend(who.tag().map(|tag| (crate::agent::AGENT_ENV.to_string(), tag)));
        }
        let cwd = match &term {
            Term::Service { cwd, .. } => cwd.clone(),
            _ => cwd.unwrap_or_else(|| root.clone()),
        };
        // The path on its machine.
        let cwd = crate::hosts::there(&cwd);
        env.push((crate::agent::ROLE_ENV.into(), role.into()));
        // Enter is a carriage return; PowerShell's line editor takes a bare
        // newline for a line break inside the command and waits for more.
        let enter = if cfg!(windows) { "\r" } else { "\n" };
        let input = input.map(|input| {
            let (typed, run) = typed_line(input);
            env.extend(run);
            format!("{typed}{enter}")
        });
        let config = TerminalConfig::default()
            .with_colors(crate::theme::terminal_colors(cx))
            .with_appearance(crate::theme::terminal_appearance(&crate::state::settings()));
        // In the daemon the program outlives the window; a restart attaches
        // to it again under the same session name.
        let session = format!(
            "{}#{}",
            root.display(),
            match &term {
                Term::Service { name, .. } => format!("service-{name}"),
                Term::Agent(Who::Main) => "agent".to_string(),
                Term::Agent(Who::Question(n)) => format!("q-{n}"),
                Term::Shell { seq, .. } => format!("shell-{seq}"),
            }
        );
        #[cfg(not(unix))]
        let _ = &session;
        let (state, session) = match daemon {
            #[cfg(unix)]
            Some(daemon) => {
                let spec = crate::daemon::proto::Spec { cwd: cwd.clone(), env, input, program: Vec::new() };
                let id = session.clone();
                (cx.new(|cx| daemon.terminal(id, spec, config, window, cx)), Some(session))
            }
            // Its host is not connected: nothing of it runs here instead.
            _ if remote => {
                let told = "echo 'ideae: not connected to this task'\''s host'";
                let options = LocalTerminalOptions::default().with_program("/bin/sh", ["-c", told]).with_engine(terminal_engine());
                (cx.new(|cx| TerminalState::local(options, config, window, cx)), None)
            }
            _ => {
                let mut options = LocalTerminalOptions::default().with_cwd(WorkingDirectory::Path(cwd.clone())).with_engine(terminal_engine());
                for (name, value) in env {
                    options = options.with_env(name, value);
                }
                if let Some(input) = input {
                    options = options.with_input(input);
                }
                (cx.new(|cx| TerminalState::local(options, config, window, cx)), None)
            }
        };
        state.update(cx, |state, _| state.urls_to_app = true);
        cx.subscribe_in(&state, window, |this: &mut Self, state, event: &TerminalEvent, window, cx| match event {
            // A shell that exits (Ctrl+D, `exit`) takes its tab with it, as in a
            // terminal app; the agent's tab stays and shows the exit.
            TerminalEvent::Exited(_) => {
                match this.tab_of_terminal(state, cx).map(|ix| (ix, this.tabs[ix].agent)) {
                    Some((ix, None)) => {
                        // Its thread and what it kept of the screen go with the tab.
                        state.update(cx, |state, cx| state.close(cx));
                        this.remove_tab(ix, window, cx)
                    }
                    Some((_, Some(who))) => {
                        if let Some(agent) = this.agent_of_mut(who) {
                            agent.status = crate::agent::AgentStatus::Exited;
                        }
                    }
                    None => {}
                }
                cx.emit(TaskEvent::Changed);
                cx.notify();
            }
            // Claude Code that crashed or was killed sends no SessionEnd.
            TerminalEvent::ForegroundChanged => {
                let ended = this.tab_of_terminal(state, cx).filter(|&ix| matches!(&this.tabs[ix].kind, TabKind::Terminal(v) if v.read(cx).agent_ended(cx))).and_then(|ix| this.tabs[ix].agent);
                if let Some(agent) = ended.and_then(|who| this.agent_of_mut(who)).filter(|a| a.status != crate::agent::AgentStatus::Exited) {
                    agent.status = crate::agent::AgentStatus::Exited;
                    cx.emit(TaskEvent::Changed);
                    cx.notify();
                }
            }
            TerminalEvent::TitleChanged | TerminalEvent::Bell => {
                let title = state.read(cx).title().clone();
                let mut of_agent = None;
                let mut changed = false;
                if let Some(tab) = this.tab_of_terminal(state, cx).map(|ix| &mut this.tabs[ix]) {
                    // Claude Code turns a mark before its title about every second while it
                    // works: each a frame of the whole window, the sidebar and every task's row.
                    changed = title_text(&tab.shown) != title_text(&title);
                    tab.shown = title;
                    of_agent = tab.agent;
                }
                if let (Some(who), TerminalEvent::Bell) = (of_agent, event) {
                    this.agent_signal(who, None, cx);
                }
                if changed {
                    cx.emit(TaskEvent::Changed);
                    cx.notify();
                }
            }
            TerminalEvent::Notification { title, body } => {
                if let Some(who) = this.agent_of_terminal(state, cx) {
                    let words = if body.is_empty() { title.to_string() } else { body.to_string() };
                    this.agent_signal(who, Some(&words), cx);
                }
            }
            TerminalEvent::OpenPath(target) => {
                let cwd = state.read(cx).cwd().map(|p| p.to_path_buf());
                this.open_terminal_path(target, cwd, window, cx);
            }
            TerminalEvent::LinkMenu { url, position } => {
                let cwd = state.read(cx).cwd().map(|p| p.to_path_buf());
                this.terminal_link_menu(url, cwd, *position, window, cx);
            }
            // An agent's link to a file (Claude Code's are `file://`) opens it here.
            TerminalEvent::OpenUrl(url) if url.starts_with("file://") => this.open_file_url(url, window, cx),
            // A dev server's address opens in the task's Web tab, the rest as its links do.
            TerminalEvent::OpenUrl(url) if crate::browser::is_local(url) => this.show_url(url, window, cx),
            TerminalEvent::OpenUrl(url) => this.open_link(url, window, cx),
            _ => {}
        })
        .detach();
        let (title, seq, agent, service_name) = match term {
            Term::Agent(who) => (if who == Who::Main { "agent".to_string() } else { "?".to_string() }, 0, Some(who), None),
            Term::Shell { title, seq } => (title, seq, None, None),
            Term::Service { title, seq, name, .. } => (title, seq, None, Some(name)),
        };
        let id = SharedString::from(match agent {
            Some(Who::Question(n)) => format!("{}-term-q{n}", root.display()),
            _ => format!("{}-term-{seq}", root.display()),
        });
        let shown = state.read(cx).title().clone();
        let view = cx.new(|cx| TermView::new(id, state, session, seq, agent.is_some(), service_name.clone(), cx));
        TabItem { shown, service: service_name, agent, ..TabItem::new(title, TabKind::Terminal(view)) }
    }

    /// The task's ports, and where its browser is, for what runs in it.
    pub(super) fn terminal_env(&self) -> Vec<(String, String)> {
        let mut env = crate::services::task_env(&self.run_panel.services, self.port_slot);
        // Its Chrome is on this machine: a terminal elsewhere has a way to it
        // only once it is reached from there (Settings allow it).
        if !crate::hosts::is_remote(&self.root) || self.cdp_reached {
            env.extend(crate::browser::task_env(&self.root));
        }
        env.extend(ticket_env(&self.links));
        env.extend(crate::workspace::chats::ceiling_env(&self.root));
        env
    }

    #[cfg(unix)]
    pub(super) fn shell_runs(root: &std::path::Path) -> bool {
        crate::daemon::client::for_path(root).is_some_and(|d| d.runs(&format!("{}#shell-1", root.display())))
    }

    #[cfg(not(unix))]
    pub(super) fn shell_runs(_: &std::path::Path) -> bool {
        false
    }
}

#[cfg(test)]
mod tests;
