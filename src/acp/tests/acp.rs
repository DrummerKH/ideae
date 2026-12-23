use std::time::{Duration, Instant};

use super::host;
use super::thread::{Entry, Status, Thread};
use super::wire::{HostSpec, ToHost, ToWindow};

struct Window {
    tx: std::sync::mpsc::Sender<host::Event>,
    rx: async_channel::Receiver<ToWindow>,
    thread: Thread,
    heard: Vec<ToWindow>,
}

impl Window {
    fn open(spec: HostSpec) -> Self {
        let (tx, rx) = host::spawn_in_process(spec);
        let window = Self { tx, rx, thread: Thread::default(), heard: Vec::new() };
        window.send(ToHost::Attach { version: super::wire::VERSION });
        window
    }

    fn send(&self, msg: ToHost) {
        self.tx.send(host::Event::Window(msg)).unwrap();
    }

    fn until(&mut self, what: &str, done: impl Fn(&Thread, &[ToWindow]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            while let Ok(msg) = self.rx.try_recv() {
                match &msg {
                    ToWindow::Hello { thread, .. } => self.thread = (**thread).clone(),
                    ToWindow::Op { op } => self.thread.apply(op.clone()),
                    _ => {}
                }
                self.heard.push(msg);
            }
            if done(&self.thread, &self.heard) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {:#?}", self.thread);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// The host with a stand-in agent: a turn, a choice of model, a
/// permission asked and given, a file written and read through the
/// window's buffer, a prompt queued behind a slow turn and cancelled;
/// then a new host goes on from the journal, the agent's replay of the
/// same conversation not shown twice.
///
/// `cargo test -- --ignored an_acp_agent` after changing the host.
#[test]
#[ignore]
fn an_acp_agent_through_its_host() {
    let dir = crate::testing::fresh("acp-host");
    std::fs::write(dir.join("f.txt"), "one\n").unwrap();
    // A repository: prompts leave checkpoints in it.
    let git = |args: &[&str]| assert!(std::process::Command::new("git").current_dir(&dir).args(args).stdout(std::process::Stdio::null()).status().unwrap().success());
    git(&["init", "-q"]);
    std::fs::write(dir.join(".gitignore"), "journal.jsonl\n").unwrap();
    let spec = HostSpec {
        command: super::fake::command(),
        cwd: dir.clone(),
        env: vec![(super::fake::ENV.into(), "1".into())],
        journal: Some(dir.join("journal.jsonl")),
        ..Default::default()
    };
    let mut w = Window::open(spec.clone());
    w.until("a session", |t, _| t.status == Status::Idle && t.session.as_deref() == Some("fake-1"));
    assert_eq!(w.thread.option("model").map(|o| o.current.as_str()), Some("small"));

    w.send(ToHost::prompt("hi"));
    w.until("an answer", |t, _| t.status == Status::Done);
    assert_eq!(w.thread.last_said(), Some("Hello there."));
    assert!(w.thread.entries.iter().any(|e| matches!(e, Entry::Thought { text } if text == "Thinking.")));
    assert_eq!(w.thread.usage.as_ref().and_then(|u| u.cost.as_deref()), Some("$0.01"));

    w.send(ToHost::Choose { id: "model".into(), value: "big".into() });
    w.until("the model chosen", |t, _| t.option("model").is_some_and(|o| o.current == "big"));

    w.send(ToHost::prompt("please edit"));
    w.until("a question", |t, _| t.status == Status::Asking && t.asking().is_some());
    let request = w.thread.asking().and_then(|t| t.permission.as_ref()).unwrap().request;
    w.send(ToHost::Answer { request, option: Some("yes".into()) });
    w.until("the edit", |t, heard| t.status == Status::Done && heard.iter().any(|m| matches!(m, ToWindow::Wrote { .. })));
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "edited\n");
    let Some(Entry::Tool(tool)) = w.thread.entries.iter().find(|e| matches!(e, Entry::Tool(_))) else { panic!("no tool call") };
    assert_eq!((tool.status.as_str(), tool.decided.as_deref(), tool.diffs.len()), ("completed", Some("Allow"), 1));
    assert_eq!(w.thread.last_said(), Some("Edited."));

    let asked = w.thread.entries.iter().rposition(|e| matches!(e, Entry::User { text } if text == "please edit")).unwrap();
    w.until("what it changed", |t, _| t.turns.get(&asked).and_then(|t| t.changed.as_ref()).is_some_and(|c| c.files.iter().any(|f| (f.status, f.file.as_str(), f.added, f.removed) == ('M', "f.txt", 1, 1))));
    // The files back as before the prompt, and back again.
    assert!(w.thread.checkpoints.contains_key(&asked), "a checkpoint before the prompt");
    w.send(ToHost::Preview { ix: asked });
    w.until("what would change", |_, heard| heard.iter().any(|m| matches!(m, ToWindow::Restorable { files: Some(f), .. } if f == &[('M', "f.txt".to_string())])));
    w.send(ToHost::Restore { ix: asked });
    w.until("put back", |t, _| t.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.starts_with("Files put back"))));
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "one\n");
    let notice = w.thread.entries.len() - 1;
    w.until("its undo", |t, _| t.checkpoints.contains_key(&notice));
    w.send(ToHost::Restore { ix: notice });
    w.until("undone", |t, _| t.entries.len() > notice + 1);
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "edited\n");

    // A subagent: its own session, kept apart from the conversation, its updates in its own file.
    let said = w.thread.entries.len();
    w.send(ToHost::prompt("delegate"));
    w.until("the subagent's end", |t, _| t.status == Status::Done && t.children.first().is_some_and(|c| c.state == "idle"));
    let child = w.thread.children[0].clone();
    assert_eq!((child.id.as_str(), child.title.as_deref(), child.about.as_deref()), ("fake-child", Some("Explorer"), Some("Find the form")));
    assert!(!w.thread.entries[said..].iter().any(|e| matches!(e, Entry::Agent { text } if text.contains("In f.txt"))), "not in its agent's conversation");
    let transcript = std::path::PathBuf::from(&child.transcript);
    let mut reader = ideae_core::children::Reader::of(&transcript);
    let mut read = crate::acp::thread::Thread::default();
    for op in reader.read(&transcript).unwrap() {
        read.apply(op);
    }
    assert!(matches!(read.entries.as_slice(), [Entry::User { .. }, Entry::Tool(_), Entry::Agent { text }] if text == "In f.txt."), "{:?}", read.entries);
    assert_eq!(reader.over, Some(true));

    w.send(ToHost::prompt("read it"));
    w.until("a read", |_, heard| heard.iter().any(|m| matches!(m, ToWindow::Read { .. })));
    let Some(ToWindow::Read { request, .. }) = w.heard.iter().rev().find(|m| matches!(m, ToWindow::Read { .. })).cloned() else { unreachable!() };
    w.send(ToHost::Buffer { request, text: Some("unsaved\n".into()) });
    w.until("what it read", |t, _| t.status == Status::Done && t.last_said() == Some("It says unsaved."));

    w.send(ToHost::prompt("run it"));
    w.until("a command run through the host", |t, _| t.status == Status::Done && t.last_said() == Some("It printed hello there."));
    let Some(Entry::Tool(run)) = w.thread.entries.iter().rev().find(|e| matches!(e, Entry::Tool(t) if t.terminal.is_some())) else { panic!("no command") };
    assert_eq!(run.output.trim(), "hello there", "its output on its card");

    w.send(ToHost::prompt("slow"));
    w.until("working", |t, _| t.status == Status::Working);
    w.send(ToHost::prompt("then this"));
    let waiting = |t: &Thread| t.queued.iter().map(|p| p.text.clone()).collect::<Vec<_>>();
    w.until("queued", |t, _| waiting(t) == ["then this"]);
    w.send(ToHost::prompt("and that"));
    w.until("two queued", |t, _| waiting(t) == ["then this", "and that"]);
    w.send(ToHost::Take { at: 0 });
    w.until("one taken back", |t, _| waiting(t) == ["and that"]);
    w.send(ToHost::Cancel);
    w.until("cancelled, what waited held", |t, _| t.status == Status::Done && t.held && waiting(t) == ["and that"]);
    let turn = w.thread.turns.last_key_value().unwrap().1.clone();
    assert!(turn.ended.is_some_and(|ended| ended >= turn.started) && !turn.failed, "{turn:?}");

    // One sent now stops the turn at work and goes before what waits, which goes on after it.
    w.send(ToHost::prompt("slow again"));
    w.until("working", |t, _| t.status == Status::Working);
    let picture = crate::acp::wire::Image { mime: "image/png".into(), data: "iVBORw0KGgo=".into(), path: None };
    w.send(ToHost::Prompt { text: "hi at once".into(), files: vec![dir.join("f.txt")], images: vec![picture] });
    w.until("queued after it", |t, _| waiting(t) == ["hi at once", "and that"] && t.held && t.going == 1);
    w.send(ToHost::SendNow { at: 0 });
    w.until("sent before it", |t, _| t.status == Status::Done && t.last_said() == Some("Hello there.") && waiting(t) == ["and that"]);
    let (ix, turn) = w.thread.turns.last_key_value().unwrap();
    assert!(matches!(&w.thread.entries[*ix], Entry::User { text } if text == "hi at once"));
    assert_eq!((turn.files.len(), turn.images.len()), (1, 1));
    assert_eq!(std::fs::read(&turn.images[0].path).unwrap(), b"\x89PNG\r\n\x1a\n", "the picture in a file, not in the thread");
    let before = w.thread.entries.clone();
    w.send(ToHost::Policy { policy: "all".into() });
    w.until("the policy", |t, _| t.policy == "all");
    w.send(ToHost::Stop);

    // A window that has what was chosen elsewhere since: this conversation keeps its own.
    let elsewhere = HostSpec { policy: "ask".into(), options: vec![("model".into(), "small".into())], ..spec.clone() };
    let mut w = Window::open(HostSpec { resume: Some("fake-1".into()), ..elsewhere });
    w.until("the session again", |t, _| t.status == Status::Done && t.option("model").is_some_and(|o| o.current == "big"));
    assert_eq!(w.thread.policy, "all", "who answers, as it was chosen here");
    assert_eq!((waiting(&w.thread), w.thread.held), (vec!["and that".to_string()], true), "what waited still waits");
    assert_eq!(w.thread.entries, before, "the thread from the journal, the replay not added");
    assert!(w.thread.commands.iter().any(|c| c.name == "review"), "its commands, told while it loaded");
    assert_eq!(w.thread.children.iter().map(|c| c.state.as_str()).collect::<Vec<_>>(), ["idle"], "its subagent of before, not at work again");
    let written = std::fs::read_to_string(&child.transcript).unwrap();
    assert_eq!(written.matches("In f.txt.").count(), 1, "its transcript not written twice: {written}");
    w.send(ToHost::Stop);
    // Its journal under another name, its files with it; written as it starts, a prompt does not wait behind the one held.
    let journal = spec.journal.clone().unwrap();
    let moved = dir.join("moved.jsonl");
    std::thread::sleep(Duration::from_millis(300));
    std::fs::rename(&journal, &moved).unwrap();
    std::fs::rename(ideae_core::acp::children_dir(&journal), ideae_core::acp::children_dir(&moved)).unwrap();
    let mut w = Window::open(HostSpec { resume: Some("fake-1".into()), journal: Some(moved), ..spec.clone() });
    w.send(ToHost::prompt("hi again"));
    w.until("the new one alone is sent", |t, _| t.status == Status::Done && t.turns.last_key_value().is_some_and(|(ix, _)| matches!(&t.entries[*ix], Entry::User { text } if text == "hi again")) && waiting(t) == ["and that"] && t.held);
    let picture = w.thread.turns.values().flat_map(|t| &t.images).next().unwrap();
    assert!(std::path::Path::new(&picture.path).is_file(), "your picture is where the journal is now: {}", picture.path);
    w.send(ToHost::Stop);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A chat's agent through an upgrade of the daemon: the real app's
/// daemon runs the real host, which runs a stand-in agent; a daemon of
/// another build takes the pipes over, and the same agent, its turn
/// and its thread go on there.
///
/// `cargo build && cargo test -- --ignored an_acp_agent` after changing the daemon's pipes.
#[cfg(unix)]
#[test]
#[ignore]
fn an_acp_agent_through_a_daemon_upgrade() {
    use crate::daemon::proto::{self, Frame, KIND_BYTES, Msg, Size, Spec};
    use std::os::unix::net::UnixStream;
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let app = crate::testing::app_binary();
    let dir = crate::testing::fresh("acp-upgrade");
    let state = dir.join("state.json");
    // SAFETY: set before anything of the daemon reads it.
    unsafe { std::env::set_var("IDEAE_STATE", &state) };
    let path = proto::socket_path();
    let _ = std::fs::remove_file(&path);
    let mut daemon = std::process::Command::new(&app).arg("--daemon").env("IDEAE_STATE", &state).spawn().unwrap();
    let spec = HostSpec {
        command: super::fake::command(),
        cwd: dir.clone(),
        env: vec![(super::fake::ENV.into(), "1".into())],
        journal: Some(dir.join("journal.jsonl")),
        ..Default::default()
    };
    let program = vec![app.display().to_string(), "--acp-host".to_string()];
    // As the window starts it: the spec on its first line, not in its environment.
    let first = String::from_utf8(super::wire::line(&spec)).unwrap();
    let pipe = Spec { cwd: dir.clone(), env: vec![("IDEAE_TEST_ACP_HOST".into(), "1".into())], input: Some(first), program };
    let size = Size { cols: 80, rows: 24, cell_w: 8, cell_h: 16 };
    let id = "task#acp".to_string();
    let connect = || {
        let mut stream = (0..300)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(20));
                UnixStream::connect(&path).ok()
            })
            .expect("the daemon listens");
        proto::write_msg(&mut stream, &Msg::Hello { protocol: proto::PROTOCOL, version: "test".into() }).unwrap();
        let Ok(Frame::Msg(Msg::Welcome { sessions, mcp_port, .. })) = proto::read_frame(&mut stream) else { panic!("no welcome") };
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        (stream, sessions, mcp_port.expect("the app's daemon serves MCP over HTTP"))
    };
    // Its MCP server over HTTP, asked as a Claude Code agent of worktree `/w/a` asks it.
    std::fs::write(dir.join("mcp.key"), [7u8; 32]).unwrap();
    let tools = |port: u16| {
        use std::io::{Read as _, Write as _};
        let token = ideae_core::mcp::token_with(&[7u8; 32], std::path::Path::new("/w/a"));
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let mut http = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(http, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nX-Ideae-Root: /w/a\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut reply = String::new();
        http.read_to_string(&mut reply).unwrap();
        reply
    };
    let attach = |stream: &mut UnixStream| {
        proto::write_msg(stream, &Msg::Open { id: id.clone(), spec: pipe.clone(), size }).unwrap();
        proto::write_bytes(stream, KIND_BYTES, &id, &super::wire::line(&ToHost::Attach { version: super::wire::VERSION })).unwrap();
    };
    let prompt = |stream: &mut UnixStream, text: &str| {
        proto::write_bytes(stream, KIND_BYTES, &id, &super::wire::line(&ToHost::prompt(text))).unwrap();
    };
    let mut lines = super::wire::Lines::default();
    let mut until = |stream: &mut UnixStream, thread: &mut Thread, done: &dyn Fn(&Thread) -> bool| loop {
        if done(thread) {
            return;
        }
        match proto::read_frame(stream) {
            Ok(Frame::Bytes { bytes, .. }) => {
                for line in lines.feed(&bytes) {
                    match super::wire::parse::<ToWindow>(&line) {
                        Some(ToWindow::Hello { thread: t, .. }) => *thread = *t,
                        Some(ToWindow::Op { op }) => thread.apply(op),
                        _ => {}
                    }
                }
            }
            Ok(_) => {}
            Err(e) => panic!("{e}: {thread:#?}"),
        }
    };
    let answers = |t: &Thread| t.entries.iter().filter(|e| matches!(e, Entry::Agent { .. })).count();

    let (mut stream, _, port) = connect();
    assert!(tools(port).contains("\"run_check\""), "its tools listed");
    attach(&mut stream);
    let mut thread = Thread::default();
    until(&mut stream, &mut thread, &|t| t.status == Status::Idle);
    prompt(&mut stream, "hi");
    until(&mut stream, &mut thread, &|t| t.status == Status::Done);

    // A handover that cannot happen is told, and the daemon serves on.
    proto::write_msg(&mut stream, &Msg::Upgrade { exe: dir.join("no-such-build") }).unwrap();
    loop {
        match proto::read_frame(&mut stream) {
            Ok(Frame::Msg(Msg::Stays)) => break,
            Ok(_) => {}
            Err(e) => panic!("the daemon left: {e}"),
        }
    }
    proto::write_msg(&mut stream, &Msg::Upgrade { exe: app.clone() }).unwrap();
    // The old daemon leaves once the new one has the sessions.
    while proto::read_frame(&mut stream).is_ok() {}
    let _ = daemon.wait();
    let (mut stream, sessions, after) = connect();
    assert_eq!(sessions, [id.clone()], "the new daemon has the agent's host");
    assert_eq!(after, port, "its agents' MCP server where they found it");
    assert!(tools(port).contains("\"run_check\""), "and answering there");
    attach(&mut stream);
    let mut again = Thread::default();
    until(&mut stream, &mut again, &|t| t.status == Status::Done && answers(t) == 1);
    prompt(&mut stream, "hi again");
    until(&mut stream, &mut again, &|t| t.status == Status::Done && answers(t) == 2);
    assert_eq!(again.session.as_deref(), Some("fake-1"), "the same agent, not a new session");
    let _ = proto::write_msg(&mut stream, &Msg::Shutdown);
    std::thread::sleep(Duration::from_millis(300));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app's rules answer what is safe: an edit inside the worktree is
/// allowed and the card says by whom; asked again once "Ask me" is
/// chosen.
///
/// `cargo test -- --ignored an_acp_agent` after changing the rules.
#[test]
#[ignore]
fn an_acp_agent_answered_by_the_rules() {
    let dir = crate::testing::fresh("acp-rules");
    std::fs::write(dir.join("f.txt"), "one\n").unwrap();
    let spec = HostSpec { command: super::fake::command(), cwd: dir.clone(), env: vec![(super::fake::ENV.into(), "1".into())], policy: "rules".into(), ..Default::default() };
    let mut w = Window::open(spec.clone());
    w.until("a session", |t, _| t.status == Status::Idle);
    w.send(ToHost::prompt("please edit"));
    w.until("the edit, unasked", |t, _| t.status == Status::Done && t.last_said() == Some("Edited."));
    let Some(Entry::Tool(tool)) = w.thread.entries.iter().find(|e| matches!(e, Entry::Tool(_))) else { panic!("no tool call") };
    assert_eq!(tool.decided.as_deref(), Some("Allowed by ideae: inside the worktree"));
    w.send(ToHost::Policy { policy: "ask".into() });
    w.send(ToHost::prompt("edit again"));
    w.until("asked", |t, _| t.status == Status::Asking);
    w.send(ToHost::Stop);

    // Nobody answers, the window gone: declined in the time set.
    let mut w = Window::open(HostSpec { policy: "ask".into(), unanswered_secs: 1, ..spec.clone() });
    w.until("a session", |t, _| matches!(t.status, Status::Idle | Status::Done));
    w.send(ToHost::Detached);
    w.send(ToHost::prompt("please edit"));
    w.until("declined", |t, _| t.status == Status::Done && t.last_said() == Some("Not edited."));
    assert!(w.thread.entries.iter().any(|e| matches!(e, Entry::Tool(t) if t.decided.as_deref() == Some("Declined: no answer in 1 s"))));
    w.send(ToHost::Stop);

    // Auto's short time to answer does not stay once it is not on Auto.
    let mut w = Window::open(HostSpec { policy: "rules".into(), judge_secs: 5, auto_unanswered_secs: 120, unanswered_secs: 3600, ..spec.clone() });
    w.until("a session", |t, _| matches!(t.status, Status::Idle | Status::Done));
    w.send(ToHost::prompt("command git push"));
    let left = |t: &Thread| {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        t.asking().and_then(|t| t.permission.as_ref()?.until).map(|until| until.saturating_sub(now) / 1000)
    };
    w.until("asked, with Auto's time", |t, _| left(t).is_some_and(|s| s <= 120));
    w.send(ToHost::Policy { policy: "ask".into() });
    w.until("the time of any other", |t, _| left(t).is_some_and(|s| s > 3000));
    w.send(ToHost::Stop);

    // A daily limit: the turn that spends it stops, the next is not sent.
    let mut w = Window::open(HostSpec { budget: Some(0.005), ..spec.clone() });
    w.until("a session", |t, _| matches!(t.status, Status::Idle | Status::Done));
    w.send(ToHost::prompt("hi"));
    w.until("stopped", |t, _| t.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.contains("daily limit is reached"))));
    w.send(ToHost::prompt("hi again"));
    w.until("not sent", |t, _| t.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.contains("limit is spent"))));
    w.send(ToHost::Stop);
    let mut w = Window::open(HostSpec { budget: Some(0.0), journal: None, ..spec });
    w.until("a session", |t, _| matches!(t.status, Status::Idle | Status::Done));
    w.send(ToHost::prompt("hi"));
    w.until("spent before it began", |t, _| t.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.contains("limit is spent"))));
    w.send(ToHost::Stop);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A long answer in thousands of pieces comes through as few changes.
#[test]
#[ignore]
fn an_acp_agent_streams_a_long_answer() {
    let dir = crate::testing::fresh("acp-long");
    let spec = HostSpec { command: super::fake::command(), cwd: dir.clone(), env: vec![(super::fake::ENV.into(), "1".into())], journal: Some(dir.join("j.jsonl")), ..Default::default() };
    let mut w = Window::open(spec);
    w.until("a session", |t, _| t.status == Status::Idle);
    let started = Instant::now();
    w.send(ToHost::prompt("long"));
    w.until("the answer", |t, _| t.status == Status::Done);
    let ops = w.heard.iter().filter(|m| matches!(m, ToWindow::Op { op: super::thread::Op::Append { .. } })).count();
    eprintln!("3000 pieces: {:?}, {ops} appends", started.elapsed());
    assert!(ops < 300, "{ops} changes for one answer");
    assert!(started.elapsed() < Duration::from_secs(5));
    w.send(ToHost::Stop);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent that ends in the middle of a turn is started again once and
/// goes on with its session; one that is not there says what it needs.
#[test]
#[ignore]
fn an_acp_agent_that_ends_mid_turn() {
    let dir = crate::testing::fresh("acp-crash");
    let spec = HostSpec { command: super::fake::command(), cwd: dir.clone(), env: vec![(super::fake::ENV.into(), "1".into())], journal: Some(dir.join("j.jsonl")), ..Default::default() };
    let mut w = Window::open(spec.clone());
    w.until("a session", |t, _| t.status == Status::Idle);
    w.send(ToHost::prompt("hi"));
    w.until("an answer", |t, _| t.status == Status::Done);
    w.send(ToHost::prompt("crash"));
    w.until("the turn failed", |t, _| t.turns.last_key_value().is_some_and(|(_, turn)| turn.failed));
    w.until("started again", |t, _| t.status == Status::Done && t.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.contains("started again"))));
    let notice = w.thread.entries.iter().rev().find_map(|e| match e { Entry::Notice { text } => Some(text.clone()), _ => None }).unwrap();
    assert!(notice.contains("out of memory"), "{notice}");
    // Its error stream, whole, in its log: the user's alone.
    let log = host::log_path(&dir.join("j.jsonl"));
    assert!(std::fs::read_to_string(&log).unwrap().contains("fake: out of memory"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(&log).unwrap().permissions().mode() & 0o777, 0o600);
    }
    w.send(ToHost::prompt("hi"));
    w.until("an answer after", |t, _| t.status == Status::Done && t.last_said() == Some("Hello there."));
    w.send(ToHost::prompt("crash"));
    // Twice in a minute: it stays ended, and says why.
    w.until("ended", |t, _| matches!(&t.status, Status::Exited(Some(why)) if why.contains("out of memory")));
    // A prompt now goes nowhere, and says so, not "working" for ever.
    w.send(ToHost::prompt("are you there"));
    w.until("told", |t, _| t.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.contains("not sent"))));
    assert!(matches!(w.thread.status, Status::Exited(_)));
    assert!(w.thread.held && w.thread.queued.iter().any(|p| p.text == "are you there"), "and is not lost");
    w.send(ToHost::Stop);

    let mut w = Window::open(HostSpec { command: "no-such-agent-here --acp".into(), journal: None, ..spec });
    w.until("not found", |t, _| matches!(&t.status, Status::Exited(Some(why)) if why.contains("`no-such-agent-here` was not found")));
    w.send(ToHost::Stop);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A chat asked to go on with a session it never had in its journal (a
/// terminal agent's, carried on): loaded, its conversation replayed;
/// one it cannot load starts anew, told where the work stands.
#[test]
#[ignore]
fn an_acp_agent_goes_on_with_another_session() {
    let dir = crate::testing::fresh("acp-carry");
    let spec = HostSpec { command: super::fake::command(), cwd: dir.clone(), env: vec![(super::fake::ENV.into(), "1".into())], journal: Some(dir.join("j.jsonl")), resume: Some("from-terminal".into()), ..Default::default() };
    let mut w = Window::open(spec.clone());
    w.send(ToHost::Otherwise { prompt: "You carry on a task".into() });
    w.until("the session loaded", |t, _| t.status == Status::Done && t.last_said() == Some("replayed"));
    assert!(!w.thread.entries.iter().any(|e| matches!(e, Entry::User { text } if text.contains("carry on"))), "no handover when it remembers");
    w.send(ToHost::Stop);

    let _ = std::fs::remove_file(dir.join("j.jsonl"));
    let mut w = Window::open(HostSpec { resume: Some("gone".into()), ..spec });
    w.send(ToHost::Otherwise { prompt: "You carry on a task".into() });
    w.until("told instead", |t, _| t.status == Status::Done && t.entries.iter().any(|e| matches!(e, Entry::User { text } if text == "You carry on a task")));
    assert_eq!(w.thread.last_said(), Some("Hello there."));
    w.send(ToHost::Stop);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What an agent tells of its use: a cost under a cent whole, a turn's
/// tokens added to the session's, its own total over that; a turn cut
/// short said; a limit that cannot hold said once; another session's
/// count begun anew.
///
/// `cargo test -- --ignored an_acp_agent` after changing how it is counted.
#[test]
#[ignore]
fn an_acp_agent_tells_what_it_used() {
    let dir = crate::testing::fresh("acp-used");
    let journal = dir.join("j.jsonl");
    let spec = HostSpec { command: super::fake::command(), cwd: dir.clone(), env: vec![(super::fake::ENV.into(), "1".into())], journal: Some(journal.clone()), ..Default::default() };
    let notices = |t: &Thread, what: &str| t.entries.iter().filter(|e| matches!(e, Entry::Notice { text } if text.contains(what))).count();
    let ended = |n: usize| move |t: &Thread, _: &[ToWindow]| t.status == Status::Done && t.entries.iter().filter(|e| matches!(e, Entry::Agent { text } if text == "Spent.")).count() == n;
    let mut w = Window::open(spec.clone());
    w.until("a session", |t, _| t.status == Status::Idle);
    w.send(ToHost::prompt("spend"));
    w.until("a turn", ended(1));
    w.send(ToHost::prompt("spend, cut"));
    w.until("two turns", ended(2));
    let usage = w.thread.usage.clone().unwrap();
    assert!((usage.usd().unwrap() - 0.0026).abs() < 1e-9 && (usage.spent.unwrap() - 0.0026).abs() < 1e-9, "not rounded: {usage:?}");
    assert_eq!(usage.cost.as_deref(), Some("$0.00"), "as a build of before reads it");
    let (turn, both) = (usage.turn.unwrap(), usage.session.unwrap());
    assert_eq!((turn.input, turn.cache_read, turn.output), (100, 1000, 10));
    assert_eq!((both.input, both.cache_read, both.output), (200, 2000, 20));
    assert_eq!(notices(&w.thread, "cut short"), 1, "said of the turn cut, not of the other");
    w.send(ToHost::prompt("spend, total"));
    w.until("three turns", ended(3));
    let usage = w.thread.usage.clone().unwrap();
    let total = usage.session.unwrap();
    assert!(usage.total_told && (total.input, total.cache_read, total.output) == (1000, 400, 100), "its own total, the turn not added: {total:?}");
    w.send(ToHost::Stop);

    // The journal is read back; the agent, started anew, counts from
    // nothing: what it spends is still spent, and its limit holds.
    let mut w = Window::open(HostSpec { budget: Some(0.002), ..spec.clone() });
    w.until("the session loaded", |t, _| t.status == Status::Done);
    w.send(ToHost::prompt("spend"));
    w.until("four turns", ended(4));
    assert!((w.thread.usage.as_ref().and_then(|u| u.spent).unwrap() - 0.0052).abs() < 1e-9, "added to what was: {:?}", w.thread.usage);
    assert_eq!(notices(&w.thread, "limit is reached"), 0);
    w.send(ToHost::prompt("spend"));
    w.until("the limit", |t, _| notices(t, "limit is reached") == 1);
    w.send(ToHost::Stop);

    // A session that is gone, as one of the agent before: its cost and tokens are not the new one's.
    let mut w = Window::open(HostSpec { budget: Some(0.001), resume: Some("gone".into()), ..spec.clone() });
    w.until("a new session", |t, _| t.status == Status::Done && notices(t, "could not continue") == 1);
    assert_eq!(w.thread.usage, Some(super::thread::Usage::default()));
    w.send(ToHost::prompt("spend"));
    w.until("its limit, not later", |t, _| notices(t, "limit is reached") == 2);
    assert!((w.thread.usage.as_ref().and_then(|u| u.spent).unwrap() - 0.0013).abs() < 1e-9);
    w.send(ToHost::Stop);

    // A journal of a build before: its cost was rounded up, and is not counted again.
    let old = dir.join("old.jsonl");
    let ops = [r#"{"op":"Session","id":"fake-1"}"#, r#"{"op":"Push","entry":{"t":"User","text":"hi"}}"#, r#"{"op":"Usage","usage":{"used":1,"size":2,"cost":"$0.01"}}"#];
    std::fs::write(&old, ops.join("\n") + "\n").unwrap();
    let mut w = Window::open(HostSpec { journal: Some(old), budget: Some(0.0055), ..spec.clone() });
    w.until("the old session", |t, _| t.status == Status::Done);
    w.send(ToHost::prompt("spend, exact"));
    w.until("its turn", ended(1));
    assert_eq!(notices(&w.thread, "limit is reached"), 0, "{:?}", w.thread.usage);
    w.send(ToHost::Stop);

    // A session whose cost before is not known: its first turn here counts.
    let mut w = Window::open(HostSpec { journal: None, resume: Some("from-terminal".into()), budget: Some(0.001), ..spec.clone() });
    w.until("loaded", |t, _| t.status == Status::Done);
    w.send(ToHost::prompt("spend"));
    w.until("its limit", |t, _| notices(t, "limit is reached") == 1);
    w.send(ToHost::Stop);

    for (how, why) in [("free", "a cost of $0"), ("euro", "in EUR"), ("silent", "does not tell what it costs")] {
        let mut w = Window::open(HostSpec { journal: None, budget: Some(5.0), ..spec.clone() });
        w.until("a session", |t, _| t.status == Status::Idle);
        for turn in 1..=3 {
            w.send(ToHost::prompt(format!("spend, {how}")));
            w.until("a turn", ended(turn));
        }
        assert_eq!(notices(&w.thread, why), 1, "{how}: said once: {:?}", w.thread.entries);
        w.send(ToHost::Stop);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent run by npx whose download an earlier start cut short: npm
/// fails on it at every start; the host clears that copy and starts it
/// again, once.
#[cfg(unix)]
#[test]
#[ignore]
fn an_acp_agent_whose_npx_copy_was_cut_short() {
    let dir = std::env::temp_dir().join(format!("ideae-acp-npx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let broken = dir.join("cache/_npx/0123abcd");
    std::fs::create_dir_all(broken.join("node_modules")).unwrap();
    // npx as npm is then: the error while the copy is there, the agent once it is gone.
    let script = dir.join("npx.sh");
    std::fs::write(
        &script,
        format!(
            "if [ -d '{b}' ]; then echo \"npm error enoent Could not read package.json: Error: ENOENT: no such file or directory, open '{b}/package.json'\" >&2; exit 254; fi\nexec {agent}\n",
            b = broken.display(),
            agent = super::fake::command()
        ),
    )
    .unwrap();
    let spec = HostSpec { command: format!("sh {}", script.display()), cwd: dir.clone(), env: vec![(super::fake::ENV.into(), "1".into())], ..Default::default() };
    let mut w = Window::open(spec);
    w.until("started after the copy was cleared", |t, _| t.status == Status::Idle);
    assert!(!broken.exists(), "the copy cut short is gone");
    assert!(w.thread.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.contains("cut short"))));
    w.send(ToHost::prompt("hi"));
    w.until("an answer", |t, _| t.last_said() == Some("Hello there."));
    w.send(ToHost::Stop);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent that ends itself with a command of its own: told so, not by
/// its last debug lines, and started again with its session.
#[cfg(unix)]
#[test]
#[ignore]
fn an_acp_agent_that_ends_itself() {
    let dir = crate::testing::fresh("acp-self");
    let spec = HostSpec { command: super::fake::command(), cwd: dir.clone(), env: vec![(super::fake::ENV.into(), "1".into())], journal: Some(dir.join("j.jsonl")), ..Default::default() };
    let mut w = Window::open(spec);
    w.until("a session", |t, _| t.status == Status::Idle);
    w.send(ToHost::prompt("hi"));
    w.until("an answer", |t, _| t.status == Status::Done);
    w.send(ToHost::prompt("clean up"));
    w.until("started again", |t, _| t.status == Status::Done && t.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.contains("started again"))));
    let notice = w.thread.entries.iter().rev().find_map(|e| match e { Entry::Notice { text } => Some(text.clone()), _ => None }).unwrap();
    assert!(notice.contains("by its own command `kill"), "{notice}");
    w.send(ToHost::prompt("hi"));
    w.until("it answers again", |t, _| t.last_said() == Some("Hello there."));
    w.send(ToHost::Stop);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Many tool calls and a command that prints a lot: few changes, a
/// journal that does not grow with every look at the output.
#[test]
#[ignore]
fn an_acp_agent_under_load() {
    let dir = crate::testing::fresh("acp-load");
    let journal = dir.join("j.jsonl");
    let spec = HostSpec { command: super::fake::command(), cwd: dir.clone(), env: vec![(super::fake::ENV.into(), "1".into())], journal: Some(journal.clone()), ..Default::default() };
    let mut w = Window::open(spec);
    w.until("a session", |t, _| t.status == Status::Idle);
    let started = Instant::now();
    w.send(ToHost::prompt("tools"));
    w.until("the tools", |t, _| t.status == Status::Done);
    let tools = w.thread.entries.iter().filter(|e| matches!(e, Entry::Tool(_))).count();
    eprintln!("300 tool calls: {:?}", started.elapsed());
    assert_eq!(tools, 300);
    assert!(started.elapsed() < Duration::from_secs(5));
    let started = Instant::now();
    w.send(ToHost::prompt("noisy"));
    w.until("the noisy command", |t, _| t.status == Status::Done && t.last_said() == Some("Noisy done."));
    let Some(Entry::Tool(noisy)) = w.thread.entries.iter().rev().find(|e| matches!(e, Entry::Tool(t) if t.terminal.is_some())) else { panic!("no command") };
    assert!(noisy.output.trim_end().ends_with("20000"), "its last output shown");
    let shown = w.heard.iter().filter(|m| matches!(m, ToWindow::Op { op: super::thread::Op::Set { .. } })).count();
    let size = std::fs::metadata(&journal).unwrap().len();
    eprintln!("noisy command: {:?}, {shown} changes, journal {size} bytes", started.elapsed());
    assert!(size < 2 * super::host::JOURNAL_MOST, "{size} bytes of journal");
    w.send(ToHost::Stop);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The host as a process of its own, when the daemon runs it.
#[test]
#[ignore]
fn host_process() {
    if std::env::var(host::SPEC_ENV).is_ok() || std::env::var("IDEAE_TEST_ACP_HOST").is_ok() {
        host::run_process();
    }
}

/// The host in a real daemon, a process of its own: a window attaches,
/// prompts, goes away; another attaches and is told the whole thread,
/// the agent having run on meanwhile.
///
/// `cargo test -- --ignored an_acp_agent` after changing the daemon's pipes.
#[cfg(unix)]
#[test]
#[ignore]
fn an_acp_agent_in_the_daemon_outlives_its_window() {
    use crate::daemon::proto::{self, Frame, KIND_BYTES, Msg, Size, Spec};
    use std::os::unix::net::UnixStream;
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let dir = crate::testing::fresh("acp-daemon");
    std::fs::write(dir.join("f.txt"), "one\n").unwrap();
    // SAFETY: set before anything of the daemon reads it.
    unsafe { std::env::set_var("IDEAE_STATE", dir.join("state.json")) };
    let _daemon = crate::daemon::tests::start();
    let path = proto::socket_path();
    let spec = HostSpec {
        command: super::fake::command(),
        cwd: dir.clone(),
        env: vec![(super::fake::ENV.into(), "1".into())],
        journal: Some(dir.join("journal.jsonl")),
        ..Default::default()
    };
    let exe = std::env::current_exe().unwrap().display().to_string();
    let program = [exe.as_str(), "--exact", "acp::tests::host_process", "--ignored", "--nocapture", "--test-threads=1"].map(String::from).to_vec();
    // As the window starts it: the spec on its first line, not in its environment.
    let first = String::from_utf8(super::wire::line(&spec)).unwrap();
    let pipe = Spec { cwd: dir.clone(), env: vec![("IDEAE_TEST_ACP_HOST".into(), "1".into())], input: Some(first), program };
    let size = Size { cols: 80, rows: 24, cell_w: 8, cell_h: 16 };
    let id = "task#acp".to_string();

    let attach = |pipe: &Spec| {
        let mut stream = (0..200)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(20));
                UnixStream::connect(&path).ok()
            })
            .expect("the daemon listens");
        proto::write_msg(&mut stream, &Msg::Hello { protocol: proto::PROTOCOL, version: crate::build_watch::build_id() }).unwrap();
        assert!(matches!(proto::read_frame(&mut stream), Ok(Frame::Msg(Msg::Welcome { .. }))));
        proto::write_msg(&mut stream, &Msg::Open { id: id.clone(), spec: pipe.clone(), size }).unwrap();
        proto::write_bytes(&mut stream, KIND_BYTES, &id, &super::wire::line(&ToHost::Attach { version: super::wire::VERSION })).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream
    };
    let mut lines = super::wire::Lines::default();
    let mut until = |stream: &mut UnixStream, thread: &mut Thread, done: &dyn Fn(&Thread) -> bool| loop {
        if done(thread) {
            return;
        }
        match proto::read_frame(stream) {
            Ok(Frame::Bytes { bytes, .. }) => {
                for line in lines.feed(&bytes) {
                    match super::wire::parse::<ToWindow>(&line) {
                        Some(ToWindow::Hello { thread: t, .. }) => *thread = *t,
                        Some(ToWindow::Op { op }) => thread.apply(op),
                        _ => {}
                    }
                }
            }
            Ok(_) => {}
            Err(e) => panic!("{e}: {thread:#?}"),
        }
    };

    let mut stream = attach(&pipe);
    let mut thread = Thread::default();
    until(&mut stream, &mut thread, &|t| t.status == Status::Idle);
    proto::write_bytes(&mut stream, KIND_BYTES, &id, &super::wire::line(&ToHost::prompt("hi"))).unwrap();
    until(&mut stream, &mut thread, &|t| t.status == Status::Working);
    drop(stream);

    // Another window: the turn ended while none was there.
    std::thread::sleep(Duration::from_millis(300));
    let mut stream = attach(&pipe);
    let mut again = Thread::default();
    until(&mut stream, &mut again, &|t| t.status == Status::Done && t.last_said() == Some("Hello there."));
    // A command left running in the background, then the session ended:
    // the agent and all it started end with the host.
    proto::write_bytes(&mut stream, KIND_BYTES, &id, &super::wire::line(&ToHost::prompt("serve"))).unwrap();
    until(&mut stream, &mut again, &|t| t.last_said() == Some("Serving."));
    let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
    let pid_in = |name: &str| std::fs::read_to_string(dir.join(name)).ok().and_then(|p| p.trim().parse::<i32>().ok());
    let (agent, server) = (pid_in("agent.pid").expect("the agent's pid"), pid_in("bg.pid").expect("the server's pid"));
    assert!(alive(agent) && alive(server));
    proto::write_msg(&mut stream, &Msg::Kill { id: id.clone() }).unwrap();
    let gone = (0..60).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        !alive(agent) && !alive(server)
    });
    assert!(gone, "the agent ({}) and its server ({}) ended with the host", alive(agent), alive(server));
    let mut check = UnixStream::connect(&path).unwrap();
    proto::write_msg(&mut check, &Msg::Hello { protocol: proto::PROTOCOL, version: crate::build_watch::build_id() }).unwrap();
    let Ok(Frame::Msg(Msg::Welcome { sessions, .. })) = proto::read_frame(&mut check) else { panic!("no welcome") };
    assert!(sessions.is_empty(), "the host ended with its session: {sessions:?}");
    // Shut down while its socket is there to be asked on.
    drop(_daemon);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Auto: what the rules do not know the agent's own model is asked about,
/// in a session apart. Its yes lets it through, its no and its silence are
/// your question with the reason; an answer holds for the same command
/// while its script is the same; a push is asked whatever; what you
/// always allow is, and the agent is only ever told "once".
#[test]
#[ignore]
fn an_acp_agent_judged_by_its_model() {
    let dir = crate::testing::fresh("acp-judge");
    std::fs::write(dir.join("a.py"), "print('judge-yes')\n").unwrap();
    let env = vec![(super::fake::ENV.into(), "1".into())];
    let spec = HostSpec { command: super::fake::command(), cwd: dir.clone(), env, policy: "rules".into(), judge_secs: 20, options: vec![("model".into(), "big".into())], ..Default::default() };
    let judged = || std::fs::read_to_string(dir.join("judged.txt")).unwrap_or_default().lines().count();
    let last = |t: &Thread| t.entries.iter().rev().find_map(|e| match e { Entry::Tool(tool) => Some(tool.clone()), _ => None }).unwrap();
    let turns_ended = |t: &Thread| t.turns.values().filter(|t| t.ended.is_some()).count();
    let turns = |t: &Thread, n: usize| t.status == Status::Done && t.turns.values().filter(|t| t.ended.is_some()).count() == n;
    let mut w = Window::open(spec.clone());
    w.until("a session with its model", |t, _| t.status == Status::Idle && t.option("model").is_some_and(|o| o.current == "big"));

    w.send(ToHost::prompt("command python3 a.py"));
    w.until("let through", |t, _| turns(t, 1));
    assert_eq!(last(&w.thread).decided.as_deref(), Some("Allowed: the model found it safe: only prints"));
    assert_eq!(w.thread.last_said(), Some("Answered yes."));
    let shown = std::fs::read_to_string(dir.join("judge.txt")).unwrap();
    assert!(shown.starts_with("big\n") && shown.contains("command python3 a.py") && shown.contains("print('judge-yes')"), "the model of the chat, your prompt, the command and its script: {shown}");
    assert!(!w.thread.entries.iter().any(|e| matches!(e, Entry::Thought { .. }) || matches!(e, Entry::Agent { text } if text.contains("ALLOW"))), "nothing of it is in the conversation");
    assert!(!w.thread.commands.is_empty(), "nor are its session's commands taken for the chat's");
    assert_eq!(w.thread.usage.as_ref().and_then(|u| u.dollars()), Some(0.002), "what it cost is the chat's");

    w.send(ToHost::prompt("command python3 a.py"));
    w.until("the same again", |t, _| turns(t, 2));
    assert_eq!(judged(), 1, "not asked twice");
    // One it wrote in the temporary folder is shown to it too.
    let away = std::env::temp_dir().join(format!("ideae-judge-away-{}", std::process::id()));
    std::fs::create_dir_all(&away).unwrap();
    std::fs::write(away.join("dec.py"), "print('judge-away')\n").unwrap();
    w.send(ToHost::prompt(format!("command cd {} && python3 dec.py", away.display())));
    w.until("let through as well", |t, _| turns(t, 3));
    let shown = std::fs::read_to_string(dir.join("judge.txt")).unwrap();
    let _ = std::fs::remove_dir_all(&away);
    assert!(shown.contains("print('judge-away')"), "{shown}");
    w.send(ToHost::prompt("command ./x judge-tool"));
    w.until("its own tools declined, and its answer not taken", |t, _| t.status == Status::Asking);
    let asked = last(&w.thread).permission.unwrap();
    assert_eq!(asked.why.as_deref(), Some("Not judged by the model: it tried to act instead of answering"));
    w.send(ToHost::Answer { request: asked.request, option: None });
    w.until("over", |t, _| turns(t, 4));
    std::fs::write(dir.join("a.py"), "print('judge-no')\n").unwrap();
    w.send(ToHost::prompt("command python3 a.py"));
    w.until("its script changed", |t, _| t.status == Status::Asking);
    assert_eq!(judged(), 4);
    let asked = last(&w.thread).permission.unwrap();
    assert_eq!(asked.why.as_deref(), Some("The model asks you: it posts somewhere"));
    assert_eq!(asked.always, ["run python3 a.py"]);
    w.send(ToHost::Answer { request: asked.request, option: Some("yes".into()) });
    w.until("your yes", |t, _| turns(t, 5));
    w.send(ToHost::prompt("command python3 a.py"));
    w.until("your yes holds", |t, _| turns(t, 6));
    assert_eq!((judged(), last(&w.thread).decided.as_deref()), (4, Some("Allowed: the same as you allowed before")));

    w.send(ToHost::prompt("command git push"));
    w.until("a push", |t, _| t.status == Status::Asking);
    let asked = last(&w.thread).permission.unwrap();
    assert_eq!((judged(), asked.why.as_deref(), asked.always.len()), (4, Some("Always asked: it pushes"), 0));
    w.send(ToHost::Answer { request: asked.request, option: None });
    w.until("declined", |t, _| turns(t, 7));

    // Asked with no turn at work (a subagent in the background): Esc answers that too.
    w.send(ToHost::prompt("ask later"));
    w.until("asked after its turn", |t, _| turns_ended(t) == 8 && t.status == Status::Asking);
    w.send(ToHost::Cancel);
    w.until("answered", |t, _| turns(t, 8) && t.asking().is_none());
    // More scripts than it is shown: yours, not judged by some of them.
    for n in 0..5 {
        std::fs::write(dir.join(format!("s{n}.py")), "").unwrap();
    }
    w.send(ToHost::prompt("command python3 s0.py && python3 s1.py && python3 s2.py && python3 s3.py && python3 s4.py"));
    w.until("too many", |t, _| t.status == Status::Asking);
    let asked = last(&w.thread).permission.unwrap();
    assert_eq!(asked.why.as_deref(), Some("Not judged by the model: there is too much of it to be shown whole"));
    w.send(ToHost::Answer { request: asked.request, option: None });
    w.until("declined", |t, _| turns(t, 9));

    // Stopped while it is judged: nothing is left asking.
    w.send(ToHost::prompt("command ./x judge-slow"));
    w.until("being judged", |t, _| t.entries.iter().any(|e| matches!(e, Entry::Tool(t) if t.judging)));
    w.send(ToHost::Cancel);
    w.until("stopped", |t, _| turns(t, 10));
    assert!(!last(&w.thread).judging && last(&w.thread).permission.is_none());

    // "Always" is ideae's, and holds for a question that waits.
    w.send(ToHost::Rules { always: vec!["run git fetch *".into()], judge_secs: 1, auto_unanswered_secs: 0 });
    w.send(ToHost::prompt("command git fetch origin"));
    w.until("always allowed", |t, _| turns(t, 11));
    assert_eq!(last(&w.thread).decided.as_deref(), Some("Allowed: always in this project (git fetch *)"));
    // No answer in time, twice: it is not asked any more, and that is said.
    for n in 0..2 {
        w.send(ToHost::prompt(format!("command ./x{n} judge-slow")));
        w.until("late", |t, _| t.status == Status::Asking);
        let asked = last(&w.thread).permission.unwrap();
        assert_eq!(asked.why.as_deref(), Some("Not judged by the model: no answer in 1 s"));
        if n == 0 {
            w.send(ToHost::Answer { request: asked.request, option: None });
        } else {
            w.send(ToHost::Rules { always: asked.always, judge_secs: 1, auto_unanswered_secs: 0 });
        }
        w.until("over", |t, _| turns(t, 12 + n));
    }
    assert!(w.thread.entries.iter().any(|e| matches!(e, Entry::Notice { text } if text.contains("by its rules alone"))));
    let before = judged();
    w.send(ToHost::prompt("command ./y"));
    w.until("yours", |t, _| t.status == Status::Asking);
    assert_eq!((judged(), last(&w.thread).permission.unwrap().why), (before, None));
    w.send(ToHost::Stop);

    // The judge off; its session deleted at the end of one that had it.
    let _ = std::fs::remove_file(dir.join("deleted.txt"));
    let mut w = Window::open(spec.clone());
    w.until("a session", |t, _| t.status == Status::Idle && t.option("model").is_some_and(|o| o.current == "big"));
    w.send(ToHost::prompt("command ./z"));
    w.until("judged", |t, _| turns(t, 1));
    w.send(ToHost::Stop);
    let until = Instant::now() + Duration::from_secs(5);
    while !dir.join("deleted.txt").exists() {
        assert!(Instant::now() < until, "its session stays in the agent's list");
        std::thread::sleep(Duration::from_millis(20));
    }
    let before = judged();
    let mut w = Window::open(HostSpec { judge_secs: 0, ..spec });
    w.until("a session", |t, _| t.status == Status::Idle);
    w.send(ToHost::prompt("command ./z"));
    w.until("asked", |t, _| t.status == Status::Asking);
    assert_eq!(judged(), before);
    w.send(ToHost::Stop);
}

/// Asked a question beside the task's agent, it changes a file only when
/// you say so, whatever answers its other questions.
#[test]
#[ignore]
fn an_acp_agent_asked_aside_changes_nothing_unasked() {
    let dir = crate::testing::fresh("acp-aside");
    std::fs::write(dir.join("f.txt"), "one\n").unwrap();
    let spec = HostSpec { command: super::fake::command(), cwd: dir.clone(), env: vec![(super::fake::ENV.into(), "1".into())], policy: "all".into(), aside: true, ..Default::default() };
    let mut w = Window::open(spec);
    w.until("a session", |t, _| t.status == Status::Idle);
    w.send(ToHost::prompt("please edit"));
    w.until("a question", |t, _| t.status == Status::Asking && t.asking().is_some());
    assert!(w.thread.asking().and_then(|t| t.permission.as_ref()).and_then(|p| p.why.as_deref()).is_some_and(|why| why.starts_with("Asked aside")));
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "one\n");
    w.send(ToHost::Stop);
}

/// ideae's own agent as the app runs it: its host a process of its own,
/// the model's API a stand-in; and one question asked of the program.
#[cfg(unix)]
#[test]
#[ignore]
fn an_acp_agent_of_ideae_s_own() {
    use crate::agents::{Ask, Kind, Profile, own};
    use crate::testing::model_api::{self, Reply};
    use std::io::{BufRead as _, Write as _};
    let dir = crate::testing::fresh("acp-own");
    let api = model_api::start(|asked, _| {
        let last = asked.body["messages"].as_array().and_then(|m| m.last()).cloned().unwrap_or_default();
        match (last["role"].as_str(), last["content"].to_string()) {
            (Some("user"), said) if said.contains("make it") => Reply::calls(&[("write", serde_json::json!({ "path": "made.txt", "content": "made\n" })), ("shell", serde_json::json!({ "command": "env > env.txt" }))]),
            (Some("tool"), _) => Reply::says("Made."),
            _ => Reply::says("feat: a title"),
        }
    });
    let mut profile = Profile { kind: Kind::Own, acp: true, ..Default::default() };
    profile.env = [(own::PROVIDER, "custom"), (own::BASE, &api.base), (own::KEY, "sk-of-the-test")].map(|(k, v)| (k.to_string(), v.to_string())).into();
    profile.choices.insert("model".into(), "m".into());
    let app = crate::testing::app_binary();

    let mut spec = HostSpec { cwd: dir.clone(), journal: Some(dir.join("j/journal.jsonl")), policy: "all".into(), own: Some(own::connection(&profile)), ..Default::default() };
    spec.env = vec![("IDEAE_STATE".into(), dir.join("state.json").display().to_string())];
    let mut host = std::process::Command::new(&app).arg("--acp-host").env("IDEAE_STATE", dir.join("state.json")).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let mut stdin = host.stdin.take().unwrap();
    for line in [super::wire::line(&spec), super::wire::line(&ToHost::Attach { version: super::wire::VERSION }), super::wire::line(&ToHost::prompt("make it"))] {
        stdin.write_all(&line).unwrap();
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let out = host.stdout.take().unwrap();
    std::thread::spawn(move || std::io::BufReader::new(out).lines().map_while(Result::ok).for_each(|line| drop(tx.send(line))));
    let mut thread = Thread::default();
    while !(thread.status == Status::Done && thread.last_said() == Some("Made.")) {
        let line = rx.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|e| panic!("{e}: {thread:#?}"));
        match super::wire::parse::<ToWindow>(line.as_bytes()) {
            Some(ToWindow::Hello { thread: told, .. }) => thread = *told,
            Some(ToWindow::Op { op }) => thread.apply(op),
            _ => {}
        }
    }
    stdin.write_all(&super::wire::line(&ToHost::Stop)).unwrap();
    drop(stdin);
    assert!(host.wait().unwrap().success());
    assert!(thread.steers);
    assert_eq!(std::fs::read_to_string(dir.join("made.txt")).unwrap(), "made\n");
    assert!(!std::fs::read_to_string(dir.join("env.txt")).unwrap().contains("sk-of-the-test"), "its commands do not see the key");
    assert!(api.asked().iter().all(|a| a.headers.contains("sk-of-the-test")));

    // The exe of a test is not the app's: the app's is asked.
    let shot = crate::agents::OneShot { program: app.display().to_string(), ..profile.adapter().one_shot(&profile, &Ask::Quick).unwrap() };
    assert_eq!(shot.ask("a title?", Some(&dir), Duration::from_secs(20)).unwrap().0.trim(), "feat: a title");
    let _ = std::fs::remove_dir_all(&dir);
}
