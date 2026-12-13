//! Projects on other machines ([`crate::hosts`]): a task of theirs opens
//! once its host is connected, its ideae-server put there and its daemon
//! reached; the agents there report to the window as local ones do.

use super::*;
use gpui_kit::component::Disableable as _;

/// Something to do once a host is connected.
pub(super) type Then = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

impl Workspace {
    /// A project on another machine, from the command line:
    /// `ssh://me@box/home/me/proj`.
    pub fn add_remote_project(&mut self, url: &str) -> Option<usize> {
        let (host, there) = crate::hosts::parse_url(url)?;
        Some(self.add_remote_root(&host, &there))
    }

    fn add_remote_root(&mut self, host: &str, there: &Path) -> usize {
        let key = crate::hosts::join(host, there);
        let ix = self.add_project_root(key.clone());
        let p = &mut self.projects[ix];
        // Its worktrees are not listed here yet: its main thread is there from the start.
        if !p.tasks.iter().any(|t| t.main) {
            p.tasks.insert(0, TaskEntry { rec: crate::state::TaskRecord { path: key, main: true, ..Default::default() }, ..Default::default() });
        }
        ix
    }

    /// Adds a project of another machine: asks there that the folder is
    /// in a git repository, and keys it by the repository's own folder as
    /// git names it there (links followed), the one its worktrees list.
    /// Field by field, or a whole address in the first; how it is read is
    /// shown under them. Open till it is added: what goes wrong is said in it.
    pub fn add_remote_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let machine = field("me@box, an alias of ~/.ssh/config, or a whole address", window, cx);
        let port = field("22", window, cx);
        let path = field("/home/me/project or ~/project", window, cx);
        let via = field("optional: me@hub, a machine that reaches it", window, cx);
        let status: std::rc::Rc<std::cell::RefCell<AddStatus>> = Default::default();
        let read = {
            let (machine, port, path, via) = (machine.clone(), port.clone(), path.clone(), via.clone());
            move |cx: &App| {
                let value = |input: &Entity<InputState>| input.read(cx).value().to_string();
                remote_target(&value(&machine), &value(&port), &value(&path), &value(&via))
            }
        };
        let apply = {
            let (read, status) = (read.clone(), status.clone());
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if status.borrow().busy {
                    return;
                }
                let (host, path) = match read(cx) {
                    Ok(target) => target,
                    Err(e) => {
                        *status.borrow_mut() = AddStatus { error: Some(e), ..AddStatus::default() };
                        return window.refresh();
                    }
                };
                *status.borrow_mut() = AddStatus { busy: true, ..AddStatus::default() };
                window.refresh();
                let status = status.clone();
                let label = crate::hosts::label(&host);
                this.check_remote_project(
                    host,
                    path,
                    Some(Box::new(move |result, window, cx| {
                        // Closed meanwhile: what came of it is told apart, and no other dialog is closed for it.
                        let closed = status.borrow().closed;
                        match (result, closed) {
                            (Ok(()), false) => window.close_dialog(cx),
                            (Ok(()), true) => {}
                            (Err(e), false) => *status.borrow_mut() = AddStatus { error: Some(e), ..AddStatus::default() },
                            (Err(e), true) => window.push_notification(Notification::error(e).title(format!("{label}: not added")), cx),
                        }
                        window.refresh();
                    })),
                    window,
                    cx,
                );
            }
        };
        let this = cx.weak_entity();
        let focused = std::rc::Rc::new(std::cell::Cell::new(false));
        window.open_dialog(cx, move |dialog, _, _| {
            let (machine, port, path, via, focused, this, apply, read, status) = (machine.clone(), port.clone(), path.clone(), via.clone(), focused.clone(), this.clone(), apply.clone(), read.clone(), status.clone());
            let busy = status.borrow().busy;
            let closing = status.clone();
            dialog
                .title("Add a project on another machine")
                .w(px(560.))
                .on_close(move |_, _, _| closing.borrow_mut().closed = true)
                .on_ok({
                    let (this, apply) = (this.clone(), apply.clone());
                    move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| apply(this, window, cx));
                        false
                    }
                })
                .content(move |content, window, cx| {
                    if !focused.replace(true) {
                        let machine = machine.clone();
                        window.defer(cx, move |window, cx| machine.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    let muted = cx.theme().muted_foreground;
                    let labelled = |label: &'static str, input: &Entity<InputState>| v_flex().gap_1().child(div().text_xs().text_color(muted).child(label)).child(Input::new(input));
                    // How it is read, as typed; what went wrong, once tried.
                    let said = status.borrow().clone();
                    let reading = match (&said.error, said.busy, read(cx)) {
                        (Some(e), _, _) => div().text_xs().text_color(cx.theme().danger).child(e.clone()),
                        (None, true, Ok((host, path))) => div().text_xs().text_color(muted).child(format!("Looking for the repository {path} on {}…", crate::hosts::label(&host))),
                        (None, _, Ok((host, path))) => div().text_xs().text_color(muted).child(read_as(&host, &path)),
                        (None, _, Err(_)) => div().text_xs().text_color(muted).child("ssh reaches it as your terminal does (keys, ~/.ssh/config). Its agents and terminals run there, and go on while this window is closed."),
                    };
                    content.child(
                        v_flex()
                            .gap_3()
                            .child(h_flex().gap_2().items_end().child(div().flex_1().child(labelled("Machine", &machine))).child(div().w(px(90.)).child(labelled("Port", &port))))
                            .child(labelled("Repository there", &path))
                            .child(labelled("Through another machine", &via))
                            .child(reading),
                    )
                })
                .footer(h_flex().justify_end().child(Button::new("add-remote-project").primary().label(if busy { "Adding…" } else { "Add" }).disabled(busy).on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| apply(this, window, cx));
                })))
        });
    }

    /// `path` on `host`: added once ssh finds a git repository there.
    /// `then`: told how it went (the dialog it was asked from); none, and a failure is notified.
    pub(crate) fn check_remote_project(&mut self, host: String, path: String, then: Option<Added>, window: &mut Window, cx: &mut Context<Self>) {
        // `~/x` is the shell's to read there; the rest as it is.
        let quote = ideae_core::shell::posix;
        let place = match path.strip_prefix("~/") {
            Some(rest) => format!("~/{}", quote(rest)),
            None => quote(&path),
        };
        let line = format!("cd {place} && git rev-parse --show-toplevel");
        cx.spawn_in(window, async move |this, cx| {
            let to = host.clone();
            let found = cx
                .background_spawn(async move {
                    #[cfg(unix)]
                    return crate::daemon::remote::run(&crate::daemon::remote::Remote::for_host(&to), &line, None);
                    #[cfg(not(unix))]
                    {
                        let _ = (line, to);
                        Err::<String, String>("Projects on other machines need ideae on Linux or macOS for now".into())
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let label = crate::hosts::label(&host);
                let result = match found.map(|top| top.lines().last().unwrap_or_default().trim().to_string()) {
                    Ok(top) if top.starts_with('/') => {
                        let ix = this.add_remote_root(&host, Path::new(&top));
                        this.open_main(ix, window, cx);
                        Ok(())
                    }
                    Ok(_) => Err(format!("{path} on {label} is not in a git repository.")),
                    Err(e) => Err(crate::hosts::explain_ssh(&host, &e)),
                };
                match (then, result) {
                    (Some(then), result) => then(result, window, cx),
                    (None, Err(e)) => window.push_notification(Notification::error(e).title(format!("{label}: not added")), cx),
                    (None, Ok(())) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The host of a remote project, and how its link is: connecting, not
    /// reached (why, in words: a click tries again), being made anew (its
    /// agents go on there meanwhile), or nothing to say.
    pub(crate) fn host_state(&self, path: &Path) -> Option<(String, HostState)> {
        let (host, _) = crate::hosts::split(path)?;
        if self.hosts.host_waiting.contains_key(&host) {
            return Some((host, HostState::Connecting));
        }
        if let Some(why) = self.hosts.host_failed.get(&host) {
            return Some((host, HostState::Failed(why.clone())));
        }
        #[cfg(unix)]
        if crate::daemon::client::for_path(path).is_some() && !crate::hostfs::reachable(path) {
            return Some((host, HostState::Reconnecting));
        }
        Some((host, HostState::Up))
    }

    /// A host not reached, tried again (a click on its state).
    pub(crate) fn retry_host(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.hosts.host_failed.remove(&host).is_none() || self.hosts.host_waiting.contains_key(&host) {
            return;
        }
        self.hosts.host_waiting.insert(host.clone(), Vec::new());
        self.connect_host(host, window, cx);
        cx.notify();
    }

    /// Does `then` now if `path`'s host is connected (or `path` is here),
    /// else once it is: it is being connected.
    pub(super) fn with_host(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>, then: Then) {
        let Some((host, _)) = crate::hosts::split(path) else { return then(self, window, cx) };
        #[cfg(unix)]
        if crate::daemon::client::for_path(path).is_some() {
            return then(self, window, cx);
        }
        self.hosts.host_then.entry(host.clone()).or_default().push(then);
        if !self.hosts.host_waiting.contains_key(&host) {
            self.hosts.host_failed.remove(&host);
            self.hosts.host_waiting.insert(host.clone(), Vec::new());
            self.connect_host(host, window, cx);
        }
        cx.notify();
    }

    /// What ssh asks, asked here: a password or a passphrase hidden as it
    /// is typed, a host's key to trust as it is. Put away, it is answered no.
    #[cfg(unix)]
    pub(super) fn ask_for_ssh(&mut self, ask: crate::askpass::Ask, window: &mut Window, cx: &mut Context<Self>) {
        let secret = ask.is_secret();
        let input = cx.new(|cx| InputState::new(window, cx).masked(secret));
        let reply = std::rc::Rc::new(std::cell::RefCell::new(Some(ask.reply)));
        let prompt: SharedString = ask.prompt.trim().to_string().into();
        let answer = {
            let (input, reply) = (input.clone(), reply.clone());
            move |given: bool, cx: &mut App| {
                if let Some(reply) = reply.borrow_mut().take() {
                    let _ = reply.send(given.then(|| input.read(cx).value().to_string()));
                }
            }
        };
        // A host not met: its key's fingerprint, and whether to trust it; no word to type.
        if !secret {
            window.open_dialog(cx, move |dialog, _, _| {
                let (trust, cancel, close, prompt) = (answer.clone(), answer.clone(), answer.clone(), prompt.clone());
                dialog
                    .title("A machine not met before")
                    .w(px(520.))
                    .on_close(move |_, _, cx| close(false, cx))
                    .content(move |content, _, cx| {
                        content.child(v_flex().gap_2().child(div().text_sm().child(prompt.clone())).child(
                            div().text_xs().text_color(cx.theme().muted_foreground).child("Trusted, its key is kept in ~/.ssh/known_hosts, as ssh in a terminal keeps it."),
                        ))
                    })
                    .footer(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new("ssh-host-cancel").label("Cancel").on_click(move |_, window, cx| {
                                cancel(false, cx);
                                window.close_dialog(cx);
                            }))
                            .child(Button::new("ssh-host-trust").primary().label("Trust and connect").on_click({
                                let input = input.clone();
                                move |_, window, cx| {
                                    input.update(cx, |i, cx| i.set_value("yes", window, cx));
                                    trust(true, cx);
                                    window.close_dialog(cx);
                                }
                            })),
                    )
            });
            return;
        }
        let focused = std::rc::Rc::new(std::cell::Cell::new(false));
        window.open_dialog(cx, move |dialog, _, _| {
            let (input, focused, prompt) = (input.clone(), focused.clone(), prompt.clone());
            let (ok, cancel, close) = (answer.clone(), answer.clone(), answer.clone());
            dialog
                .title("ssh asks")
                .w(px(480.))
                .on_ok(move |_, _, cx| {
                    ok(true, cx);
                    true
                })
                .on_cancel(move |_, _, cx| {
                    cancel(false, cx);
                    true
                })
                .on_close(move |_, _, cx| close(false, cx))
                .content(move |content, window, cx| {
                    if !focused.replace(true) {
                        let input = input.clone();
                        window.defer(cx, move |window, cx| input.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    content.child(v_flex().gap_2().child(div().text_sm().child(prompt.clone())).child(Input::new(&input)).child(
                        div().text_xs().text_color(cx.theme().muted_foreground).child("Kept nowhere: asked again only when the link to it is made anew."),
                    ))
                })
        });
    }

    /// Whether `path` is a task of a host not connected yet. It is then
    /// being connected, and the task loads once it is: into view if it is
    /// the one in view then (pending.rs).
    pub(super) fn waits_for_host(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((host, _)) = crate::hosts::split(path) else { return false };
        #[cfg(unix)]
        if crate::daemon::client::for_path(path).is_some() {
            return false;
        }
        if let Some(entry) = self.entry_mut(path) {
            entry.live.busy.get_or_insert_with(|| "connecting…".into());
        }
        // Being connected already (for a task, or for what waits on it).
        let first = !self.hosts.host_waiting.contains_key(&host);
        let waiting = self.hosts.host_waiting.entry(host.clone()).or_default();
        if !waiting.iter().any(|p| p == path) {
            waiting.push(path.to_path_buf());
        }
        if first {
            self.hosts.host_failed.remove(&host);
            self.connect_host(host, window, cx);
        }
        cx.notify();
        true
    }

    #[cfg(not(unix))]
    fn connect_host(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        self.hosts.host_then.remove(&host);
        let waiting = self.hosts.host_waiting.remove(&host).unwrap_or_default();
        for path in waiting {
            if let Some(entry) = self.entry_mut(&path) {
                entry.live.busy = None;
            }
            self.not_opened(&path, window, cx);
        }
        window.push_notification(Notification::error("Projects on other machines need ideae on Linux or macOS for now.").title(format!("{host} not reached")), cx);
    }

    #[cfg(unix)]
    fn connect_host(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        let hook_tx = self.hook_tx.clone();
        cx.spawn_in(window, async move |this, cx| {
            let to = host.clone();
            let live = hook_tx.clone();
            let connected = cx
                .background_spawn(async move {
                    let (remote, hooks) = crate::daemon::install::ensure(crate::daemon::remote::Remote::for_host(&to))?;
                    crate::agents::set_host_hooks(&to, hooks);
                    let host = to.clone();
                    let connected = crate::daemon::remote::connect(remote, move |hook| {
                        let _ = live.send_blocking(here(&host, hook.event()));
                    })?;
                    // Its agents there ask the window (ideae's MCP server) through a socket of yours there.
                    let unreached = connected.0.wire().and_then(|wire| wire.reach_window(&crate::mcp::socket()).err()).map(|e| crate::hosts::explain_ssh(&to, &e));
                    // Its store: its projects' tasks and their work are there, not here.
                    let store = crate::machine::open_remote(&to, connected.0.clone()).inspect_err(|e| eprintln!("ideae: the store of {to} not opened: {e}")).ok();
                    Ok::<_, String>((connected, unreached, store))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let waiting = this.hosts.host_waiting.remove(&host).unwrap_or_default();
                let then = this.hosts.host_then.remove(&host).unwrap_or_default();
                for path in &waiting {
                    if let Some(entry) = this.entry_mut(path) {
                        entry.live.busy = None;
                    }
                }
                match connected {
                    Ok(((daemon, earlier), unreached, store)) => {
                        if let Some(why) = unreached {
                            let told = format!("Its agents there have no ideae tools (open files, problems, the check, other agents) until the link is made again: {why}");
                            window.push_notification(Notification::warning(told).title(format!("{}: the window not reached from there", crate::hosts::label(&host))), cx);
                        }
                        this.hosts.host_failed.remove(&host);
                        crate::daemon::client::add_remote(host.clone(), daemon);
                        // Its tasks as the machine has them, before any of them starts.
                        if let Some(machine) = store {
                            this.take_in_host(&host, machine, true, window, cx);
                        }
                        // What its agents reported while no window listened.
                        for hook in earlier {
                            let at = hook.at;
                            let _ = hook_tx.send_blocking(agent::HookEvent { replayed: Some(at), ..here(&host, hook.event()) });
                        }
                        // Its worktrees, as made there by anyone.
                        this.sync_worktrees(window, cx);
                        for then in then {
                            then(this, window, cx);
                        }
                        // In view if still looked at (the one shown is the one in view), what was typed meanwhile to its agent.
                        for path in waiting {
                            this.made(&path, None, Vec::new(), window, cx);
                        }
                    }
                    Err(e) => {
                        let why = crate::hosts::explain_ssh(&host, &e);
                        let drafts: Vec<String> = waiting.iter().filter_map(|path| this.not_opened(path, window, cx)).collect();
                        let draft = (!drafts.is_empty()).then(|| drafts.join("\n\n"));
                        let told = super::pending::with_draft(why.clone(), draft, cx);
                        window.push_notification(Notification::error(told).title(format!("{} not reached", crate::hosts::label(&host))), cx);
                        this.hosts.host_failed.insert(host.clone(), why);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

}

/// How a remote project's link is, as its row in the sidebar tells.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HostState {
    Up,
    Connecting,
    /// Being made anew: its agents go on there meanwhile.
    #[cfg_attr(not(unix), allow(dead_code))]
    Reconnecting,
    /// The last try failed, for this (in words).
    Failed(String),
}

/// What the dialog of a project there is told of its adding.
pub(crate) type Added = Box<dyn FnOnce(Result<(), String>, &mut Window, &mut Context<Workspace>)>;

#[derive(Clone, Default)]
struct AddStatus {
    busy: bool,
    error: Option<String>,
    /// The dialog went (Esc, ×) while its project was looked for.
    closed: bool,
}

/// The host (as keys name it, [`crate::hosts`]) and the path there of the
/// dialog's fields: a whole address in the first (with no path of its own),
/// or field by field.
fn remote_target(machine: &str, port: &str, path: &str, via: &str) -> Result<(String, String), String> {
    let (machine, port, path, via) = (machine.trim(), port.trim(), path.trim(), via.trim());
    if path.is_empty() {
        if let Some((host, there)) = crate::hosts::parse_target(machine) {
            let host = match (via.is_empty(), crate::hosts::hop(&host).1) {
                (false, None) => format!("{via}>{host}"),
                _ => host,
            };
            return Ok((host, there));
        }
    }
    if machine.is_empty() {
        return Err("Which machine: me@box, or an alias of ~/.ssh/config.".into());
    }
    if machine.contains(['/', ' ', '>']) {
        return Err("A machine is me@box or an alias, with nothing after it; its path goes below.".into());
    }
    if !port.is_empty() && !port.chars().all(|c| c.is_ascii_digit()) {
        return Err("A port is a number.".into());
    }
    if via.contains(['/', ' ', '>']) {
        return Err("One machine on the way at most: me@hub, or me@hub:2222.".into());
    }
    if path.is_empty() {
        return Err("Where the repository is there: /home/me/project, or ~/project.".into());
    }
    let mut host = machine.to_string();
    if !port.is_empty() {
        host = format!("{host}:{port}");
    }
    if !via.is_empty() {
        host = format!("{via}>{host}");
    }
    Ok((host, path.to_string()))
}

/// How an address is read, in words.
fn read_as(host: &str, path: &str) -> String {
    let (first, beyond) = crate::hosts::hop(host);
    let named = |h: &str| match h.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())) {
        Some((name, port)) => format!("{name}, port {port}"),
        None => h.to_string(),
    };
    match beyond {
        Some(beyond) => format!("{path} on {}, which ssh reaches through {}.", named(beyond), named(first)),
        None => format!("{path} on {}.", named(first)),
    }
}

/// A report from `host`: the paths it names (a worktree an agent makes,
/// a file it edits) are paths there, keyed as the window keys them.
#[cfg(unix)]
fn here(host: &str, mut event: agent::HookEvent) -> agent::HookEvent {
    let key = |path: &str| crate::hosts::join(host, Path::new(path)).display().to_string();
    event.worktree = event.worktree.as_deref().map(key);
    event.file = event.file.as_deref().filter(|f| f.starts_with('/')).map(key).or(event.file);
    event
}

/// The window's other machines: tasks waiting for theirs, what failed, what it does not show.
#[derive(Default)]
pub(crate) struct Hosts {
    /// Projects of each connected machine this window does not show (its
    /// sidebar offers them: "box: 3 more projects"), by host: path and name.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub more_elsewhere: std::collections::BTreeMap<String, Vec<(PathBuf, String)>>,
    /// Tasks of hosts being connected, by host ([`hosts_ui`]), and the one
    /// to show when its host is.
    pub(super) host_waiting: std::collections::BTreeMap<String, Vec<PathBuf>>,
    /// What waits for a host to be connected to be done ([`hosts_ui`]).
    pub(super) host_then: std::collections::BTreeMap<String, Vec<hosts_ui::Then>>,
    /// Hosts the last try to connect failed, and why (in words): told by
    /// their projects until tried again.
    pub(super) host_failed: std::collections::BTreeMap<String, String>,
}

#[cfg(test)]
#[path = "hosts_ui/tests/form.rs"]
mod form_tests;

#[cfg(all(test, unix))]
#[path = "hosts_ui/tests/hosts_ui.rs"]
mod tests;
