//! The workspace made for its window: the state read in, the globals it sets, what it listens to, its tick, the
//! tasks of the last run.

use super::*;

/// When the window's tick (every 3 seconds) does something, by its count `n` since the start.
enum When {
    Each,
    /// `n % every == at`.
    Every(u32, u32),
    /// What only reads the local repositories: every half minute, every five saving power (`n % often == at`).
    Often(u32),
}

type Tend = fn(&mut Workspace, u32, &mut Window, &mut Context<Workspace>);

/// What the tick does, in this order.
const TICK: &[(When, Tend)] = &[
    (When::Each, |this, _, window, cx| {
        this.save_later(cx);
        this.check_build(window, cx);
        // While an agent of the group in view works; a turn's end reads it too.
        if this.active_group.clone().is_some_and(|group| !this.group_settled(&group, cx)) {
            this.refresh_variant_info(false, window, cx);
        }
    }),
    // What malloc holds free goes back to the system now and
    // then, not only when the window is left: one worked in
    // all day is seldom left. A trim holds the arena the UI
    // allocates from: only while nothing is typed. Within two
    // minutes of something large going; every ten minutes
    // anyway, for what many small ones left.
    (When::Each, |_, n, _, _| {
        if crate::procs::quiet_for(std::time::Duration::from_secs(5)) {
            if n % 200 == 100 {
                crate::procs::trim_memory_later();
            }
            if n % 40 == 20 {
                crate::procs::trim_memory();
            }
        }
    }),
    // Tickets open: Starred's and With sessions' tickets not read yet, soon after they come (a task made, a star).
    (When::Each, |this, _, window, cx| {
        if this.tickets.shown {
            if this.tickets.stale {
                this.read_ticket_lists(window, cx);
            } else {
                this.read_missing_tickets(false, window, cx);
            }
        }
    }),
    (When::Every(u32::MAX, 1), |this, _, window, cx| {
        this.welcome_agents(window, cx);
        this.offer_agent_hooks(window, cx);
    }),
    // Every six hours, the first time soon after start; a
    // checkout's fetch is cheap, so every hour.
    (When::Every(1200, 3), |this, n, window, cx| {
        if n % 7200 == 3 || crate::update::source().is_some() {
            this.check_update(false, window, cx);
        }
    }),
    // The list of tasks follows worktrees made elsewhere.
    (When::Often(0), |this, _, window, cx| {
        this.sync_worktrees(window, cx);
        // Tasks come and go with their worktrees.
        if this.tell_what_is_hidden() {
            cx.notify();
        }
    }),
    // Every two minutes: a battery runs down slowly.
    (When::Every(40, 5), |this, _, window, cx| this.look_at_battery(window, cx)),
    (When::Each, |this, _, _, cx| this.keep_awake(cx)),
    (When::Every(2, 0), |this, _, _, cx| this.restart_lost_language_servers(cx)),
    (When::Every(10, 0), |this, _, window, cx| {
        this.sleep_idle_language_servers(cx);
        this.tend_questions(window, cx);
        this.refresh_prs(false, window, cx);
        this.refresh_merged_branches(window, cx);
    }),
    (When::Often(1), |this, _, window, cx| this.refresh_touched(false, window, cx)),
    (When::Each, |this, n, window, cx| {
        if n % often() == 4 {
            this.refresh_usage(window, cx);
        } else {
            this.follow_working_plans(window, cx);
        }
    }),
    (When::Every(5, 2), |this, _, _, cx| this.fetch_bases(cx)),
    // The team's settings: a minute after its file changed, five for a project elsewhere.
    (When::Every(20, 11), |this, n, window, cx| {
        this.read_team_layers_of(n % 100 == 11, cx);
        this.read_key_history(window, cx);
    }),
    // Once a day, the first soon after start.
    (When::Every(28_800, 5), |this, _, _, cx| this.clean_up_archives(cx)),
    // Hourly, the first two minutes after start: new insights of each project.
    (When::Every(1_200, 40), |this, _, _, cx| this.count_new_insights(cx)),
    // Hourly, the first soon after start: deferred tasks whose day came.
    (When::Every(1_200, 7), |this, _, window, cx| this.wake_deferred(window, cx)),
];

/// The period of `When::Often`, as power saving has it now.
fn often() -> u32 {
    if crate::lsp::POWER_SAVING.load(std::sync::atomic::Ordering::Relaxed) { 100 } else { 10 }
}

impl Workspace {
    #[cfg(test)]
    pub fn new(
        repos: Vec<PathBuf>,
        agent: Option<Option<String>>,
        appearance: Option<Appearance>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_state(state::load(), repos, agent, appearance, window, cx)
    }

    /// As `new`, with the state already read.
    pub fn with_state(
        mut saved: State,
        repos: Vec<PathBuf>,
        agent: Option<Option<String>>,
        appearance: Option<Appearance>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let appearance = Self::set_globals(&mut saved, appearance, window, cx);
        let (hook_tx, hook_rx, bridge, hook_socket) = Self::listen_for_hooks();
        let agent_override = agent;
        // This machine's projects and tasks are its store's: its daemon's, or this window's where there is none.
        let store = crate::machine::open(&mut saved);
        Self::follow_store(window, cx);
        // What ssh asks (a password, a passphrase) for a project on another machine.
        #[cfg(unix)]
        {
            let (ask_tx, ask_rx) = async_channel::unbounded::<crate::askpass::Ask>();
            if crate::askpass::socket().is_none() && !cfg!(test) {
                let _ = crate::askpass::listen(move |ask| {
                    let _ = ask_tx.send_blocking(ask);
                })
                .inspect_err(|e| eprintln!("ssh's questions not asked here: {e}"));
            }
            Self::pump(ask_rx, None, window, cx, |this, ask, window, cx| this.ask_for_ssh(ask, window, cx));
        }
        // Chat agents' questions through ideae's MCP server, each about its
        // own worktree. Tests leave the socket to the app, but one that asks through it.
        let (mcp_tx, mcp_rx) = async_channel::unbounded::<(crate::mcp::Request, async_channel::Sender<crate::mcp::Answer>)>();
        if !cfg!(test) || std::env::var_os("IDEAE_TEST_MCP").is_some() {
            let _ = crate::mcp::listen(move |request, answer| {
                let _ = mcp_tx.send_blocking((request, answer));
            })
            .inspect_err(|e| eprintln!("ideae's MCP server off: {e}"));
        }
        Self::pump(mcp_rx, None, window, cx, |this, (request, answer), window, cx| this.on_mcp(request, answer, window, cx));

        // Reports wait until the tasks of the last run are back: one for a
        // task not loaded yet would be lost.
        let (restored_tx, restored_rx) = async_channel::bounded::<()>(1);
        Self::pump(hook_rx, Some(restored_rx), window, cx, |this, event, window, cx| this.on_hook(event, window, cx));

        let (taps, subscriptions) = Self::watch_window(window, cx);

        // A clicked notification brings the window up on its task.
        let (open_task_tx, open_task_rx) = async_channel::unbounded::<(PathBuf, Option<u32>)>();
        Self::pump(open_task_rx, None, window, cx, |this, (path, question), window, cx| {
            window.activate_window();
            match question {
                Some(n) => this.show_question(&path, n, window, cx),
                None => this.focus_task(&path, window, cx),
            }
        });

        // A ticket asked for from outside (deep_link): its task, or a new one.
        let (asked_tx, asked_rx) = async_channel::unbounded::<String>();
        // Not in the tests: one process's windows would take each other's.
        if !cfg!(test) {
            crate::deep_link::connect(asked_tx);
            crate::deep_link::listen();
        }
        Self::pump(asked_rx, None, window, cx, |this, line, window, cx| this.open_asked(&line, window, cx));

        // Closing the window the window manager's way is the same as ×.
        let closing = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            // Open transactions end with the window: asked first, the window stays meanwhile.
            let asked = closing.update(cx, |w, cx| w.ask_about_sql(window, cx, |w, _, cx| w.close_window(cx))).unwrap_or(false);
            if !asked {
                let _ = closing.update(cx, |w, cx| w.close_window(cx));
            }
            !asked
        });

        cx.observe_keystrokes(|_, _, _, _| crate::procs::input_now()).detach();
        let tick = Self::tick(window, cx);

        let mut this = Self {
            projects: Vec::new(),
            active: None,
            sidebar: crate::sidebar::Sidebar::new(&saved, window, cx),
            presenting: saved.presenting.as_ref().map(|p| present::Presenting::new(p.kept.iter().cloned().collect(), p.since)),
            spaces: saved.spaces.clone(),
            space: saved.space_id.clone(),
            last_in_space: Default::default(),
            agent_override,
            hook_socket,
            _bridge: bridge,
            appearance,
            power: Default::default(),
            window_left: None,
            desk: Default::default(),
            told_unlisted: saved.told_unlisted,
            #[cfg(target_os = "macos")]
            window_buttons_y: None,
            taps,
            groups: variants::Groups::new(window, cx),
            active_group: None,
            group_card: None,
            used: Default::default(),
            polling: Default::default(),
            sysmon: {
                cx.new(crate::sysmon::SysMon::new)
            },
            saves: Default::default(),
            restoring: Vec::new(),
            crew: crew::Crew::from_records(&saved.crew),
            link_asks: Default::default(),
            store,
            hosts: Default::default(),
            send_next_prompt: false,
            next_files: Vec::new(),
            made_aside: false,
            naming_tasks: Default::default(),
            asides: Default::default(),
            _subscriptions: subscriptions,
            _tick: tick,
            requested_origin: None,
            origin_offset: Point::default(),
            open_task_tx,
            window_place: saved.window.clone(),
            updates: Default::default(),
            keep_terminals: false,
            overlap: Default::default(),
            insight: Default::default(),
            fetched: Default::default(),
            ticket_trouble: Default::default(),
            tickets: tickets_view::Tickets::shown(saved.tickets_shown, saved.tickets_folded.clone()),
            build: crate::build_watch::BuildWatch::new(),
            auto: Default::default(),
            archive_dir: crate::archive::root(),
            waking: Default::default(),
            settings_opening: false,
            hook_tx: hook_tx.clone(),
        };
        this.started(&saved, repos, restored_tx, window, cx);
        this
    }

    /// What the state sets for the whole app: settings, theme, fonts, the side's layout. The appearance to draw in.
    fn set_globals(saved: &mut State, appearance: Option<Appearance>, window: &mut Window, cx: &mut Context<Self>) -> Appearance {
        saved.normalize_layers();
        // Keys an older version kept in the state go to the sealed store.
        let mut settings = saved.settings.clone();
        if settings.agents.iter_mut().fold(false, |any, p| p.seal_secrets() || any) {
            state::set_settings(settings);
        } else {
            state::init_settings(&saved.settings);
        }
        cx.background_spawn(async { crate::lsp::look_for_servers() }).detach();
        let appearance = appearance
            .or_else(|| saved.appearance.as_deref().and_then(Appearance::parse))
            .unwrap_or(Appearance::Auto);
        theme::choose(&saved.settings.theme, saved.settings.dark_theme(), cx);
        theme::set_color_blind(saved.settings.color_blind);
        theme::set_code_font(&saved.settings.code_font, cx);
        theme::set_ligatures(saved.settings.ligatures, cx);
        theme::apply(appearance, window, cx);
        crate::lsp::POWER_SAVING.store(saved.power_saving, std::sync::atomic::Ordering::Relaxed);
        crate::learn::restore(saved.learn_counts.clone());
        // A global: tests running alongside would flip it under edit.rs's test of it.
        if !cfg!(test) {
            gpui_kit::base::input::HUMP_WORDS.store(saved.settings.hump_words, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(width) = saved.side_panel_width {
            cx.set_global(SidePanelWidth(px(width)));
        }
        cx.set_global(gpui_kit::component::diff::DiffExpansionLines(saved.settings.diff_expand_lines as usize));
        #[cfg(target_os = "macos")]
        crate::mac_notify::of_the_window();
        debug_aids::notify_at_start();
        // A task's Chrome can be started by its agent before any web tab is drawn.
        crate::browser::note_screen(window.scale_factor());
        let side = crate::task::SideLayout::default();
        let below = crate::task::SideLayout::with_tabs(saved.side_lower.unwrap_or(side.below), !saved.side_tabs_above);
        cx.set_global(crate::task::SideLayout { below, split: saved.side_split.map(px) });
        crate::zoom::init(saved.zoom, cx);
        appearance
    }

    /// What `rx` brings, handed to `f` on the UI thread as it comes (once `after` is done, given one) until the
    /// workspace is gone.
    pub(super) fn pump<T: 'static>(
        rx: async_channel::Receiver<T>,
        after: Option<async_channel::Receiver<()>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            if let Some(after) = after {
                let _ = after.recv().await;
            }
            while let Ok(item) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| f(this, item, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// What the window is followed in: its keystrokes for a modifier tapped twice, its appearance, being left
    /// and come back to, the theme, the app's quit, where it is.
    fn watch_window(window: &mut Window, cx: &mut Context<Self>) -> (Rc<std::cell::RefCell<crate::everywhere::Taps>>, Vec<Subscription>) {
        // Search everywhere's keys where they are a modifier tapped twice: seen as keystrokes, never bound.
        let taps: Rc<std::cell::RefCell<crate::everywhere::Taps>> = Rc::default();
        let tapped = {
            let (taps, here) = (taps.clone(), window.window_handle().window_id());
            cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle().window_id() != here {
                    return;
                }
                let keys = state::with_settings(|s| s.keys.get("search_everywhere").cloned()).unwrap_or_else(|| crate::keymap::find("search_everywhere").map(|s| s.default_keys()).unwrap_or_default());
                let Some(modifier) = crate::everywhere::tapped_modifier(&keys) else { return };
                if taps.borrow_mut().keystroke(&event.keystroke, modifier, std::time::Instant::now()) {
                    window.dispatch_action(Box::new(crate::SearchEverywhere), cx);
                }
            })
        };
        let subscriptions = vec![
            tapped,
            cx.observe_window_appearance(window, |this: &mut Self, window, cx| {
                if this.appearance == Appearance::Auto {
                    theme::apply(Appearance::Auto, window, cx);
                }
            }),
            // Leaving the window saves edited files, as JetBrains IDEs do.
            cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                this.looked_at_in_view(window, cx);
                // Here, not only in render: a window left behind others may not be drawn again.
                this.sync_sysmon(&state::settings(), window, cx);
                if !window.is_window_active() {
                    this.window_left.get_or_insert_with(std::time::Instant::now);
                    for view in this.views() {
                        view.update(cx, |t, cx| t.autosave_all(cx));
                    }
                    crate::procs::trim_memory();
                } else {
                    this.window_left = None;
                    // Back at the window: the task in view has its servers again.
                    this.in_view(cx, |t, cx| t.wake_language_servers(cx));
                }
            }),
            // Every theme change, from the switcher or the OS, recolors the terminals.
            cx.observe_global::<gpui_kit::component::Theme>(|this: &mut Self, cx| {
                let colors = theme::terminal_colors(cx);
                for view in this.views() {
                    view.update(cx, |t, cx| t.set_terminal_colors(&colors, cx));
                }
            }),
            cx.on_app_quit(|this: &mut Self, cx| {
                this.at_quit(cx);
                async {}
            }),
        ];

        cx.observe_window_bounds(window, |this: &mut Self, window, _| {
            let (bounds, maximized, fullscreen) = match window.window_bounds() {
                WindowBounds::Windowed(b) => (b, false, false),
                WindowBounds::Maximized(b) => (b, true, false),
                WindowBounds::Fullscreen(b) => (b, false, true),
            };
            if let Some((asked, at)) = this.requested_origin {
                let offset = bounds.origin - asked;
                let small = offset.x.abs() < px(150.) && offset.y.abs() < px(150.);
                if at.elapsed() < std::time::Duration::from_secs(3) && !maximized && small {
                    this.origin_offset = offset;
                }
            }
            let origin = bounds.origin - this.origin_offset;
            this.window_place = Some(state::WindowPlace {
                x: f32::from(origin.x),
                y: f32::from(origin.y),
                width: f32::from(bounds.size.width),
                height: f32::from(bounds.size.height),
                maximized,
                fullscreen,
            });
        })
        .detach();
        (taps, subscriptions)
    }

    /// Saves now and then, and picks up worktrees made outside the app: `TICK`, every 3 seconds.
    fn tick(window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            let mut n = 0u32;
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                n += 1;
                let alive = this.update_in(cx, |this, window, cx| {
                    let often = often();
                    for (when, tend) in TICK {
                        let now = match *when {
                            When::Each => true,
                            When::Every(every, at) => n % every == at,
                            When::Often(at) => n % often == at,
                        };
                        if now {
                            tend(this, n, window, cx);
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
    }

    /// The workspace made: the tasks of the last run back, the repositories of the command line added, what the
    /// start has to tell told.
    fn started(&mut self, saved: &State, repos: Vec<PathBuf>, restored_tx: async_channel::Sender<()>, window: &mut Window, cx: &mut Context<Self>) {
        self.restore(saved, window, cx);
        self.resolve_projects(cx);
        // Tasks of before get their links once the teams' layers are read.
        self.read_team_layers(cx);
        self.read_key_history(window, cx);
        if self.tell_what_is_hidden() {
            cx.notify();
        }
        // A presentation that was on is on again, with all that goes with it.
        if self.presenting.is_some() {
            self.apply_presenting(cx);
        }

        // Repositories named on the command line join the list; the first one
        // comes into view when nothing else is.
        let mut first_cli = None;
        let repos = if repos.is_empty() && self.projects.is_empty() {
            std::env::current_dir().ok().filter(|d| git::main_worktree(d).is_some()).into_iter().collect()
        } else {
            repos
        };
        for repo in repos {
            let added = match repo.to_str().filter(|r| r.starts_with("ssh://")) {
                Some(url) => self.add_remote_project(url),
                None => self.add_project(&repo),
            };
            if let Some(ix) = added {
                first_cli.get_or_insert(ix);
            }
        }
        if self.active.is_none() {
            if let Some(ix) = first_cli {
                self.open_main(ix, window, cx);
            }
        }
        self.sync_worktrees(window, cx);
        if crate::desktop::can_list() {
            cx.spawn_in(window, async move |this, cx| {
                let desk = cx.background_spawn(async { crate::desktop::standing() }).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.desk = desk;
                    this.tell_unlisted(window, cx);
                    cx.notify();
                });
            })
            .detach();
        }
        Self::tell_of_the_start(window, cx);
        self.start_tickets(window, cx);
        Self::restore_the_rest(restored_tx, window, cx);
        debug_aids::press_keys(window, cx);
        self.debug_aids(window, cx);
    }

    /// What the start found, said once the window can show it: of this machine's store, a daemon replaced, a
    /// panic of the run before.
    fn tell_of_the_start(window: &mut Window, cx: &mut Context<Self>) {
        if let Some(note) = crate::machine::take_note() {
            cx.spawn_in(window, async move |_, cx| {
                let _ = cx.update(|window, cx| window.push_notification(Notification::warning(note).title("Your tasks"), cx));
            })
            .detach();
        }
        // The daemon of a login that ended, replaced at this start: why its agents ended.
        #[cfg(unix)]
        if crate::daemon::client::REPLACED_ANOTHER_LOGIN.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let note = "The terminals' daemon was left from a login that ended: no network there, and new terminals could not start. It was replaced and its terminals ended; agents go on with their conversations when started again.";
            cx.spawn_in(window, async move |_, cx| {
                let _ = cx.update(|window, cx| window.push_notification(Notification::info(note).title("Daemon of an earlier login"), cx));
            })
            .detach();
        }
        cx.spawn_in(window, async move |_, cx| {
            let Some((said, log)) = cx.background_spawn(async { crate::crash::take_last() }).await else { return };
            let _ = cx.update(|window, cx| {
                window.push_notification(Notification::error(format!("{said}\n{}", log.display())).title("ideae ended unexpectedly last time"), cx);
            });
        })
        .detach();
    }

    /// The other tasks of the last run come back a few milliseconds' worth
    /// at a time, the window drawn in between: it is there with the task in
    /// view, and not a frame is spent on each of the rest. Then the daemon's
    /// sessions no task shows are ended, and `restored_tx` lets reports in.
    fn restore_the_rest(restored_tx: async_channel::Sender<()>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                yield_now().await;
                let more = this.update_in(cx, |this, window, cx| {
                    let began = std::time::Instant::now();
                    while began.elapsed() < std::time::Duration::from_millis(6) {
                        let Some(path) = this.restoring.pop() else { break };
                        this.load(&path, window, cx);
                    }
                    cx.notify();
                    !this.restoring.is_empty()
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
            // Sessions no task shows any more (closed while the window was gone),
            // once every task's tabs are back: a task whose files are still being
            // read has not made its shells' and services' tabs yet. Not at all if
            // that takes long (a stalled disk): a session too many is left running.
            #[cfg(unix)]
            {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                loop {
                    let Ok(waiting) = this.update(cx, |this, cx| this.views().iter().any(|v| v.read(cx).is_restoring())) else { return };
                    if !waiting || std::time::Instant::now() > deadline {
                        break;
                    }
                    cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                }
                let _ = this.update(cx, |this, cx| {
                    if this.views().iter().any(|v| v.read(cx).is_restoring()) {
                        return;
                    }
                    if let Some(daemon) = crate::daemon::client::get() {
                        let keep = this.views().iter().flat_map(|v| v.read(cx).sessions(cx)).collect();
                        daemon.prune(keep);
                    }
                });
            }
            // Reports for a question's agent go to its tab, restored with the files.
            drop(restored_tx);
        })
        .detach();
    }
}
