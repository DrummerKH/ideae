//! `ideae --daemon`: owns the terminals (shells, agents) so they outlive the
//! window. Each terminal is a session: a pty running the user's shell set up
//! the way gpui-cn sets it up, its recent output kept for the next window
//! that attaches. Claude Code's hooks report here too, and the latest per
//! task is handed to every window.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use cn_pty::{ByteHandle, Detached as DetachedSink, LocalPty, LocalTerminalOptions, Sink as ByteSink, Viewport, WorkingDirectory};

use super::proto::{self, Fg, Frame, Hook, KIND_BYTES, KIND_REPLAY, Msg, Size, Spec};

/// Output kept per session for a window that attaches later.
const REPLAY_BYTES: usize = 2 << 20;
/// How long a daemon with no sessions and no window stays. With sessions it
/// stays: a closed window leaves the agents working.
const EMPTY: Duration = Duration::from_secs(60);

struct Session {
    handle: Arc<Mutex<Box<dyn ByteHandle>>>,
    sink: Arc<DetachedSink>,
    replay: VecDeque<u8>,
    attached: HashSet<u64>,
    /// Input the pty could not take yet.
    pending: Vec<u8>,
    fg: Option<Fg>,
    /// The grid the windows last asked for.
    size: Size,
    /// A program on pipes (an agent's host), not a shell on a pty.
    pipe: Option<Arc<super::pipe::Pipe>>,
    /// The window that opened it, as it says it is (`Owner`): across its links.
    owner: Option<String>,
    /// When it last printed: a chat agent's host writes while its turn runs.
    spoke: Option<Instant>,
}

#[derive(Default)]
struct Server {
    sessions: HashMap<String, Session>,
    clients: HashMap<u64, Client>,
    hooks: HashMap<String, Hook>,
    next_client: u64,
    alone_since: Option<Instant>,
    /// Folders watched for windows, by window and what they call them.
    watches: HashMap<(u64, String), crate::watch::Watch>,
}

/// Locked with `unwrap_or_else(PoisonError::into_inner)` everywhere, here
/// and for a session's handle: a thread that panicked holding it must not
/// leave every other one to panic at its next lock, the agents running on
/// with nothing serving them.
type Shared = Arc<Mutex<Server>>;

/// A window: where its frames go, and how many bytes of them wait to be
/// written to its socket.
struct Client {
    /// Frames, and whether they count as what waits for it: a reply to a
    /// call does not, a large one over a slow link being no window that
    /// stopped reading.
    tx: mpsc::Sender<(Vec<u8>, bool)>,
    queued: Arc<std::sync::atomic::AtomicUsize>,
    /// Its socket, to let go of a window that takes nothing.
    stream: UnixStream,
    /// It opened, asked or watched something: a window at work, not one
    /// that only said hello (a build asking what this daemon is).
    used: bool,
    /// When it last sent anything, and whether it pings (one over ssh does,
    /// every few seconds): one that stopped is a link gone that sshd has not
    /// noticed yet (a laptop asleep), no window at work.
    heard: Instant,
    pings: bool,
    /// Which window it is (`Owner`).
    owner: Option<String>,
}

impl Server {
    /// Whether `session` is window `client`'s to end: it alone is attached
    /// to it, or none is and that window opened it (by what it says it is);
    /// one of a window unknown, by this machine's own window when no other
    /// is at work (never by one of another machine: this one's desk may have
    /// agents here no window shows now).
    fn this_window_s(&self, client: u64, session: &Session) -> bool {
        if session.attached.iter().any(|c| *c != client) {
            return false;
        }
        if session.attached.contains(&client) {
            return true;
        }
        let me = self.clients.get(&client).and_then(|c| c.owner.as_ref());
        match (&session.owner, me) {
            (Some(owner), Some(me)) => owner == me,
            (Some(_), None) => false,
            (None, _) => !self.clients.get(&client).is_some_and(|c| c.pings) && !self.clients.iter().any(|(id, other)| *id != client && other.at_work()),
        }
    }
}

impl Client {
    fn at_work(&self) -> bool {
        at_work(self.used, self.pings, self.heard.elapsed())
    }
}

/// A window pinging every few seconds is gone when this long quiet.
const QUIET: Duration = Duration::from_secs(30);

fn at_work(used: bool, pings: bool, quiet: Duration) -> bool {
    used && (!pings || quiet < QUIET)
}

/// With this much waiting for a window, a session's output stays in its
/// pty until the window catches up: the program is held back, as by a
/// terminal that cannot keep up, instead of the daemon's memory filling.
const CLIENT_QUEUE_BYTES: usize = 4 << 20;
/// A window that takes nothing for this long (stopped, hung) is let go:
/// its programs run on, and it attaches again, to what they printed last,
/// when it is back. Queueing for it instead would fill the daemon.
const CLIENT_STALL: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 5 });

impl Server {
    /// A call's reply: as large as a file, and no sign of a window that is behind.
    fn reply(&self, client: u64, frame: Vec<u8>) {
        if let Some(client) = self.clients.get(&client) {
            let _ = client.tx.send((frame, false));
        }
    }

    fn send(&self, client: u64, frame: Vec<u8>) {
        if let Some(client) = self.clients.get(&client) {
            client.queue(frame);
        }
    }

    fn broadcast(&self, frame: &[u8]) {
        for client in self.clients.values() {
            client.queue(frame.to_vec());
        }
    }

    /// Whether one of these windows has too much waiting for it.
    fn behind(&self, clients: &HashSet<u64>) -> bool {
        clients.iter().filter_map(|c| self.clients.get(c)).any(Client::behind)
    }

    /// Closes the connections of those of these windows that are behind:
    /// what is queued for them goes, and they are sent nothing more.
    fn let_go(&mut self, clients: &HashSet<u64>) {
        for id in clients {
            if self.clients.get(id).is_some_and(Client::behind) {
                if let Some(client) = self.clients.remove(id) {
                    let _ = client.stream.shutdown(std::net::Shutdown::Both);
                }
            }
        }
    }
}

/// The most that ever waited for one window.
#[cfg(test)]
static MOST_QUEUED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Client {
    fn behind(&self) -> bool {
        self.queued.load(std::sync::atomic::Ordering::Relaxed) > CLIENT_QUEUE_BYTES
    }

    fn queue(&self, frame: Vec<u8>) {
        let len = frame.len();
        let queued = self.queued.fetch_add(len, std::sync::atomic::Ordering::Relaxed) + len;
        #[cfg(test)]
        MOST_QUEUED.fetch_max(queued, std::sync::atomic::Ordering::Relaxed);
        let _ = queued;
        if self.tx.send((frame, true)).is_err() {
            self.queued.fetch_sub(len, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

fn viewport(size: Size) -> Viewport {
    Viewport::new(size.cols.max(2), size.rows.max(2), size.cell_w.max(1), size.cell_h.max(1))
        .or_else(|| Viewport::new(80, 24, 8, 16))
        .expect("80x24 is a valid grid")
}

fn fg_of(handle: &Mutex<Box<dyn ByteHandle>>) -> Option<Fg> {
    let fg = handle.lock().ok()?.foreground()?;
    Some(Fg {
        pid: fg.pid(),
        name: fg.name().to_string(),
        argv: fg.argv().to_vec(),
        cwd: fg.cwd().map(|p| p.to_path_buf()),
        shell: fg.is_shell(),
    })
}

/// `adopt`: started by the daemon this one replaces, which waits on fd 3
/// to hand over its sessions.
pub fn run(adopt: bool) {
    let path = proto::socket_path();
    if let Err(e) = crate::paths::own_runtime_dir() {
        eprintln!("ideae daemon: {e}");
        return;
    }
    // Its login, read while it lives: a logout leaves the daemon, and Welcome tells it after one too.
    let _ = super::desktop_login();
    let shared: Shared = Arc::new(Mutex::new(Server { alone_since: Some(Instant::now()), ..Default::default() }));
    let mut handover = None;
    let mut mcp = None;
    handover::room(adopt);
    if adopt {
        match handover::receive(&shared) {
            Ok((channel, listener)) => (handover, mcp) = (Some(channel), listener),
            Err(e) => {
                eprintln!("ideae daemon: taking over failed: {e}");
                return;
            }
        }
    } else if UnixStream::connect(&path).is_ok() {
        return; // another daemon serves
    }
    // The old daemon's socket file goes; windows connect here from now on.
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else { return };
    if let Some(mut channel) = handover {
        let _ = channel.write_all(b"k");
    }
    if SERVE_MCP.load(std::sync::atomic::Ordering::Relaxed) {
        serve_mcp(mcp);
    }

    let house = shared.clone();
    std::thread::spawn(move || housekeeping(house));

    for stream in listener.incoming().flatten() {
        let shared = shared.clone();
        std::thread::spawn(move || serve(shared, stream));
    }
}

/// The windows' sockets reached here through ssh whose run is gone: sshd
/// leaves them. A window's MCP socket (`~/.ssh/ideae-mcp-<run>.sock`) that
/// takes no connection is no one's; a task's Chrome's (`ideae-cdp-<run>-
/// <port>.sock`) goes with its run's MCP socket, never asked itself (a
/// connection there wakes that Chrome). Not one just made: sshd binds it a
/// moment before it listens.
fn clear_window_sockets() {
    let Some(home) = std::env::var_os("HOME") else { return };
    let dir = std::path::Path::new(&home).join(".ssh");
    let old = |entry: &std::fs::DirEntry| !entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age < Duration::from_secs(10)));
    let entries: Vec<std::fs::DirEntry> = std::fs::read_dir(&dir).into_iter().flatten().flatten().collect();
    let name = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().into_owned();
    for entry in entries.iter().filter(|e| name(e).starts_with("ideae-mcp-") && name(e).ends_with(".sock") && old(e)) {
        if UnixStream::connect(entry.path()).is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    for entry in entries.iter().filter(|e| name(e).starts_with("ideae-cdp-") && name(e).ends_with(".sock") && old(e)) {
        let n = name(entry);
        let run = n.trim_start_matches("ideae-cdp-").rsplit_once('-').map(|(run, _)| run.to_string()).unwrap_or_default();
        if !run.is_empty() && !dir.join(format!("ideae-mcp-{run}.sock")).exists() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Foreground processes for the windows, and the end of an unattended daemon.
/// Whether an agent works here: one whose last report is of a turn under way
/// (a terminal agent's hooks), or a chat agent's host that wrote a moment
/// ago (it writes while its turn runs). Not a terminal that prints (a dev
/// server's log): what the window held the machine up for was agents.
fn agents_at_work(s: &Server) -> bool {
    let turns: Vec<(&str, bool)> = s.hooks.values().map(|h| (h.task.as_str(), matches!(event_of(h).status(), Some(crate::status::AgentStatus::Working)))).collect();
    let sessions: Vec<(&str, bool, Option<Duration>)> = s.sessions.iter().map(|(id, x)| (id.as_str(), x.pipe.is_some(), x.spoke.map(|at| at.elapsed()))).collect();
    at_work_of(&turns, &sessions)
}

/// `turns`: each agent's task and whether its turn is under way; `sessions`:
/// each one's id, whether it is a chat agent's host, how long since it wrote.
fn at_work_of(turns: &[(&str, bool)], sessions: &[(&str, bool, Option<Duration>)]) -> bool {
    let reported = turns.iter().any(|(task, working)| *working && sessions.iter().any(|(id, _, _)| id.starts_with(&format!("{task}#"))));
    reported || sessions.iter().any(|(_, host, spoke)| *host && spoke.is_some_and(|ago| ago < AT_WORK_FOR))
}

/// Printing this long ago still counts as at work: a turn's pauses for a tool, a thought.
const AT_WORK_FOR: Duration = Duration::from_secs(120);

/// This machine kept up while its agents work, as its Machine layer says
/// (`keep_awake`, `keep_awake_on_battery`): whichever window started them,
/// one of another machine too, with this machine's own window closed.
fn keep_awake(working: bool) {
    static AWAKE: Mutex<Option<crate::awake::Awake>> = Mutex::new(None);
    let setting = |key: &str| {
        STORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().and_then(|h| h.machine().settings.get(key).and_then(serde_json::Value::as_bool)).unwrap_or(true)
    };
    let (on, on_battery) = (setting("keep_awake"), setting("keep_awake_on_battery"));
    AWAKE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(Default::default).want(working && on, !on_battery);
}

fn housekeeping(shared: Shared) {
    let mut looked = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if looked.elapsed() >= Duration::from_secs(5) {
            looked = Instant::now();
            let working = agents_at_work(&shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
            keep_awake(working);
        }
        let unattended = {
            let s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            s.alone_since.is_some_and(|since| s.sessions.is_empty() && since.elapsed() > EMPTY)
        };
        // Its tests run it on a thread of theirs: its exit would end them all, with success.
        if unattended && !cfg!(test) {
            shutdown(&shared);
        }
        let handles: Vec<(String, Arc<Mutex<Box<dyn ByteHandle>>>)> = {
            let s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            s.sessions.iter().filter(|(_, x)| !x.attached.is_empty() && x.pipe.is_none()).map(|(id, x)| (id.clone(), x.handle.clone())).collect()
        };
        for (id, handle) in handles {
            let fg = fg_of(&handle);
            let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(session) = s.sessions.get_mut(&id) else { continue };
            if session.fg != fg {
                session.fg = fg.clone();
                let clients: Vec<u64> = session.attached.iter().copied().collect();
                let frame = proto::encode_msg(&Msg::Foreground { id, fg });
                for c in clients {
                    s.send(c, frame.clone());
                }
            }
        }
    }
}

fn serve(shared: Shared, stream: UnixStream) {
    let Ok(mut writer) = stream.try_clone() else { return };
    let (tx, rx) = mpsc::channel::<(Vec<u8>, bool)>();
    let client = {
        let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.next_client += 1;
        s.next_client
    };
    // Registered on Hello: `ideae --hook` connects only to report.
    let queued: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
    let written = queued.clone();
    let writer_thread = std::thread::spawn(move || {
        while let Ok((frame, counted)) = rx.recv() {
            let sent = writer.write_all(&frame);
            if counted {
                written.fetch_sub(frame.len(), std::sync::atomic::Ordering::Relaxed);
            }
            if sent.is_err() {
                break;
            }
        }
    });
    let mut reader = stream;
    let mut registered = false;
    // What the shared state was last told of this window: heard at, pings, used.
    let mut told = (Instant::now().checked_sub(Duration::from_secs(2)).unwrap_or_else(Instant::now), false, false);
    while let Ok(frame) = proto::read_frame(&mut reader) {
        // Told the shared state when it changes, and that it is heard once a second at most: not each keystroke.
        let (pings, used) = (matches!(frame, Frame::Msg(Msg::Ping)), matches!(frame, Frame::Bytes { kind: proto::KIND_CALL, .. } | Frame::Msg(Msg::Open { .. } | Msg::Watch { .. })));
        if (pings && !told.1) || (used && !told.2) || told.0.elapsed() >= Duration::from_secs(1) {
            if let Some(c) = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clients.get_mut(&client) {
                c.heard = Instant::now();
                c.pings |= pings;
                c.used |= used;
                told = (c.heard, c.pings, c.used);
            }
        }
        match frame {
            Frame::Bytes { kind: KIND_BYTES, id, bytes } => input(&shared, &id, &bytes),
            Frame::Bytes { kind: proto::KIND_CALL, id, bytes } => {
                let shared = shared.clone();
                // Its own thread: a slow git holds up nothing else.
                std::thread::spawn(move || {
                    let reply = match proto::unpack::<proto::Call>(&bytes) {
                        Some((proto::Call::Listening { task }, _)) => listening(&shared, &task),
                        Some((call @ (proto::Call::StoreOpen { .. } | proto::Call::StoreOpenHere | proto::Call::StoreSync | proto::Call::StoreGet | proto::Call::StoreReserve { .. }), body)) => store_call(&shared, client, call, body),
                        Some((proto::Call::Relay { port, socket }, _)) => match super::relay::set(client, port, socket, &|window| {
                            shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clients.get(&window).is_some_and(Client::at_work)
                        }) {
                            Ok(()) => (proto::Reply::default(), Vec::new()),
                            Err(e) => (proto::Reply { error: Some(e), ..Default::default() }, Vec::new()),
                        },
                        Some((call, body)) => super::calls::answer(call, body),
                        None => (proto::Reply { error: Some("a call not understood".into()), ..Default::default() }, Vec::new()),
                    };
                    let frame = proto::encode_bytes(proto::KIND_REPLY, &id, &proto::pack(&reply.0, &reply.1));
                    shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).reply(client, frame);
                });
            }
            Frame::Bytes { .. } => {}
            Frame::Msg(Msg::Hello { .. }) => {
                std::thread::spawn(clear_window_sockets);
                let Ok(stream) = reader.try_clone() else { break };
                let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                s.clients.insert(client, Client { tx: tx.clone(), queued: queued.clone(), stream, used: false, heard: Instant::now(), pings: false, owner: None });
                s.alone_since = None;
                registered = true;
                let welcome = Msg::Welcome {
                    protocol: proto::PROTOCOL,
                    version: crate::build::id(),
                    sessions: s.sessions.keys().cloned().collect(),
                    hooks: s.hooks.values().cloned().collect(),
                    ping: true,
                    socket: Some(proto::socket_path().display().to_string()),
                    calls: true,
                    watches: true,
                    opened: true,
                    app: NOTIFY.get().is_some(),
                    owners: true,
                    mcp_port: MCP.get().and_then(|l| l.local_addr().ok()).map(|a| a.port()),
                    login: super::desktop_login(),
                };
                s.send(client, proto::encode_msg(&welcome));
            }
            Frame::Msg(Msg::Open { id, spec, size }) => {
                shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(client, proto::encode_msg(&Msg::Opened { id: id.clone() }));
                open(&shared, client, id, spec, size)
            }
            Frame::Msg(Msg::Resize { id, size }) => {
                let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(session) = s.sessions.get_mut(&id) {
                    session.size = size;
                    let _ = session.handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).resize(viewport(size));
                }
            }
            Frame::Msg(Msg::Kill { id }) => kill(&shared, &id),
            Frame::Msg(Msg::Owner { owner }) => {
                if let Some(c) = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clients.get_mut(&client) {
                    c.owner = Some(owner);
                }
            }
            Frame::Msg(Msg::Prune { keep }) => {
                // Not one another window shows, nor one another opened (its link dropped).
                let s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let gone: Vec<String> = s.sessions.iter().filter(|(id, session)| !keep.contains(id) && s.this_window_s(client, session)).map(|(id, _)| id.clone()).collect();
                drop(s);
                for id in gone {
                    kill(&shared, &id);
                }
            }
            Frame::Msg(Msg::Shutdown) => {
                let s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                // A window of this machine with no other at work ends it all. One of another machine
                // (it pings, over ssh) never: this machine's own window may have agents here that
                // no window shows now (closed with ×).
                let from_elsewhere = s.clients.get(&client).is_some_and(|c| c.pings);
                if !from_elsewhere && !s.clients.iter().any(|(id, other)| *id != client && other.at_work()) {
                    drop(s);
                    shutdown(&shared);
                }
                // Another window at work here (a second laptop on this
                // server): what it shows goes on; only what this one alone
                // shows ends, and the daemon stays. One no window shows is
                // no one's to say: a window attaches again to all of its
                // own when its link is made anew, so it is not this one's.
                let mine: Vec<String> = s.sessions.iter().filter(|(_, session)| s.this_window_s(client, session)).map(|(id, _)| id.clone()).collect();
                drop(s);
                for id in mine {
                    kill(&shared, &id);
                }
                shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(client, proto::encode_msg(&Msg::Stays));
            }
            Frame::Msg(Msg::Watch { id, flat, deep }) => watch(&shared, client, id, flat, deep),
            Frame::Msg(Msg::Unwatch { id }) => {
                shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).watches.remove(&(client, id));
            }
            Frame::Msg(Msg::Ping) => shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(client, proto::encode_msg(&Msg::Pong)),
            Frame::Msg(Msg::Upgrade { exe }) => {
                // It returns only when the sessions stayed here.
                handover::give(&shared, &exe);
                shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(client, proto::encode_msg(&Msg::Stays));
            }
            Frame::Msg(Msg::Hook(mut hook)) => {
                hook.at = crate::paths::now();
                let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                // A window that comes later hears only this one: the reminder
                // after a turn, or the question after a tool call, keeps
                // what the agent said before it.
                if hook.said.is_none() {
                    hook.said = s.hooks.get(&hook.key()).filter(|before| carries(before, &hook)).and_then(|before| before.said.clone());
                }
                let asked = s.hooks.get(&hook.key()).and_then(|before| event_of(before).status()).is_some_and(|was| crate::status::asked_again(&was, &event_of(&hook)));
                // A subagent's tells nobody, unless it waits for you: its agent tells what matters.
                if s.clients.is_empty() && !asked && (hook.sub.child.is_none() || event_of(&hook).child_asks()) {
                    notify(&hook);
                }
                s.broadcast(&proto::encode_msg(&Msg::Hook(hook.clone())));
                // The agent's subagents of a turn before: not heard again by a window that comes.
                // (Codex tells no prompt: its turn's end with none left in the background.)
                let over = match hook.event.as_str() {
                    "SessionEnd" => true,
                    "UserPromptSubmit" => !hook.sub.automatic,
                    "Stop" => hook.sub.waiting.is_empty(),
                    _ => false,
                };
                if hook.sub.child.is_none() && over {
                    let prefix = format!("{}>", hook.key());
                    s.hooks.retain(|key, _| !key.starts_with(&prefix));
                }
                // A report of no status (a plan) is not where the agent is: a window that comes later hears the one before.
                if event_of(&hook).status().is_some() {
                    s.hooks.insert(hook.key(), hook);
                }
            }
            Frame::Msg(_) => {}
        }
    }
    let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    s.clients.remove(&client);
    s.watches.retain(|(of, _), _| *of != client);
    let mut alone = Vec::new();
    for (id, session) in s.sessions.iter_mut() {
        if session.attached.remove(&client) && session.attached.is_empty() && session.pipe.is_some() {
            alone.push(id.clone());
        }
    }

    if registered && s.clients.is_empty() {
        s.alone_since = Some(Instant::now());
    }
    drop(s);
    // Its Chrome's ports here, once it is no client (a port it asks for
    // meanwhile is refused): out of the lock, as their accepting threads end.
    super::relay::drop_owner(client);
    // An agent's host is told no window is there: what it asks now goes
    // to the desktop.
    for id in alone {
        input(&shared, &id, b"{\"m\":\"Detached\"}\n");
    }
    drop(tx);
    let _ = writer_thread.join();
}

/// This machine's store, kept here for every window (crate::store): opened
/// by the first window that asks, with its state.json.
static STORE: Mutex<Option<crate::store::host::Host>> = Mutex::new(None);

fn store_call(shared: &Shared, client: u64, call: proto::Call, body: &[u8]) -> (proto::Reply, Vec<u8>) {
    let failed = |e: String| (proto::Reply { error: Some(e), ..Default::default() }, Vec::new());
    let mut held = STORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // This machine's own: its state.json is the one an ideae here keeps.
    let (call, here) = match call {
        proto::Call::StoreOpenHere => {
            let file = crate::paths::state_file();
            let state = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).unwrap_or_else(|| serde_json::json!({}));
            let machine_rev = state.get("machine_rev").and_then(serde_json::Value::as_u64).unwrap_or(0);
            let dir = file.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
            let body = serde_json::to_vec(&state).unwrap_or_default();
            (proto::Call::StoreOpen { dir, state_file: file, machine_rev }, Some(body))
        }
        call => (call, None),
    };
    let body = here.as_deref().unwrap_or(body);
    match call {
        proto::Call::StoreOpen { dir, state_file, machine_rev } => {
            let note = match held.as_ref() {
                Some(host) if host.dir() == dir => None,
                Some(host) => return failed(format!("this daemon keeps the store of {}, not {}", host.dir().display(), dir.display())),
                None => {
                    let Ok(state) = serde_json::from_slice::<serde_json::Value>(body) else { return failed("a state not understood".into()) };
                    match crate::store::host::Host::open(&dir, &state_file, &state, machine_rev, true) {
                        Ok((host, note)) => {
                            *held = Some(host);
                            note
                        }
                        Err(e) => return failed(e),
                    }
                }
            };
            let machine = held.as_ref().map(|h| h.machine());
            (proto::Reply::default(), serde_json::to_vec(&serde_json::json!({ "machine": machine, "note": note })).unwrap_or_default())
        }
        proto::Call::StoreSync => {
            let Some(host) = held.as_mut() else { return failed(STORE_NOT_OPEN.into()) };
            #[derive(serde::Deserialize)]
            struct Asked {
                base: crate::store::Machine,
                wanted: crate::store::Machine,
                #[serde(default)]
                mirrors: bool,
            }
            let asked: Asked = match serde_json::from_slice(body) {
                Ok(asked) => asked,
                Err(e) => return failed(format!("a sync not understood: {e}")),
            };
            let before = host.machine().rev;
            let (rev, refused) = host.sync(client, &asked.base, &asked.wanted, asked.mirrors);
            drop(held);
            if rev != before {
                let s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let frame = proto::encode_msg(&Msg::StoreChanged { rev });
                for (&other, c) in &s.clients {
                    if other != client {
                        c.queue(frame.clone());
                    }
                }
            }
            let refused: Vec<String> = refused.iter().map(ToString::to_string).collect();
            (proto::Reply::default(), serde_json::to_vec(&serde_json::json!({ "rev": rev, "refused": refused })).unwrap_or_default())
        }
        proto::Call::StoreReserve { question_of } => {
            let Some(host) = held.as_mut() else { return failed(STORE_NOT_OPEN.into()) };
            let op = match question_of {
                Some(task) => crate::store::Op::ReserveQuestion { task },
                None => crate::store::Op::ReserveCrew,
            };
            match host.reserve(client, op) {
                Ok(n) => (proto::Reply::default(), n.to_string().into_bytes()),
                Err(e) => failed(e.to_string()),
            }
        }
        proto::Call::StoreGet => match held.as_ref() {
            Some(host) => (proto::Reply::default(), serde_json::to_vec(host.machine()).unwrap_or_default()),
            None => failed(STORE_NOT_OPEN.into()),
        },
        _ => failed("not a call of the store".into()),
    }
}

/// What a store call says to a daemon started since the window opened it: open it again.
pub const STORE_NOT_OPEN: &str = "the store is not open in this daemon";

/// The ports the sessions of `task` listen on: their leaders' sessions,
/// all they started in them.
fn listening(shared: &Shared, task: &str) -> (proto::Reply, Vec<u8>) {
    let prefix = format!("{task}#");
    let leaders: Vec<i32> = {
        let s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.sessions
            .iter()
            .filter(|(id, _)| id.starts_with(&prefix))
            .filter_map(|(_, session)| match &session.pipe {
                Some(pipe) => Some(pipe.pid() as i32),
                None => session.handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pty().map(|(_, pid)| pid as i32),
            })
            .collect()
    };
    let found = crate::procs::listening(&crate::procs::in_sessions(&leaders));
    let json: Vec<serde_json::Value> = found.iter().map(|l| serde_json::json!({ "port": l.port, "pid": l.pid, "name": l.name })).collect();
    (proto::Reply::default(), serde_json::to_vec(&json).unwrap_or_default())
}

/// Watches `flat` and `deep` for window `client` as `id`, telling it of
/// changes once a moment has gathered them.
fn watch(shared: &Shared, client: u64, id: String, flat: Vec<std::path::PathBuf>, deep: Vec<std::path::PathBuf>) {
    let key = (client, id.clone());
    // Out of the lock: a thousand folders take a moment to watch.
    let taken = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).watches.remove(&key);
    let mut watch = taken.unwrap_or_else(|| {
        let (weak, pending) = (Arc::downgrade(shared), Arc::new(std::sync::atomic::AtomicBool::new(false)));
        crate::watch::Watch::new(move || {
            if pending.swap(true, std::sync::atomic::Ordering::AcqRel) {
                return;
            }
            let (weak, pending, id) = (weak.clone(), pending.clone(), id.clone());
            std::thread::spawn(move || {
                // A save, a checkout, a build: their events come in bursts.
                std::thread::sleep(Duration::from_millis(150));
                pending.store(false, std::sync::atomic::Ordering::Release);
                if let Some(shared) = weak.upgrade() {
                    shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(client, proto::encode_msg(&Msg::Changed { id }));
                }
            });
        })
    });
    watch.sync(Arc::new(flat.into_iter().collect()), deep);
    let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // The window went meanwhile: nothing is kept for it.
    if s.clients.contains_key(&client) {
        s.watches.insert(key, watch);
    }
}

fn input(shared: &Shared, id: &str, bytes: &[u8]) {
    let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(session) = s.sessions.get_mut(id) else { return };
    if !session.pending.is_empty() {
        session.pending.extend_from_slice(bytes);
        return;
    }
    let written = session.handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).write(bytes).unwrap_or(bytes.len());
    session.pending.extend_from_slice(&bytes[written.min(bytes.len())..]);
}

fn open(shared: &Shared, client: u64, id: String, spec: Spec, size: Size) {
    let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(session) = s.sessions.get_mut(&id) {
        session.attached.insert(client);
        if session.pipe.is_some() {
            // It tells the window what it needs when the window asks.
            return;
        }
        // Attach: what it printed so far, then live output. The window asks
        // once its size holds: the same as before, and the replay fits as it
        // was printed, with nothing to draw again; another, and the program
        // is told it, which makes a full-screen one draw itself anew.
        let resized = session.size != size;
        session.size = size;
        let replay: Vec<u8> = session.replay.iter().copied().collect();
        let fg = session.fg.clone();
        let handle = session.handle.clone();
        s.send(client, proto::encode_bytes(KIND_REPLAY, &id, &replay));
        s.send(client, proto::encode_msg(&Msg::Foreground { id: id.clone(), fg }));
        drop(s);
        if resized {
            let _ = handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).resize(viewport(size));
        }
        return;
    }
    let (sink, detached) = ByteSink::detached();
    let mut pipe = None;
    let started: std::io::Result<Box<dyn ByteHandle>> = if spec.program.is_empty() {
        let mut options = LocalTerminalOptions::default().with_cwd(WorkingDirectory::Path(spec.cwd.clone()));
        for (name, value) in &spec.env {
            options = options.with_env(name.clone(), value.clone());
        }
        LocalPty::new(options).start(sink, viewport(size))
    } else {
        super::pipe::Pipe::start(&spec, sink).map(|p| {
            let p = Arc::new(p);
            pipe = Some(p.clone());
            Box::new(super::pipe::Handle(p)) as Box<dyn ByteHandle>
        })
    };
    let handle = match started {
        Ok(handle) => handle,
        Err(e) if pipe.is_none() && !spec.program.is_empty() => {
            let msg = format!("ideae: could not start {}: {e}\n", spec.program.join(" "));
            s.send(client, proto::encode_bytes(KIND_BYTES, &id, msg.as_bytes()));
            s.send(client, proto::encode_msg(&Msg::Exited { id, code: Some(127), signal: None }));
            return;
        }
        Err(e) => {
            let msg = format!("\r\nideae: could not start the shell: {e}\r\n");
            s.send(client, proto::encode_bytes(KIND_BYTES, &id, msg.as_bytes()));
            s.send(client, proto::encode_msg(&Msg::Exited { id, code: Some(127), signal: None }));
            return;
        }
    };
    if let Some(input) = &spec.input {
        let _ = handle.write(input.as_bytes());
    }
    let handle = Arc::new(Mutex::new(handle));
    let detached = Arc::new(detached);
    let owner = s.clients.get(&client).and_then(|c| c.owner.clone());
    s.sessions.insert(
        id.clone(),
        Session {
            handle: handle.clone(),
            sink: detached.clone(),
            replay: VecDeque::new(),
            attached: HashSet::from([client]),
            pending: Vec::new(),
            fg: None,
            size,
            pipe,
            owner,
            spoke: None,
        },
    );
    drop(s);
    let shared = shared.clone();
    std::thread::spawn(move || pump(shared, id, handle, detached));
}

/// The session's output to its windows, until the program ends.
fn pump(shared: Shared, id: String, handle: Arc<Mutex<Box<dyn ByteHandle>>>, sink: Arc<DetachedSink>) {
    let mut finished_at: Option<Instant> = None;
    let mut behind_since: Option<Instant> = None;
    let mut active_at = Instant::now();
    loop {
        {
            let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(session) = s.sessions.get(&id) else { return };
            if !Arc::ptr_eq(&session.handle, &handle) {
                return;
            }
            // Not taken from the pty while a window has megabytes to read yet.
            if !s.behind(&session.attached) {
                behind_since = None;
            } else if behind_since.get_or_insert_with(Instant::now).elapsed() < CLIENT_STALL {
                drop(s);
                std::thread::sleep(Duration::from_millis(5));
                continue;
            } else {
                let attached = session.attached.clone();
                s.let_go(&attached);
                behind_since = None;
            }
        }
        // Output, a write, the end of the reader wake it at once; the wait is
        // for a program that ended while something it started holds its
        // terminal. A session quiet for a while looks for that less often:
        // every terminal of every task woke the daemon five times a second.
        let wait = if active_at.elapsed() < Duration::from_secs(10) { Duration::from_millis(200) } else { Duration::from_secs(2) };
        let batch = sink.next(wait);
        let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(session) = s.sessions.get_mut(&id) else { return };
        if !Arc::ptr_eq(&session.handle, &handle) {
            return;
        }
        let mut frames = Vec::new();
        if !batch.output.is_empty() {
            session.spoke = Some(Instant::now());
        }
        if !batch.output.is_empty() || batch.writable || !session.pending.is_empty() {
            active_at = Instant::now();
        }
        for chunk in &batch.output {
            if session.pipe.is_none() {
                session.replay.extend(chunk.iter().copied());
                let excess = session.replay.len().saturating_sub(REPLAY_BYTES);
                session.replay.drain(..excess);
            }
            frames.push(proto::encode_bytes(KIND_BYTES, &id, chunk));
        }
        if batch.writable && !session.pending.is_empty() {
            let pending = std::mem::take(&mut session.pending);
            let written = handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).write(&pending).unwrap_or(pending.len());
            session.pending = pending[written.min(pending.len())..].to_vec();
        }
        let clients: Vec<u64> = session.attached.iter().copied().collect();
        for frame in frames {
            for &c in &clients {
                s.send(c, frame.clone());
            }
        }
        if batch.finished {
            finished_at.get_or_insert_with(Instant::now);
        }
        let status = handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).try_wait().ok().flatten();
        let gave_up = finished_at.is_some_and(|at| at.elapsed() > Duration::from_secs(2));
        if status.is_some() || gave_up {
            let (code, signal) = status.map_or((None, None), |st| (st.code(), st.signal().map(str::to_string)));
            s.sessions.remove(&id);
            let frame = proto::encode_msg(&Msg::Exited { id: id.clone(), code, signal });
            for &c in &clients {
                s.send(c, frame.clone());
            }
            return;
        }
    }
}

/// Ends a session's program and everything in its session.
fn kill(shared: &Shared, id: &str) {
    let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(session) = s.sessions.remove(id) else { return };
    // A task with no terminal left has no agent to report: what it last
    // said is not handed to the next window.
    if let Some((task, name)) = id.rsplit_once('#') {
        let prefix = format!("{task}#");
        // A question's agent: its own report goes with it.
        if let Some(agent) = name.strip_prefix("acp-").unwrap_or(name).strip_prefix("q-") {
            let key = format!("{task}#q-{agent}");
            let children = format!("{key}>");
            s.hooks.retain(|k, _| *k != key && !k.starts_with(&children));
        }
        if !s.sessions.keys().any(|other| other.starts_with(&prefix)) {
            s.hooks.retain(|_, hook| hook.task != task);
        }
    }
    drop(s);
    session.sink.close();
    session.handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).close();
}

fn shutdown(shared: &Shared) -> ! {
    let ids: Vec<String> = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).sessions.keys().cloned().collect();
    let handles: Vec<_> = ids
        .iter()
        .filter_map(|id| shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).sessions.remove(id))
        .map(|session| {
            session.sink.close();
            std::thread::spawn(move || session.handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).close())
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
    let _ = std::fs::remove_file(proto::socket_path());
    std::process::exit(0);
}

fn event_of(hook: &Hook) -> crate::status::HookEvent {
    hook.event()
}

/// Whether what was said before still holds for a later report without
/// words of its own: a turn's last words for the reminder after it, a tool
/// call's for the question about it.
fn carries(before: &Hook, now: &Hook) -> bool {
    use crate::status::AgentStatus::{Done, NeedsInput};
    if now.event != "Notification" {
        return false;
    }
    match (event_of(before).status(), event_of(now).status()) {
        (Some(Done), Some(Done)) => true,
        (Some(NeedsInput(_)), Some(NeedsInput(_))) => true,
        (_, Some(NeedsInput(_))) => before.event == "PreToolUse",
        _ => false,
    }
}

/// What tells the user of a report no window heard (the app's desktop
/// notification); a daemon on a server has none.
pub static NOTIFY: std::sync::OnceLock<fn(&Hook)> = std::sync::OnceLock::new();

/// Set by the app before [`run`]: its daemon serves ideae's MCP server over
/// HTTP to the Claude Code agents of its machine. ideae-server's does not:
/// the agents there reach a window elsewhere by `ideae-server --mcp`.
pub static SERVE_MCP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The MCP server's loopback socket, kept to hand to a successor.
static MCP: std::sync::OnceLock<std::net::TcpListener> = std::sync::OnceLock::new();

/// ideae's MCP server over HTTP: on the predecessor's socket, where its
/// agents look for it, or on a new one. Tokens are checked with the
/// window's key, read when first needed (the window makes it); each call
/// asked of the window of this state, which says when it is not there.
fn serve_mcp(taken: Option<std::net::TcpListener>) {
    let Some(listener) = taken.or_else(|| crate::mcp::http::bind().ok()) else { return };
    let Ok(copy) = listener.try_clone() else { return };
    let _ = MCP.set(copy);
    let key: Arc<Mutex<Option<Vec<u8>>>> = Arc::default();
    let verify = move |root: &std::path::Path, token: &str| {
        let mut key = key.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if key.as_deref().is_some_and(|key| crate::mcp::token_ok_with(key, root, token)) {
            return true;
        }
        // Not read yet, or made anew by the window since (its state's folder emptied).
        let read = std::fs::read(crate::mcp::key_file()).ok().filter(|k| k.len() == 32);
        if read.is_none() || read == *key {
            return false;
        }
        *key = read;
        key.as_deref().is_some_and(|key| crate::mcp::token_ok_with(key, root, token))
    };
    let window = crate::mcp::window_socket().display().to_string();
    let ask = move |request: crate::mcp::Request, waits: &dyn Fn() -> bool| crate::mcp::ask(&window, &request, waits);
    if let Err(e) = crate::mcp::http::serve(listener, Arc::new(verify), Arc::new(ask)) {
        eprintln!("ideae daemon: MCP over HTTP: {e}");
    }
}

fn notify(hook: &Hook) {
    if let Some(notify) = NOTIFY.get() {
        notify(hook);
    }
}

/// Moving the sessions to a daemon of a newer build without stopping their
/// programs: the pty masters pass over a socket pair (SCM_RIGHTS), the
/// programs never notice.
mod handover {
    use std::io::{Read, Write};
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use cn_pty::Sink as ByteSink;

    use super::{Session, Shared, pump};
    use crate::daemon::proto::{Handover, Handovers};

    const FD: RawFd = 3;

    /// Descriptors for many sessions: a daemon started from the desktop may
    /// open 256 on macOS, and a session takes several. One that takes over
    /// first closes what it only inherited: daemons before this one copied
    /// every pty for their successor with a plain `dup`, so the copies went
    /// from daemon to daemon until none was left for a handover.
    pub(super) fn room(adopted: bool) {
        // SAFETY: the limits are read and written in place; descriptors a
        // process opens itself are close-on-exec (the standard library's,
        // and the ones received here), so one that is not came with the exec.
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
                return;
            }
            if adopted {
                for fd in FD + 1..limit.rlim_cur.min(65536) as RawFd {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
                        libc::close(fd);
                    }
                }
            }
            let wanted = limit.rlim_max.min(10240);
            if limit.rlim_cur < wanted {
                limit.rlim_cur = wanted;
                libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
            }
        }
    }

    /// Old side: sends everything to a new daemon from `exe` and exits once
    /// it took over; on any failure it keeps serving.
    pub(super) fn give(shared: &Shared, exe: &Path) {
        let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut state = Handovers { hooks: s.hooks.values().cloned().collect(), ..Default::default() };
        let mcp = super::MCP.get().and_then(|l| l.try_clone().ok());
        let mut fds: Vec<OwnedFd> = Vec::new();
        for (id, session) in s.sessions.iter_mut() {
            // What the session printed and no window was sent yet goes along
            // too: left here, it would be shown by nobody.
            if let Some(pipe) = &session.pipe {
                // What it printed meanwhile is lost: the next window asks it
                // for the whole thread anyway.
                // A session that cannot be copied would end with this
                // daemon: all of them go, or none.
                let Some((pid, input, output)) = pipe.handover() else { return };
                fds.push(input);
                fds.push(output);
                state.sessions.push(Handover { id: id.clone(), pid, size: session.size, fg: None, replay: Vec::new(), pipe: true, owner: session.owner.clone() });
                continue;
            }
            for chunk in session.sink.next(Duration::ZERO).output {
                session.replay.extend(chunk);
            }
            let excess = session.replay.len().saturating_sub(super::REPLAY_BYTES);
            session.replay.drain(..excess);
            let Some((fd, pid)) = session.handle.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pty() else { continue };
            let Some(copy) = crate::daemon::pipe::copy(fd) else { return };
            fds.push(copy);
            state.sessions.push(Handover {
                id: id.clone(),
                pid,
                size: session.size,
                fg: session.fg.clone(),
                replay: session.replay.iter().copied().collect(),
                pipe: false,
                owner: session.owner.clone(),
            });
        }
        if let Some(listener) = mcp {
            fds.push(listener.into());
            state.mcp = true;
        }
        let Ok(result) = send(exe, &state, &fds) else { return };
        if result {
            // The successor holds the ptys now: leave without ending anything.
            std::process::exit(0);
        }
    }

    fn send(exe: &Path, state: &Handovers, fds: &[OwnedFd]) -> std::io::Result<bool> {
        use std::os::unix::process::CommandExt as _;
        let (mut ours, theirs) = UnixStream::pair()?;
        let their_fd = theirs.as_raw_fd();
        let mut command = std::process::Command::new(exe);
        command
            .args(["--daemon", "--adopt"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // SAFETY: dup2 and setsid only rearrange the child's descriptors and session.
        unsafe {
            command.pre_exec(move || {
                if their_fd == FD {
                    // dup2 onto itself keeps close-on-exec; clear it instead.
                    libc::fcntl(FD, libc::F_SETFD, 0);
                } else if libc::dup2(their_fd, FD) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                libc::setsid();
                Ok(())
            });
        }
        let mut child = command.spawn()?;
        drop(theirs);
        let body = serde_json::to_vec(state).map_err(std::io::Error::other)?;
        ours.write_all(&(body.len() as u32).to_be_bytes())?;
        ours.write_all(&body)?;
        send_fds(&ours, fds)?;
        ours.set_read_timeout(Some(Duration::from_secs(15)))?;
        let mut ack = [0u8; 1];
        let taken = ours.read_exact(&mut ack).is_ok() && ack[0] == b'k';
        if !taken {
            let _ = child.kill();
        }
        std::thread::spawn(move || child.wait());
        Ok(taken)
    }

    fn send_fds(stream: &UnixStream, fds: &[OwnedFd]) -> std::io::Result<()> {
        let raw: Vec<RawFd> = fds.iter().map(|f| f.as_raw_fd()).collect();
        let mut byte = [b'f'];
        let mut iov = libc::iovec { iov_base: byte.as_mut_ptr().cast(), iov_len: 1 };
        let bytes = std::mem::size_of_val(raw.as_slice()) as u32;
        // SAFETY: the control buffer is sized by CMSG_SPACE for `raw`, and the
        // header is filled within it.
        unsafe {
            let space = libc::CMSG_SPACE(bytes) as usize;
            let mut control = vec![0u8; space.max(1)];
            let mut msg: libc::msghdr = std::mem::zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            if !raw.is_empty() {
                msg.msg_control = control.as_mut_ptr().cast();
                msg.msg_controllen = space as _;
                let cmsg = libc::CMSG_FIRSTHDR(&msg);
                (*cmsg).cmsg_level = libc::SOL_SOCKET;
                (*cmsg).cmsg_type = libc::SCM_RIGHTS;
                (*cmsg).cmsg_len = libc::CMSG_LEN(bytes) as _;
                std::ptr::copy_nonoverlapping(raw.as_ptr(), libc::CMSG_DATA(cmsg).cast::<RawFd>(), raw.len());
            }
            if libc::sendmsg(stream.as_raw_fd(), &msg, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    fn receive_fds(stream: &UnixStream, count: usize) -> std::io::Result<Vec<OwnedFd>> {
        let mut byte = [0u8; 1];
        let mut iov = libc::iovec { iov_base: byte.as_mut_ptr().cast(), iov_len: 1 };
        let bytes = (count.max(1) * std::mem::size_of::<RawFd>()) as u32;
        let mut fds = Vec::new();
        // SAFETY: as in send_fds; descriptors the kernel installed are taken
        // into OwnedFd once each.
        unsafe {
            let space = libc::CMSG_SPACE(bytes) as usize;
            let mut control = vec![0u8; space];
            let mut msg: libc::msghdr = std::mem::zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = space as _;
            #[cfg(target_os = "linux")]
            let flags = libc::MSG_CMSG_CLOEXEC;
            #[cfg(not(target_os = "linux"))]
            let flags = 0;
            if libc::recvmsg(stream.as_raw_fd(), &mut msg, flags) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
            while !cmsg.is_null() {
                if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                    let n = ((*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / std::mem::size_of::<RawFd>();
                    let data = libc::CMSG_DATA(cmsg).cast::<RawFd>();
                    for i in 0..n {
                        let fd = *data.add(i);
                        // Without MSG_CMSG_CLOEXEC (macOS) it is set here.
                        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                        fds.push(OwnedFd::from_raw_fd(fd));
                    }
                }
                cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
            }
        }
        Ok(fds)
    }

    /// New side: takes the sessions from fd 3 and returns the channel for
    /// the acknowledgement, sent once the socket is ours, and the MCP
    /// server's socket.
    pub(super) fn receive(shared: &Shared) -> std::io::Result<(UnixStream, Option<std::net::TcpListener>)> {
        // SAFETY: the old daemon put the socket pair's other end at fd 3.
        let mut channel = unsafe { UnixStream::from_raw_fd(FD) };
        let mut len = [0u8; 4];
        channel.read_exact(&mut len)?;
        let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
        channel.read_exact(&mut body)?;
        let state: Handovers = serde_json::from_slice(&body).map_err(std::io::Error::other)?;
        let count: usize = state.sessions.iter().map(|s| if s.pipe { 2 } else { 1 }).sum();
        let mut fds = receive_fds(&channel, count + usize::from(state.mcp))?;
        let mcp = match state.mcp && fds.len() == count + 1 {
            true => fds.pop().map(std::net::TcpListener::from),
            false => None,
        };
        let mut fds = fds.into_iter();
        let mut s = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for hook in state.hooks {
            s.hooks.insert(hook.key(), hook);
        }
        for session in state.sessions {
            let (sink, detached) = ByteSink::detached();
            let (handle, pipe): (Box<dyn cn_pty::ByteHandle>, _) = if session.pipe {
                let (Some(input), Some(output)) = (fds.next(), fds.next()) else { break };
                let pipe = Arc::new(crate::daemon::pipe::Pipe::adopt(session.pid, input, output, sink));
                (Box::new(crate::daemon::pipe::Handle(pipe.clone())), Some(pipe))
            } else {
                let Some(fd) = fds.next() else { break };
                let program = crate::procs::shell_of_session(session.pid);
                let Ok(handle) = cn_pty::adopt(fd, session.pid, program, sink) else { continue };
                (handle, None)
            };
            let handle = Arc::new(Mutex::new(handle));
            let detached = Arc::new(detached);
            s.sessions.insert(
                session.id.clone(),
                Session {
                    handle: handle.clone(),
                    sink: detached.clone(),
                    replay: session.replay.into_iter().collect(),
                    attached: Default::default(),
                    pending: Vec::new(),
                    fg: session.fg,
                    size: session.size,
                    pipe,
                    owner: session.owner,
                    spoke: None,
                },
            );
            let shared = shared.clone();
            let id = session.id;
            std::thread::spawn(move || pump(shared, id, handle, detached));
        }
        Ok((channel, mcp))
    }
}

#[cfg(test)]
mod tests;
