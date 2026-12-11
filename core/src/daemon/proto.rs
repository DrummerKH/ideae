//! Frames between the window and the daemon over a unix socket:
//! `[u32 length][u8 kind][payload]`. Kind 0 carries a JSON [`Msg`]; kinds 1
//! and 2 carry terminal bytes as `[u16 id length][id][bytes]`, so output
//! needs no encoding.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Bumped when the frames change; a daemon speaking another one is replaced.
pub const PROTOCOL: u32 = 2;

pub const KIND_MSG: u8 = 0;
/// Client: input for a session. Daemon: a session's output.
pub const KIND_BYTES: u8 = 1;
/// Daemon: earlier output of a session, replayed on attach.
pub const KIND_REPLAY: u8 = 2;
/// Window: a [`Call`] (its id in place of a session's), its JSON and then
/// its body: `[u32 length][JSON][body]`. A daemon that does not know it
/// leaves it, as it leaves any bytes it does not know.
pub const KIND_CALL: u8 = 4;
/// Daemon: the [`Reply`] to a call, framed the same.
pub const KIND_REPLY: u8 = 3;

/// What a window asks of the machine a daemon runs on: a program run to
/// its end (the body its input), a file read, written (the body), looked at.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "op")]
pub enum Call {
    Exec {
        cwd: PathBuf,
        program: String,
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        env: Vec<(String, String)>,
    },
    Read { path: PathBuf },
    Write { path: PathBuf },
    Stat { path: PathBuf },
    /// The TCP ports the processes of task `task`'s sessions listen on, as
    /// JSON `[{port, pid, name}]`: its servers, for the window to reach.
    Listening { task: String },
    /// Port `port` of this machine's loopback reaches `socket` (a window's
    /// Chrome carried here by ssh) for this user's processes alone; None
    /// lets go of it.
    Relay { port: u16, socket: Option<PathBuf> },
    /// This machine's store (crate::store), kept by the daemon for its
    /// windows: opened with the window's state.json (the body), its file
    /// and the store's rev it was written at. Answered with JSON
    /// `{machine, note}`.
    StoreOpen { dir: PathBuf, state_file: PathBuf, machine_rev: u64 },
    /// This machine's own store, for a window of another machine (over ssh):
    /// made, the first time, of the state.json an ideae of this machine
    /// keeps, if any. Answered as `StoreOpen`.
    StoreOpenHere,
    /// What the window changed: the body `{base, wanted}` (sync.rs); answered
    /// `{rev, refused}`. The other windows are told `StoreChanged`.
    StoreSync,
    /// The store as it is: the body.
    StoreGet,
    /// An id given now, never again: a question's of the task at
    /// `question_of`, else a crew record's. Answered with the number.
    StoreReserve { question_of: Option<PathBuf> },
}

/// A file as [`Call::Stat`] finds it, its links not followed.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    pub dir: bool,
    pub file: bool,
    pub link: bool,
    pub len: u64,
    /// Changed at, in nanoseconds since 1970.
    pub modified: u128,
    pub mode: u32,
}

/// What a call came to; its body is the program's output, or the file.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Reply {
    /// Why it could not be done: no such file, no such program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// A program's exit code (none: ended by a signal) and its error output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stderr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stat: Option<Stat>,
}

/// `[u32 length][JSON][body]`, as calls and replies travel.
pub fn pack(head: &impl Serialize, body: &[u8]) -> Vec<u8> {
    let json = serde_json::to_vec(head).unwrap_or_default();
    let mut out = Vec::with_capacity(4 + json.len() + body.len());
    out.extend_from_slice(&(json.len() as u32).to_be_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(body);
    out
}

pub fn unpack<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<(T, &[u8])> {
    let len = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let head = serde_json::from_slice(bytes.get(4..4 + len)?).ok()?;
    Some((head, &bytes[4 + len..]))
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Spec {
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    /// Typed into the shell once it starts, such as the agent's command.
    pub input: Option<String>,
    /// A program on pipes instead of a shell on a pty: the host of an ACP
    /// agent. Its output is not replayed; it tells a window that attaches
    /// what it needs itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub program: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub cell_w: u32,
    pub cell_h: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Fg {
    pub pid: u32,
    pub name: String,
    pub argv: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub shell: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Hook {
    pub task: String,
    pub event: String,
    pub message: Option<String>,
    pub kind: Option<String>,
    /// The file a tool call is about to change.
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub said: Option<String>,
    /// The agent's session id, when it says (newer `ideae --hook`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// A worktree the agent is about to make (`git worktree add`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    /// Which of the task's agents, when not its own (`q-<n>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// A tool call, as `tool:print` ([`crate::agent::HookEvent::call`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    /// A plan a tool call gives ([`crate::status::HookEvent::plan`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// When the daemon heard it, Unix seconds: a window that hears it again
    /// on connect tells whether it came after the task was last looked at.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub at: u64,
    /// Of the agent's subagents ([`crate::status::Sub`]).
    #[serde(default, skip_serializing_if = "crate::status::Sub::is_empty")]
    pub sub: crate::status::Sub,
}

impl Hook {
    /// What the latest report is kept by: its task, and its agent there.
    pub fn key(&self) -> String {
        let key = match &self.agent {
            Some(agent) => format!("{}#{agent}", self.task),
            None => self.task.clone(),
        };
        // A subagent's latest is its own: the agent's stays what it was.
        match &self.sub.child {
            Some(child) => format!("{key}>{child}"),
            None => key,
        }
    }
}

impl Hook {
    /// The report as the window reads it.
    pub fn event(&self) -> crate::status::HookEvent {
        crate::status::HookEvent {
            task: self.task.clone().into(),
            event: self.event.clone(),
            message: self.message.clone(),
            kind: self.kind.clone(),
            file: self.file.clone(),
            said: self.said.clone(),
            session: self.session.clone(),
            guessed: false,
            worktree: self.worktree.clone(),
            call: self.call.clone(),
            plan: self.plan.clone(),
            agent: self.agent.clone(),
            replayed: None,
            sub: self.sub.clone(),
        }
    }
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "t")]
pub enum Msg {
    // window → daemon
    Hello { protocol: u32, version: String },
    /// Attach to session `id`, starting it from `spec` when it is not running.
    Open { id: String, spec: Spec, size: Size },
    Resize { id: String, size: Size },
    Kill { id: String },
    /// Ends every session not listed: what the window does not show any more.
    Prune { keep: Vec<String> },
    /// Ends every session and the daemon. With another window at work on
    /// it, only the sessions this one alone is attached to, and it says
    /// `Stays`.
    Shutdown,
    /// Hands every session to a daemon started from `exe`, the build the
    /// window runs, and exits; the programs go on.
    Upgrade { exe: PathBuf },
    /// Window: which window it is (its machine and state.json), the same
    /// across its links: the sessions it opens are its own, which its Exit
    /// and prune end and another window's do not. Sent when `Welcome` says
    /// `owners`.
    Owner { owner: String },
    // `ideae --hook` → daemon → windows
    Hook(Hook),
    // daemon → window
    Welcome {
        protocol: u32,
        version: String,
        sessions: Vec<String>,
        hooks: Vec<Hook>,
        /// It answers `Ping`: one that does not drops a window that sends it.
        #[serde(default)]
        ping: bool,
        /// Its socket, where `ideae --hook` reports on its machine.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        socket: Option<String>,
        /// It answers [`Call`]s.
        #[serde(default)]
        calls: bool,
        /// It watches folders for a window (`Watch`).
        #[serde(default)]
        watches: bool,
        /// It says `Opened` for each `Open` it took.
        #[serde(default)]
        opened: bool,
        /// Run by the app of that machine (`ideae --daemon`, which tells the
        /// desktop when no window is there), not by ideae-server: a window
        /// from elsewhere does not replace it with its own.
        #[serde(default)]
        app: bool,
        /// It takes `Owner`.
        #[serde(default)]
        owners: bool,
        /// Its loopback port of ideae's MCP server over HTTP
        /// ([`crate::mcp::http`]), for the Claude Code agents it runs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mcp_port: Option<u16>,
        /// The login at the screen it started in ([`super::desktop_login`]): another than a window's is one that ended.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        login: Option<i32>,
    },
    /// The answer to an `Upgrade` or a `Shutdown` that did not happen: this
    /// daemon goes on serving its sessions.
    Stays,
    Exited { id: String, code: Option<i32>, signal: Option<String> },
    /// Daemon: an `Open` was taken (started, or attached to): a session the
    /// window opened, not among the running when a link comes back, ended.
    Opened { id: String },
    Foreground { id: String, fg: Option<Fg> },
    /// Window: watch these folders, each on its own (`flat`) or with all
    /// in them (`deep`), in place of what `id` watched; the daemon says
    /// `Changed` when anything there changes.
    Watch { id: String, flat: Vec<PathBuf>, deep: Vec<PathBuf> },
    Unwatch { id: String },
    Changed { id: String },
    /// Daemon: another window changed this machine's store; it is at `rev`.
    StoreChanged { rev: u64 },
    /// Over a link that can go quiet (ssh): the window asks, the daemon
    /// answers; a window that hears nothing for a while dials again.
    Ping,
    Pong,
    /// What a newer side sends that this one does not know: left alone,
    /// not a reason to drop the connection.
    #[serde(other)]
    Unknown,
}

pub fn write_msg(w: &mut impl Write, msg: &Msg) -> io::Result<()> {
    let body = serde_json::to_vec(msg).map_err(io::Error::other)?;
    write_frame(w, KIND_MSG, &body)
}

pub fn write_bytes(w: &mut impl Write, kind: u8, id: &str, bytes: &[u8]) -> io::Result<()> {
    let mut body = Vec::with_capacity(2 + id.len() + bytes.len());
    body.extend_from_slice(&(id.len() as u16).to_be_bytes());
    body.extend_from_slice(id.as_bytes());
    body.extend_from_slice(bytes);
    write_frame(w, kind, &body)
}

pub fn encode_bytes(kind: u8, id: &str, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = write_bytes(&mut out, kind, id, bytes);
    out
}

pub fn encode_msg(msg: &Msg) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = write_msg(&mut out, msg);
    out
}

fn write_frame(w: &mut impl Write, kind: u8, body: &[u8]) -> io::Result<()> {
    let len = u32::try_from(body.len() + 1).map_err(io::Error::other)?;
    let mut frame = Vec::with_capacity(5 + body.len());
    frame.extend_from_slice(&len.to_be_bytes());
    frame.push(kind);
    frame.extend_from_slice(body);
    w.write_all(&frame)
}

pub enum Frame {
    Msg(Msg),
    Bytes { kind: u8, id: String, bytes: Vec<u8> },
}

pub fn read_frame(r: &mut impl Read) -> io::Result<Frame> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 || len > 64 << 20 {
        return Err(io::Error::other("bad frame length"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    let kind = body[0];
    let body = &body[1..];
    if kind == KIND_MSG {
        return serde_json::from_slice(body).map(Frame::Msg).map_err(io::Error::other);
    }
    if body.len() < 2 {
        return Err(io::Error::other("short frame"));
    }
    let id_len = u16::from_be_bytes([body[0], body[1]]) as usize;
    let id = body.get(2..2 + id_len).ok_or_else(|| io::Error::other("short frame"))?;
    Ok(Frame::Bytes {
        kind,
        id: String::from_utf8_lossy(id).into_owned(),
        bytes: body[2 + id_len..].to_vec(),
    })
}

/// One daemon per state: a test run with its own IDEAE_STATE must not
/// attach to (or prune) the terminals of the app in use.
/// What an old daemon hands to its successor about one session; the pty's
/// master descriptor travels beside it, in the same order.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Handover {
    pub id: String,
    pub pid: u32,
    pub size: Size,
    pub fg: Option<Fg>,
    pub replay: Vec<u8>,
    /// A pipe session: two descriptors travel for it, its input then its output.
    #[serde(default)]
    pub pipe: bool,
    /// The window that opened it (`Owner`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Handovers {
    pub sessions: Vec<Handover>,
    pub hooks: Vec<Hook>,
    /// The MCP server's loopback socket ([`crate::mcp::http`]) travels
    /// last, after the sessions' descriptors: its agents keep their port.
    #[serde(default)]
    pub mcp: bool,
}

pub fn socket_path() -> PathBuf {
    socket_for(std::env::var_os("IDEAE_STATE").as_deref())
}

/// The daemon's socket of a run whose IDEAE_STATE is `state`.
pub fn socket_for(state: Option<&std::ffi::OsStr>) -> PathBuf {
    let dir = crate::paths::runtime_dir();
    match state {
        Some(state) => {
            use std::hash::{Hash as _, Hasher as _};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            state.hash(&mut h);
            dir.join(format!("daemon-{:016x}.sock", h.finish()))
        }
        None => dir.join("daemon.sock"),
    }
}

#[cfg(test)]
mod tests {
    use super::{Frame, KIND_BYTES, Msg, encode_bytes, encode_msg, read_frame};

    #[test]
    fn frames_round_trip() {
        let mut wire = encode_msg(&Msg::Kill { id: "a#agent".into() });
        wire.extend(encode_bytes(KIND_BYTES, "a#agent", b"\x1b[1mhi"));
        let mut r = std::io::Cursor::new(wire);
        assert!(matches!(read_frame(&mut r).unwrap(), Frame::Msg(Msg::Kill { id }) if id == "a#agent"));
        match read_frame(&mut r).unwrap() {
            Frame::Bytes { kind, id, bytes } => assert_eq!((kind, id.as_str(), bytes.as_slice()), (KIND_BYTES, "a#agent", &b"\x1b[1mhi"[..])),
            _ => panic!("bytes expected"),
        }
    }

    /// A daemon of before tells no login, and one with none writes none: a window of either build reads the other's.
    #[test]
    fn a_welcome_without_a_login_reads() {
        let before: Msg = serde_json::from_str(r#"{"t":"Welcome","protocol":1,"version":"x","sessions":[],"hooks":[]}"#).unwrap();
        assert!(matches!(before, Msg::Welcome { login: None, .. }));
        let json = |login| match serde_json::to_value(Msg::Welcome { protocol: 1, version: "x".into(), sessions: Vec::new(), hooks: Vec::new(), ping: false, socket: None, calls: false, watches: false, opened: false, app: true, owners: true, mcp_port: None, login }).unwrap() {
            serde_json::Value::Object(fields) => fields,
            _ => panic!("an object"),
        };
        assert!(!json(None).contains_key("login"));
        assert_eq!(json(Some(100129)).get("login"), Some(&serde_json::json!(100129)));
    }
}
