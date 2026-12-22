//! The window closed (its ×: the daemon's agents stay), the app quit (Exit: they end), a restart; what is
//! asked first.

use super::*;

impl Workspace {
    /// The window's ×: the window goes, the daemon's agents and terminals
    /// stay for the next one.
    pub fn close_window(&mut self, cx: &mut Context<Self>) {
        #[cfg(unix)]
        if crate::daemon::client::get().is_some() {
            self.keep_terminals = true;
        }
        // Other machines' agents go on there; the links go.
        #[cfg(unix)]
        for daemon in crate::daemon::client::remotes() {
            daemon.disconnect();
        }
        self.save(cx);
        cx.quit();
    }

    /// What every open task's databases would lose.
    fn sql_at_risk(&self, cx: &App) -> Vec<String> {
        self.views().iter().flat_map(|v| v.read(cx).sql_at_risk(cx)).collect()
    }

    /// Asks before `then` when a transaction is open or cell changes wait
    /// anywhere; true when it asked, and `then` waits for the answer.
    pub fn ask_about_sql(&mut self, window: &mut Window, cx: &mut Context<Self>, then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> bool {
        let files = self.sql_at_risk(cx);
        self.ask_losing_sql(files, window, cx, then)
    }

    pub(crate) fn ask_losing_sql(&mut self, files: Vec<String>, window: &mut Window, cx: &mut Context<Self>, then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> bool {
        if files.is_empty() {
            return false;
        }
        let this = cx.weak_entity();
        let then = Rc::new(then);
        let description = format!("{}: an uncommitted transaction or cell changes not saved will be lost.", files.join(", "));
        crate::dialogs::confirm(window, cx, this, crate::dialogs::Ask::new("Lose database changes?", "Lose them", crate::dialogs::Danger::GoneForGood).told(description), move |w, window, cx| then(w, window, cx));
        true
    }

    /// The window's ×, from the menu bar: without a daemon to keep the
    /// agents, that is a quit, and asks as one.
    pub fn close_or_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(unix)]
        if crate::daemon::client::get().is_some() {
            if !self.ask_about_sql(window, cx, |w, _, cx| w.close_window(cx)) {
                self.close_window(cx);
            }
            return;
        }
        self.request_quit(window, cx)
    }

    /// Exit: ends every agent and terminal, after a word when any run.
    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask_about_sql(window, cx, |w, _, cx| {
            w.keep_terminals = false;
            w.save(cx);
            cx.quit();
        }) {
            return;
        }
        let running = self.views().len();
        if running == 0 {
            self.save(cx);
            return cx.quit();
        }
        let busy = self.views().iter().filter(|v| v.read(cx).agent_busy() || v.read(cx).question_busy()).count();
        let mut description = format!(
            "Stops the agents and terminals of {running} running task{}",
            if running == 1 { "" } else { "s" }
        );
        if busy > 0 {
            description.push_str(&format!(", {busy} of them working right now"));
        }
        description.push_str(". Closing the window (×) keeps them running instead.");
        let this = cx.weak_entity();
        crate::dialogs::confirm(window, cx, this, crate::dialogs::Ask::new("Quit ideae?", "Quit", crate::dialogs::Danger::No).told(description), |w, _, cx| {
            w.keep_terminals = false;
            w.save(cx);
            cx.quit();
        });
    }

    pub fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.updates.restarting {
            return;
        }
        self.updates.restarting = true;
        cx.notify();
        self.save(cx);
        self.keep_terminals = true;
        cx.spawn_in(window, async move |this, cx| {
            // The new window's tabs open these Chromes' profiles: closed before it starts.
            let started = cx
                .background_spawn(crate::procs::on_thread(|| {
                    crate::browser::quit();
                    crate::desktop::spawn_again()
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| match started {
                Ok(()) => cx.quit(),
                Err(e) => {
                    // Their Chromes were closed for the window that did not come: the pages open again as they are shown.
                    crate::browser::resume();
                    for view in this.views() {
                        view.update(cx, |t, cx| t.put_pages_to_sleep(cx));
                    }
                    this.keep_terminals = false;
                    this.updates.restarting = false;
                    cx.notify();
                    window.push_notification(Notification::error(e.to_string()).title("Restart"), cx)
                }
            });
        })
        .detach();
    }

    /// Terminals end their whole session (the agent and whatever it
    /// started in the background); nothing of a task outlives the app.
    /// A restart leaves the daemon's terminals running for the next
    /// window; any other quit ends them with everything else.
    pub(super) fn at_quit(&mut self, cx: &mut Context<Self>) {
        // First, whatever comes after: a window started meanwhile opens the same profiles.
        let browsers = std::thread::spawn(crate::browser::quit);
        self.save(cx);
        // Its changes to other machines' projects there before their links close.
        crate::machine::flush_remote(std::time::Duration::from_secs(3));
        if self.keep_terminals {
            for view in self.views() {
                view.update(cx, |t, cx| t.save_all_now(cx));
            }
            #[cfg(unix)]
            for daemon in crate::daemon::client::get().into_iter().chain(crate::daemon::client::remotes()) {
                daemon.leaving();
            }
        } else {
            let seen = self.hook_socket.as_ref().map(|socket| crate::procs::task_processes(None, socket)).unwrap_or_default();
            for view in self.views() {
                view.update(cx, |t, cx| t.shut_down_at_quit(cx));
            }
            self.teardown_at_quit();
            #[cfg(unix)]
            if let Some(daemon) = crate::daemon::client::get() {
                daemon.shutdown();
            }
            // Exit ends the agents of other machines too, and ssh's links to
            // them; the window's × leaves them.
            // Each host at once (each waits a moment at most), what lies beyond a
            // first host before any link to one is closed.
            #[cfg(unix)]
            {
                let remotes = crate::daemon::client::remotes();
                let ending: Vec<_> = remotes
                    .iter()
                    .cloned()
                    .map(|daemon| {
                        std::thread::spawn(move || {
                            daemon.shutdown();
                            daemon.close_beyond();
                        })
                    })
                    .collect();
                for done in ending {
                    let _ = done.join();
                }
                for daemon in remotes {
                    daemon.close_master();
                }
            }
            // Here, not on the tasks' threads: the app exits next.
            if let Some(socket) = self.hook_socket.clone() {
                crate::procs::end_task_strays(None, &socket, seen, crate::procs::clock());
            }
        }
        crate::procs::end_child_sessions();
        let _ = browsers.join();
        crate::predict::quit();
        crate::db::quit();
        crate::procs::end_if_stuck();
    }
}
