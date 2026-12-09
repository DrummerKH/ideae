use super::*;

// ---------------------------------------------------------------- services

use gpui_kit::component::notification::Notification;

impl TaskView {
    pub(super) fn service_ix(&self, name: &str, _: &App) -> Option<usize> {
        self.tabs.iter().position(|t| matches!(t.kind, TabKind::Terminal(_)) && t.service.as_deref() == Some(name))
    }

    /// The services running now, with their ports, for the task's row.
    pub fn running_services(&self, cx: &App) -> Vec<(String, Option<u16>)> {
        self.services
            .iter()
            .filter(|s| self.service_ix(&s.name, cx).is_some())
            .map(|s| (s.name.clone(), s.port(self.port_slot)))
            .collect()
    }

    /// The service's terminal tab, created when missing; returns its index.
    pub(super) fn service_tab(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        if let Some(ix) = self.service_ix(name, cx) {
            return Some(ix);
        }
        let service = self.services.iter().find(|s| s.name == name)?.clone();
        let slot = self.port_slot;
        let mut env = crate::services::task_env(&self.services, slot);
        env.extend(service.env(&self.services, slot));
        env.extend(crate::workspace::chats::ceiling_env(&self.root));
        let command = service.expand(&service.command, &self.services, slot);
        let cwd = service.cwd.as_ref().map_or_else(|| self.root.clone(), |c| self.root.join(c));
        self.terminal_seq += 1;
        let seq = self.terminal_seq;
        let tab = Self::make_terminal(
            &self.root,
            self.hook_socket.as_ref(),
            Term::Service { title: format!("▶ {name}"), seq, name: name.to_string(), cwd },
            Some(command),
            env,
            None,
            window,
            cx,
        );
        let at = self.tabs.iter().rposition(|t| matches!(t.kind, TabKind::Terminal(_))).map_or(0, |ix| ix + 1);
        self.tabs.insert(at, tab);
        Some(at)
    }

    pub(super) fn start_service(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if crate::hosts::is_remote(&self.root) {
            let name = name.to_string();
            return self.with_services_there(window, cx, move |t, window, cx| t.start_service_now(&name, window, cx));
        }
        self.start_service_now(name, window, cx);
    }

    /// A remote task's .ideae.toml read afresh there, off the UI thread, then `then`; or what was wrong told.
    fn with_services_there(&mut self, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        let root = self.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            let loaded = cx.background_spawn(async move { crate::services::load(&root) }).await;
            let _ = this.update_in(cx, |t, window, cx| match loaded {
                Ok(services) => {
                    t.services = services;
                    then(t, window, cx);
                }
                Err(e) => window.push_notification(Notification::error(e).title("Services"), cx),
            });
        })
        .detach();
    }

    fn start_service_now(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.reload_services() {
            window.push_notification(Notification::error(e).title("Services"), cx);
            return;
        }
        let port = self.services.iter().find(|s| s.name == name).and_then(|s| s.port(self.port_slot));
        // A remote task's ports are its host's: not what listens here.
        let port = port.filter(|_| !crate::hosts::is_remote(&self.root));
        if self.service_ix(name, cx).is_none() {
            if let Some(owner) = port.and_then(crate::services::port_taken) {
                window.push_notification(
                    Notification::warning(format!("Port {} is in use by {owner}.", port.unwrap_or(0))).title(format!("{name} not started")),
                    cx,
                );
                return;
            }
        }
        if let Some(ix) = self.service_tab(name, window, cx) {
            self.activate(ix, window, cx);
        }
        cx.emit(TaskEvent::Changed);
    }

    /// Every service of the task, started behind what is in front. One
    /// whose port something listens on already is left: the agent may have
    /// started it itself. How many were started.
    pub fn start_services(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        // A remote task's: once its file is read there; none counted now.
        if crate::hosts::is_remote(&self.root) {
            self.with_services_there(window, cx, |t, window, cx| {
                t.start_services_now(window, cx);
            });
            return 0;
        }
        self.start_services_now(window, cx)
    }

    fn start_services_now(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        if self.reload_services().is_err() {
            return 0;
        }
        let waiting: Vec<String> = self
            .services
            .iter()
            .filter(|s| self.service_ix(&s.name, cx).is_none() && (crate::hosts::is_remote(&self.root) || s.port(self.port_slot).and_then(crate::services::port_taken).is_none()))
            .map(|s| s.name.clone())
            .collect();
        let started = waiting.into_iter().filter(|name| self.service_tab(name, window, cx).is_some()).count();
        cx.emit(TaskEvent::Changed);
        cx.notify();
        started
    }

    pub fn stop_services(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (name, _) in self.running_services(cx) {
            self.stop_service(&name, window, cx);
        }
    }

    /// Whether some service runs, and whether some does not yet.
    pub fn services_running_and_waiting(&self, cx: &App) -> (bool, bool) {
        self.services.iter().fold((false, false), |(running, waiting), s| {
            let on = self.service_ix(&s.name, cx).is_some();
            (running || on, waiting || !on)
        })
    }

    pub fn has_services(&self) -> bool {
        !self.services.is_empty()
    }

    /// The task's ports as its terminals have them, for what else runs in it.
    pub fn service_env(&self) -> Vec<(String, String)> {
        let mut env = crate::services::task_env(&self.services, self.port_slot);
        env.extend(crate::workspace::chats::ceiling_env(&self.root));
        env
    }

    /// Where the task's site is: the first service that has an address.
    pub fn site(&self) -> Option<String> {
        self.services.iter().find_map(|s| s.url(&self.services, self.port_slot))
    }

    /// The page in front, when it is one of the task's own site: what
    /// follows its address, to show the same page of another variant.
    pub fn shown_page(&self, cx: &App) -> Option<String> {
        let TabKind::Browser(view) = &self.tabs.get(self.focused_ix()?)?.kind else { return None };
        let (url, site) = (view.read(cx).url(), self.site()?);
        url.strip_prefix(origin(&site)).map(str::to_string)
    }

    /// The task's site in a browser tab, at `page` of it when given: the
    /// tab that is on the site already, or a new one.
    pub fn show_site(&mut self, page: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.site() else { return };
        let url = match page {
            Some(page) => format!("{}{page}", origin(&site)),
            None => site.clone(),
        };
        let open = self.tabs.iter().position(|t| match &t.kind {
            TabKind::Browser(view) => !view.read(cx).is_user() && view.read(cx).url().starts_with(origin(&site)),
            _ => false,
        });
        match open {
            Some(ix) => {
                if let TabKind::Browser(view) = &self.tabs[ix].kind {
                    if view.read(cx).url() != url {
                        view.update(cx, |v, _| v.go(&url));
                    }
                }
                self.activate(ix, window, cx);
            }
            None => self.open_browser(&url, window, cx),
        }
    }

    /// `url` in the Web tab that shows its site already, or a new one.
    /// A remote task's address of its host's own (`localhost:3000` there) is
    /// reached through ssh first, at the port here it is forwarded to.
    pub(super) fn show_url(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.reached(url, window, cx, |t, url, window, cx| t.show_url_here(&url, window, cx)) {
            Some(url) => self.show_url_here(&url, window, cx),
            None => {}
        }
    }

    /// `url` as it is here now, or none: then `then` gets it once its port is forwarded.
    pub(super) fn reached(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, String, &mut Window, &mut Context<Self>) + 'static) -> Option<String> {
        if !crate::hosts::is_remote(&self.root) || !crate::browser::is_local(url) {
            return Some(url.to_string());
        }
        let (root, asked) = (self.root.clone(), url.to_string());
        cx.spawn_in(window, async move |this, cx| {
            let reached = cx.background_spawn(async move { crate::hostfs::reach(&root, &asked) }).await;
            let _ = this.update_in(cx, |t, window, cx| match reached {
                Ok(url) => then(t, url, window, cx),
                Err(e) => {
                    let host = crate::hosts::split(&t.root).map(|(host, _)| host).unwrap_or_default();
                    window.push_notification(Notification::error(crate::hosts::explain_ssh(&host, &e)).title(format!("Not reached through ssh on {}", crate::hosts::label(&host))), cx)
                }
            });
        })
        .detach();
        None
    }

    fn show_url_here(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.tabs.iter().position(|t| match &t.kind {
            TabKind::Browser(view) => !view.read(cx).is_user() && view.read(cx).url().starts_with(origin(url)),
            _ => false,
        });
        match open {
            Some(ix) => {
                if let TabKind::Browser(view) = &self.tabs[ix].kind {
                    view.update(cx, |v, _| v.go(url));
                }
                self.activate(ix, window, cx);
            }
            None => self.open_browser(url, window, cx),
        }
    }

    pub(super) fn stop_service(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.service_ix(name, cx) else { return };
        if let TabKind::Terminal(view) = &self.tabs[ix].kind {
            TermView::end(&view.clone(), cx);
        }
        self.remove_tab(ix, window, cx);
        cx.emit(TaskEvent::Changed);
    }

    pub(super) fn open_service(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.services.iter().find(|s| s.name == name).and_then(|s| s.url(&self.services, self.port_slot));
        if let Some(url) = url {
            self.open_browser(&url, window, cx);
        }
    }

    pub(super) fn reload_services(&mut self) -> Result<(), String> {
        // A remote task's file is on its host: read in the background (load_services_there).
        if crate::hosts::is_remote(&self.root) {
            return Ok(());
        }
        self.services = crate::services::load(&self.root)?;
        Ok(())
    }

    /// A remote task's services, read from its .ideae.toml there, off the UI thread.
    pub(super) fn load_services_there(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx.background_spawn(async move { crate::services::load(&root) }).await;
            if let Ok(services) = loaded {
                let _ = this.update(cx, |t, cx| {
                    t.services = services;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Writes a commented `.ideae.toml` to start from, and opens it.
    pub(super) fn create_services_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.root.join(crate::services::FILE);
        // A remote task's, on its host, off the UI thread; then opened as any of its files.
        if crate::hosts::is_remote(&self.root) {
            let made = path.clone();
            cx.spawn_in(window, async move |this, cx| {
                let written = cx
                    .background_spawn(async move {
                        if crate::hostfs::stat(&made).is_ok() { Ok(()) } else { crate::hostfs::write(&made, crate::services::TEMPLATE.as_bytes()) }
                    })
                    .await;
                let _ = this.update_in(cx, |t, window, cx| match written {
                    Ok(()) => t.open_file_as(path, 0, 0, OpenAs::Kept, window, cx),
                    Err(e) => window.push_notification(Notification::error(e.to_string()).title("Services"), cx),
                });
            })
            .detach();
            return;
        }
        if !path.exists() {
            if let Err(e) = std::fs::write(&path, crate::services::TEMPLATE) {
                window.push_notification(Notification::error(e.to_string()).title("Services"), cx);
                return;
            }
        }
        self.open_file_as(path, 0, 0, OpenAs::Kept, window, cx);
    }

    /// How the task's own addresses are found, for its Web tabs: the ports
    /// of its services, and those its processes listen on. What it gives is
    /// to be called off the UI thread: it reads `.ideae.toml` and asks the
    /// system who listens.
    pub(super) fn own_places(&self) -> crate::browser::Places {
        let (root, socket, slot) = (self.root.clone(), self.hook_socket.clone(), self.port_slot);
        Arc::new(move || {
            let listening = crate::hostfs::listening(&root, socket.as_deref());
            let services = crate::project_config::resolve(&root).config.service;
            own_places(services.iter().filter_map(|service| Some((service.name.clone(), service.port(slot)?))).collect(), listening.into_iter().map(|l| (l.name, l.port)).collect())
        })
    }

    /// The agent's turn ended: the Web tabs that show the task's own site
    /// load it again, when that is set. A page of elsewhere (documentation,
    /// a site looked at) is not the task's to reload.
    pub fn reload_own_pages(&mut self, cx: &mut Context<Self>) {
        if !crate::state::with_settings(|s| s.web_reload_after_turn) {
            return;
        }
        let pages: Vec<(Entity<crate::browser::BrowserView>, u16)> = self
            .tabs
            .iter()
            .filter_map(|tab| match &tab.kind {
                // The user's own tabs are theirs to reload.
                TabKind::Browser(page) if !page.read(cx).is_user() => Some((page.clone(), page.read(cx).own_port()?)),
                _ => None,
            })
            .collect();
        if pages.is_empty() {
            return;
        }
        let places = self.own_places();
        cx.spawn(async move |_, cx| {
            let own: HashSet<u16> = cx.background_spawn(async move { places() }).await.into_iter().map(|place| place.port).collect();
            for (page, port) in pages {
                if own.contains(&port) {
                    let _ = page.update(cx, |page, _| page.load_again());
                }
            }
        })
        .detach();
    }

    /// Every few seconds while the Run panel is in view: the ports the
    /// task's processes listen on.
    pub(super) fn watch_listening(&mut self, cx: &mut Context<Self>) {
        // A remote task's are asked of its daemon there: no socket here to go by.
        let socket = self.hook_socket.clone();
        if socket.is_none() && !crate::hosts::is_remote(&self.root) {
            return;
        }
        let root = self.root.clone();
        self._listening_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let (root, socket) = (root.clone(), socket.clone());
                let ports = cx
                    .background_spawn(async move {
                        crate::hostfs::listening(&root, socket.as_deref())
                    })
                    .await;
                let shown = this.update(cx, |t, cx| {
                    if t.listening != ports {
                        t.listening = ports;
                        cx.notify();
                    }
                    t.panel_shown(RightPane::Run) && t.visible
                });
                if !matches!(shown, Ok(true)) {
                    let _ = this.update(cx, |t, _| t._listening_poll = None);
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        }));
    }

    /// Rereads `.ideae.toml` and, without one, looks for what to suggest.
    pub(super) fn refresh_services(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let (resolved, found) = cx.background_spawn(async move { (crate::project_config::resolve(&root), crate::services::detect(&root)) }).await;
            let _ = this.update(cx, |this, cx| {
                match resolved.error {
                    None => {
                        this.services = resolved.config.service;
                        this.auto.configured = resolved.config.task;
                        this.services_error = None;
                    }
                    Some(e) => this.services_error = Some(e),
                }
                let known: HashSet<String> = this.services.iter().map(|s| s.name.clone()).collect();
                this.services_found = found.into_iter().filter(|f| !known.contains(&f.service.name)).collect();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn add_found_service(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(found) = self.services_found.get(ix).cloned() else { return };
        // A remote task's file is on its host: written off the UI thread.
        if crate::hosts::is_remote(&self.root) {
            self.services_found.remove(ix);
            let root = self.root.clone();
            cx.spawn(async move |this, cx| {
                let added = cx.background_spawn(async move { crate::services::add(&root, &found.service) }).await;
                let _ = this.update(cx, |t, cx| {
                    if let Err(e) = added {
                        t.services_error = Some(e);
                    }
                    t.refresh_services(cx);
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if let Err(e) = crate::services::add(&self.root, &found.service) {
            self.services_error = Some(e);
        }
        self.services_found.remove(ix);
        self.refresh_services(cx);
        cx.notify();
    }

    /// What the project seems to run and `.ideae.toml` lacks, each with Add.
    pub(super) fn render_found(&self, mut panel: Stateful<Div>, heading: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.services_found.is_empty() {
            return panel;
        }
        let muted = cx.theme().muted_foreground;
        panel = panel.child(div().px_3().pt_2().text_xs().text_color(muted).child(heading));
        for (ix, found) in self.services_found.iter().enumerate() {
            let s = &found.service;
            panel = panel.child(
                h_flex()
                    .id(("found", ix))
                    .px_3()
                    .py_1()
                    .gap_2()
                    .hover(|d| d.bg(cx.theme().accent))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(h_flex().gap_2().child(s.name.clone()).when_some(s.port, |row, p| {
                                row.child(div().text_xs().text_color(muted).child(format!(":{p}")))
                            }))
                            .child(div().text_xs().text_color(muted).truncate().child(format!("{} · {}", s.command, found.source))),
                    )
                    .child(
                        Button::new(("add-found", ix))
                            .xsmall()
                            .outline()
                            .label("Add")
                            .tooltip(format!("Write it to {} at the repository root", crate::services::FILE))
                            .on_click(cx.listener(move |this, _, _, cx| this.add_found_service(ix, cx))),
                    ),
            );
        }
        panel
    }

    /// Ports something of the task listens on that no service describes.
    pub(super) fn render_listening(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let described: Vec<u16> = self.services.iter().filter_map(|s| s.port(self.port_slot)).collect();
        let ports: Vec<_> = self.listening.iter().filter(|l| !described.contains(&l.port)).cloned().collect();
        if ports.is_empty() {
            return panel;
        }
        let muted = cx.theme().muted_foreground;
        panel = panel.child(div().px_3().pt_2().text_xs().text_color(muted).child("LISTENING"));
        for l in ports {
            let url = format!("http://localhost:{}", l.port);
            panel = panel.child(
                h_flex()
                    .id(("listening", l.port as usize))
                    .px_3()
                    .py_1()
                    .gap_2()
                    .hover(|d| d.bg(cx.theme().accent))
                    .child(div().text_color(crate::theme::signals(cx).good).child("●"))
                    .child(div().child(format!(":{}", l.port)))
                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(format!("{} {}", l.name, l.pid)))
                    .child(
                        Button::new(("listening-open", l.port as usize))
                            .xsmall()
                            .ghost()
                            .label("Open")
                            .tooltip(format!("Open {url} in a Web tab"))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_browser(&url, window, cx))),
                    ),
            );
        }
        panel
    }

    pub(super) fn render_run_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let mut panel = v_flex().id("run-panel").size_full().overflow_y_scroll().track_scroll(&self.run_scroll).text_sm();
        panel = self.render_auto(panel, cx);
        if let Some(error) = &self.services_error {
            panel = panel.child(div().px_3().py_2().child(crate::copying::message("services-error", error.clone(), crate::theme::signals(cx).bad, cx)));
        }
        if self.services.is_empty() {
            panel = panel.child(
                v_flex()
                    .gap_2()
                    .px_3()
                    .py_3()
                    .child(div().font_semibold().child("Services"))
                    .child(div().text_xs().text_color(muted).child(
                        "Dev servers and workers this task runs. Each task gets its own ports, \
                         so several branches run side by side; its terminals, the agent's too, \
                         get them as IDEAE_PORT_<NAME>.",
                    )),
            );
            panel = self.render_listening(panel, cx);
            panel = self.render_found(panel, "FOUND IN THE PROJECT", cx);
            return panel
                .child(
                    v_flex()
                        .gap_1()
                        .px_3()
                        .py_3()
                        .child(
                            Button::new("set-up-services")
                                .small()
                                .outline()
                                .label("Set up services…")
                                .tooltip("Project settings: services, and what runs for every new task")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(TaskEvent::Auto(AutoAsk::Settings)))),
                        )
                        .child(
                            Button::new("describe-services")
                                .small()
                                .ghost()
                                .label(format!("Describe by hand in {}…", crate::services::FILE))
                                .on_click(cx.listener(|this, _, window, cx| this.create_services_file(window, cx))),
                        )
                        .child(div().text_xs().text_color(muted).child(format!(
                            "{} goes to the repository root; commit it so every task has the same services.",
                            crate::services::FILE
                        ))),
                )
                .into_any_element();
        }
        let running: Vec<String> = self.running_services(cx).into_iter().map(|(n, _)| n).collect();
        panel = panel.child(div().px_3().pt_2().text_xs().text_color(muted).child("SERVICES"));
        for (ix, service) in self.services.iter().enumerate() {
            let name = service.name.clone();
            let on = running.contains(&name);
            let port = service.port(self.port_slot);
            let command = service.expand(&service.command, &self.services, self.port_slot);
            let action = |id: &'static str, label: &'static str, tip: String, f: fn(&mut TaskView, &str, &mut Window, &mut Context<TaskView>)| {
                let name = name.clone();
                Button::new((id, ix)).xsmall().ghost().label(label).tooltip(tip).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    f(this, &name, window, cx);
                    cx.notify();
                }))
            };
            panel = panel.child(
                h_flex()
                    .id(("service", ix))
                    .px_3()
                    .py_1()
                    .gap_2()
                    .hover(|d| d.bg(cx.theme().accent))
                    .child(div().text_color(if on { crate::theme::signals(cx).good } else { muted }).child(if on { "●" } else { "○" }))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(h_flex().gap_2().child(name.clone()).when_some(port, |row, p| {
                                row.child(div().text_xs().text_color(muted).child(format!(":{p}")))
                            }))
                            .child(div().text_xs().text_color(muted).truncate().child(command)),
                    )
                    .when(on, |row| {
                        row.child(action("svc-logs", "Logs", "Its terminal".into(), |t, n, w, cx| {
                            if let Some(ix) = t.service_ix(n, cx) {
                                t.activate(ix, w, cx);
                            }
                        }))
                        .child(action("svc-restart", "↻", "Restart".into(), |t, n, w, cx| {
                            t.stop_service(n, w, cx);
                            t.start_service(n, w, cx);
                        }))
                        .child(action("svc-stop", "■", "Stop".into(), TaskView::stop_service))
                    })
                    .when(!on, |row| row.child(action("svc-start", "▶", "Start".into(), TaskView::start_service)))
                    .when(service.url.is_some(), |row| {
                        let url = service.url(&self.services, self.port_slot).unwrap_or_default();
                        row.child(action("svc-open", "Open", format!("Open {url} in a Web tab"), TaskView::open_service))
                    }),
            );
        }
        panel = self.render_listening(panel, cx);
        panel = self.render_found(panel, "ALSO IN THE PROJECT", cx);
        let panel = panel.child(
            h_flex().px_3().py_2().child(
                Button::new("edit-services")
                    .xsmall()
                    .ghost()
                    .label(format!("Edit {}", crate::services::FILE))
                    .on_click(cx.listener(|this, _, window, cx| this.create_services_file(window, cx))),
            ),
        );
        panel.into_any_element()
    }
}

/// The task's own addresses: its services by their names, then what else
/// its processes listen on, by the program that does.
fn own_places(services: Vec<(String, u16)>, listening: Vec<(String, u16)>) -> Vec<crate::browser::Place> {
    let up = |port: u16| listening.iter().any(|(_, at)| *at == port);
    let mut places: Vec<crate::browser::Place> = services.iter().map(|(name, port)| crate::browser::Place { label: name.clone(), port: *port, up: up(*port) }).collect();
    for (program, port) in &listening {
        if !places.iter().any(|place| place.port == *port) {
            places.push(crate::browser::Place { label: program.clone(), port: *port, up: true });
        }
    }
    places
}

#[cfg(test)]
mod own_tests {
    use super::own_places;

    #[test]
    fn a_task_s_own_addresses_are_its_services_and_what_it_listens_on() {
        let places = own_places(vec![("web".into(), 3010), ("api".into(), 8090)], vec![("node".into(), 3010), ("vite".into(), 5173)]);
        let told: Vec<(&str, u16, bool)> = places.iter().map(|p| (p.label.as_str(), p.port, p.up)).collect();
        assert_eq!(told, [("web", 3010, true), ("api", 8090, false), ("vite", 5173, true)], "a service by its name, up or not; what else listens by its program");
        assert_eq!(places[0].address(), "http://localhost:3010");
        // A page is the task's own by its port; one of elsewhere has none of this machine.
        assert_eq!(crate::browser::local_port("http://127.0.0.1:3010/cart?x=1"), Some(3010));
        assert_eq!(crate::browser::local_port("https://docs.rs/gpui"), None);
    }
}
