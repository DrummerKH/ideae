//! The host of an ACP agent: starts it, speaks ACP with it (JSON-RPC on its
//! standard streams), keeps the conversation as a [`Thread`] and its
//! journal, and tells a window what changed. It answers the agent's own
//! requests: file reads (from the window's editor when it has the file
//! open with edits), file writes, and permission questions, which wait for
//! a window, or are answered yes for a variant left to work.
//!
//! ideae's own agent ([`crate::own`]) is no process but a thread of the
//! host; all else here is the same for it.
//!
//! In the daemon it is a process of its own (`ideae --acp-host`), so the
//! agent outlives the window and the daemon's other sessions a bad agent;
//! without a daemon it is a thread of the window.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::thread::{AuthMethod, ConfigOption, Diff, Entry, Location, Op, OptionValue, Permission, Picture, PlanItem, Prompt, SlashCommand, Status, Thread, Tokens, Tool, Turn, Usage, acp_tokens};
use super::wire::{self, HostSpec, ToHost, ToWindow};

/// What tells the user of a question no window sees (the app's desktop
/// notification); a host on a server has none.
pub static NOTIFY: std::sync::OnceLock<fn(&str, &str)> = std::sync::OnceLock::new();

pub const SPEC_ENV: &str = "IDEAE_ACP_SPEC";

/// Text a tool gave back, kept from its end.
const OUTPUT_KEPT: usize = 64 << 10;
/// Of a command still running, sent again at every look.
const OUTPUT_LIVE: usize = 16 << 10;
/// What the agent printed on its error stream, for when it ends.
const STDERR_KEPT: usize = 4 << 10;
/// Its log grows to this, then starts anew (the part before kept as .old).
const LOG_MOST: u64 = 1 << 20;
/// How long a file read waits for the window's buffer before the disk.
const BUFFER_WAIT: Duration = Duration::from_millis(1500);
/// Streamed text is sent at most this often, in one piece.
const FLUSH_EVERY: Duration = Duration::from_millis(50);
const IDLE_WAIT: Duration = Duration::from_secs(5);
/// JSON-RPC's code for an agent that wants to be signed in.
const AUTH_REQUIRED: i64 = -32000;
/// How long an agent has to answer `initialize`: its first start through
/// npx or uvx downloads it first.
const START_WAIT: Duration = Duration::from_secs(180);
/// How long, at its end, it waits for the judge's session to be deleted.
const JUDGE_END_WAIT: Duration = Duration::from_millis(500);
/// A journal grown past this, and well past its snapshot, is written anew.
pub const JOURNAL_MOST: u64 = 8 << 20;
/// An agent that ends mid-turn is started again once in this long.
const RESTART_EVERY: Duration = Duration::from_secs(60);

mod judge;

pub enum Event {
    /// Made on another thread for the window: sent as it is.
    Tell(ToWindow),
    Agent(Value),
    AgentGone,
    Window(ToHost),
    WindowGone,
    TermExited { id: String, code: Option<i32>, signal: Option<String> },
    /// What the turn of prompt `ix` changed, looked at once it ended.
    Changed { ix: usize, changed: super::thread::Changed },
}

enum Call {
    Initialize,
    NewSession,
    LoadSession,
    Prompt,
    Choose { id: String, value: String },
    Authenticate,
    /// A prompt told in the midst of a turn, or that it forgets some.
    Steer,
    Back,
    /// Of Auto's judge, about the question `request`.
    Judge { request: u64, step: judge::Step },
    JudgeEnd,
}

struct PendingRead {
    rpc: Value,
    path: PathBuf,
    line: Option<usize>,
    limit: Option<usize>,
    until: Instant,
}

enum Agent {
    Process { child: Child, stdin: ChildStdin, stderr: Arc<Mutex<VecDeque<u8>>> },
    /// ideae's own ([`crate::own::agent`]), on a thread here; `gone` closes with it.
    Own { tx: mpsc::Sender<Value>, gone: mpsc::Receiver<()> },
}

pub struct Host {
    spec: HostSpec,
    thread: Thread,
    agent: Option<Agent>,
    out: Box<dyn FnMut(ToWindow) + Send>,
    journal: Option<std::fs::File>,
    /// Bytes in the journal, and in its snapshot when it was last written.
    journal_bytes: u64,
    snapshot_bytes: u64,
    next_id: u64,
    calls: HashMap<u64, Call>,
    /// Tool call ids to their entries.
    tools: HashMap<String, usize>,
    /// Permission questions waiting: our number to the agent's request id.
    asks: HashMap<u64, Value>,
    reads: HashMap<u64, PendingRead>,
    next_request: u64,
    /// Streamed text not sent yet: the entry and what came for it.
    streaming: Option<(usize, String)>,
    load_session: bool,
    auth_methods: Vec<AuthMethod>,
    /// A session being loaded replays its conversation: ignored when the
    /// journal has it already.
    replaying: bool,
    /// The agent took the prompt and has not answered yet.
    prompting: bool,
    /// The numbers of those told in the midst of the turn and not heard yet,
    /// as they are in [`Thread::telling`].
    told: Vec<u64>,
    next_told: u64,
    /// The turn is being stopped: nothing told is heard in it any more.
    stopping: bool,
    /// What the spec chooses holds over what the thread did, until its session is open.
    anew: bool,
    /// Commands it runs through the app, by terminal id.
    terminals: HashMap<String, super::terminal::Term>,
    /// The tool call that shows each terminal, by its id.
    shown_at: HashMap<String, usize>,
    next_terminal: u64,
    /// The first prompt queued goes at the turn's end, held or not.
    send_first: bool,
    /// Since when a question of this turn waits for you.
    asking_since: Option<Instant>,
    tx: Option<mpsc::Sender<Event>>,
    /// The first prompt of a new session, if the one asked for is not loaded.
    otherwise: Option<String>,
    /// A prompt changed while the agent was starting: made once it is there.
    changing: Option<(usize, Prompt, bool)>,
    /// A window is there to ask in (the daemon says when the last goes).
    window_here: bool,
    /// When each question waiting was asked.
    asked_at: HashMap<u64, Instant>,
    /// npx's broken cache was cleared once this run: not again.
    npx_mended: bool,
    /// The session's cost as the agent last told it (USD), None while what
    /// it cost before is not known; what this run spent, and whether that
    /// is its budget: then no prompt goes.
    cost_seen: Option<f64>,
    spent: f64,
    over_budget: bool,
    /// A turn ended in this run; that its limit does not hold was said.
    turned: bool,
    limit_told: bool,
    /// When `initialize` was sent and is not answered yet.
    starting: Option<Instant>,
    /// When the agent was last started again after it ended mid-turn.
    restarted: Option<Instant>,
    /// What the agent's process before had under way when it ended, told
    /// with the next prompt.
    cut: crate::cut::Cut,
    /// Its subagents' sessions: where what each says and does is written.
    children: HashMap<String, PathBuf>,
    judge: judge::Judge,
    /// What each call under way was given, by its id: a question about it
    /// may not say it again.
    raw_inputs: HashMap<String, Value>,
}

impl Host {
    pub fn new(spec: HostSpec, out: Box<dyn FnMut(ToWindow) + Send>) -> Self {
        if let (Some(journal), Some(before)) = (&spec.journal, &spec.journal_before) {
            super::carry_journal(before, journal, &spec.cwd);
        }
        let (mut thread, journal, snapshot_bytes, cut) = open_journal(spec.journal.as_deref());
        // Subagents of a process of before: not at work in this one; their files where the journal is now.
        for child in thread.children.iter_mut() {
            if child.state == "running" {
                child.state = "unknown".into();
            }
            if let (Some(journal), Some(name)) = (&spec.journal, Path::new(&child.transcript).file_name()) {
                child.transcript = super::children_dir(journal).join(name).display().to_string();
            }
        }
        // Your pictures too: a journal carried over or restored has them beside it.
        if let Some(journal) = &spec.journal {
            let kept = super::children_dir(journal);
            for picture in thread.turns.values_mut().flat_map(|t| &mut t.images).chain(thread.queued.iter_mut().chain(&mut thread.telling).flat_map(|p| &mut p.images)) {
                if let Some(here) = Path::new(&picture.path).file_name().map(|name| kept.join(name)).filter(|here| here.is_file()) {
                    picture.path = here.display().to_string();
                }
            }
        }
        let children = thread.children.iter().map(|c| (c.id.clone(), PathBuf::from(&c.transcript))).collect();
        let mut host = Self {
            spec,
            thread,
            agent: None,
            out,
            journal,
            journal_bytes: snapshot_bytes,
            snapshot_bytes,
            next_id: 0,
            calls: HashMap::new(),
            tools: HashMap::new(),
            asks: HashMap::new(),
            reads: HashMap::new(),
            next_request: 0,
            streaming: None,
            load_session: false,
            auth_methods: Vec::new(),
            replaying: false,
            prompting: false,
            told: Vec::new(),
            next_told: 0,
            stopping: false,
            anew: false,
            terminals: HashMap::new(),
            shown_at: HashMap::new(),
            next_terminal: 0,
            send_first: false,
            asking_since: None,
            tx: None,
            starting: None,
            restarted: None,
            cut,
            children,
            judge: judge::Judge::default(),
            raw_inputs: HashMap::new(),
            otherwise: None,
            changing: None,
            window_here: true,
            asked_at: HashMap::new(),
            cost_seen: None,
            spent: 0.0,
            turned: false,
            limit_told: false,
            npx_mended: false,
            over_budget: false,
        };
        // A journal of before has it rounded: the exact one is not less, or it would be a count begun anew.
        host.cost_seen = host.thread.usage.as_ref().and_then(|u| u.usd().map(|usd| if u.amount.is_none() { (usd - 0.005).max(0.0) } else { usd }));
        // Spent before it starts: nothing goes.
        host.over_budget = host.spec.budget.is_some_and(|b| b <= 0.0);
        host.reindex_tools();
        let whom = host.spec.own.as_ref().map(crate::own::Connection::whom).unwrap_or_default();
        host.anew = host.spec.anew || (!host.thread.whom.is_empty() && !whom.is_empty() && host.thread.whom != whom);
        // A conversation gone on with keeps who answers its questions: the
        // spec has what was chosen last, in whatever task that was.
        let begun = !host.thread.policy.is_empty() && host.prompted();
        if !begun && host.thread.policy != host.spec.policy {
            let policy = host.spec.policy.clone();
            host.record(Op::Policy { policy });
        }
        host
    }

    /// Runs until the window says stop or goes away for good.
    pub fn serve(mut self, tx: mpsc::Sender<Event>, rx: mpsc::Receiver<Event>) {
        self.tx = Some(tx.clone());
        self.start(tx);
        let mut flushed = Instant::now();
        loop {
            // Idle (nothing streamed, run, read or asked), it waits for the
            // next event: woken twenty times a second, every chat of every task paid.
            let wait = if self.has_timed_work() { FLUSH_EVERY } else { IDLE_WAIT };
            let event = match rx.recv_timeout(wait) {
                Ok(event) => Some(event),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            match event {
                Some(Event::Agent(msg)) => self.from_agent(msg),
                Some(Event::AgentGone) => self.agent_gone(),
                Some(Event::Window(ToHost::Stop)) | Some(Event::WindowGone) => break,
                Some(Event::Window(msg)) => self.from_window(msg),
                Some(Event::TermExited { id, code, signal }) => self.term_exited(id, code, signal),
                Some(Event::Tell(msg)) => (self.out)(msg),
                Some(Event::Changed { ix, changed }) => {
                    if let Some(turn) = self.thread.turns.get(&ix) {
                        let turn = Turn { changed: Some(changed), ..turn.clone() };
                        self.emit(Op::Turn { ix, turn });
                    }
                }
                None => {}
            }
            // Streamed text goes out at most every FLUSH_EVERY, in one piece,
            // even while the agent never pauses.
            if flushed.elapsed() >= FLUSH_EVERY {
                self.show_terminals();
                self.flush();
                self.expire_reads();
                self.compact_journal();
                self.decline_unanswered();
                self.judge_late();
                if matches!(self.thread.status, Status::SignIn | Status::Exited(_)) {
                    if let Some((_, prompt, _)) = self.changing.take() {
                        self.not_instead(prompt, "The agent did not start: nothing was changed, what you wrote waits above the input.");
                    }
                }
                if self.starting.is_some_and(|at| at.elapsed() > START_WAIT) {
                    self.starting = None;
                    self.stop_agent();
                    let why = format!("It did not answer in {} minutes", START_WAIT.as_secs() / 60);
                    self.notice(format!("The agent did not start: {}.", why.to_lowercase()));
                    self.emit(Op::Status { status: Status::Exited(Some(why)) });
                }
                flushed = Instant::now();
            }
        }
        self.flush();
        // The judge's session is not left in the agent's list.
        self.end_judge(self.judge.busy());
        let until = Instant::now() + JUDGE_END_WAIT;
        while self.judge.ending() {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Event::Agent(msg)) => self.from_agent(msg),
                Ok(Event::AgentGone) | Err(_) => break,
                Ok(_) => {}
            }
        }
        self.stop_agent();
    }

    /// What the loop's tick has to do: text to flush, a terminal to show,
    /// a read or a question with a deadline, an agent that has yet to answer.
    fn has_timed_work(&self) -> bool {
        self.streaming.is_some()
            || self.starting.is_some()
            || self.judge.busy()
            || self.changing.is_some()
            || !self.reads.is_empty()
            || (self.spec.unanswered_secs > 0 && !self.asked_at.is_empty())
            || self.terminals.iter().any(|(id, term)| self.shown_at.contains_key(id) && term.shown != usize::MAX)
    }

    fn start(&mut self, tx: mpsc::Sender<Event>) {
        let started = match self.spec.own.clone() {
            Some(conn) => Ok(start_own(&self.spec, &self.options_now(), conn, self.kept_dir(), tx)),
            None => spawn_agent(&self.spec, tx),
        };
        match started {
            Ok(agent) => {
                self.agent = Some(agent);
                self.starting = Some(Instant::now());
                self.call(Call::Initialize, "initialize", json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {
                        "fs": { "readTextFile": true, "writeTextFile": true },
                        "terminal": true,
                        "auth": { "terminal": true },
                        // Its subagents as sessions of their own, not their calls in its conversation.
                        "subagents": {},
                        "_meta": { "terminal-auth": true },
                    },
                    "clientInfo": { "name": "ideae", "version": env!("CARGO_PKG_VERSION") },
                }));
            }
            Err(e) => {
                self.notice(format!("Could not start `{}`: {e}", self.spec.command));
                self.emit(Op::Status { status: Status::Exited(Some(e.to_string())) });
            }
        }
    }

    // ------------------------------------------------------------ the window

    fn from_window(&mut self, msg: ToHost) {
        match msg {
            ToHost::Attach { .. } => {
                self.window_here = true;
                self.flush();
                let thread = Box::new(self.thread.clone());
                (self.out)(ToWindow::Hello { version: wire::VERSION, thread });
            }
            ToHost::Prompt { text, files, images } => {
                let images = images.into_iter().filter_map(|i| self.keep_image(i)).collect();
                self.prompt(Prompt { text, files, images })
            }
            ToHost::Cancel => self.cancel(),
            ToHost::Answer { request, option } => {
                self.you_answered(request, option.as_deref());
                self.answer(request, option, None)
            }
            ToHost::Choose { id, value } => self.choose(id, value),
            ToHost::Authenticate { method } => {
                self.call(Call::Authenticate, "authenticate", json!({ "methodId": method }));
            }
            ToHost::Buffer { request, text } => {
                if let Some(read) = self.reads.remove(&request) {
                    self.finish_read(read, text);
                }
            }
            ToHost::Unqueue => self.queue(Vec::new()),
            ToHost::SendNow { at } => {
                if at < self.thread.queued.len() {
                    let mut queued = self.thread.queued.clone();
                    let first = queued.remove(at);
                    queued.insert(0, first);
                    let going = self.thread.going + usize::from(at >= self.thread.going);
                    self.queue(queued);
                    self.held(self.thread.held, going);
                    self.send_first = true;
                    self.stop_turn();
                    self.next_queued();
                }
            }
            ToHost::Tell { at } => self.tell(at),
            ToHost::Instead { ix, text, files, images, files_back } => {
                let images = images.into_iter().filter_map(|i| self.keep_image(i)).collect();
                self.instead(ix, Prompt { text, files, images }, files_back)
            }
            ToHost::Unhold => {
                self.hold(false);
                self.next_queued();
            }
            ToHost::Take { at } => {
                if at < self.thread.queued.len() {
                    let mut queued = self.thread.queued.clone();
                    queued.remove(at);
                    let going = self.thread.going - usize::from(at < self.thread.going);
                    self.queue(queued);
                    self.held(self.thread.held, going);
                }
            }
            ToHost::Policy { policy } => {
                self.spec.policy = policy.clone();
                self.emit(Op::Policy { policy });
                self.policy_changed();
            }
            ToHost::Rules { always, judge_secs } => {
                self.spec.always = always;
                self.spec.judge_secs = judge_secs;
                self.rules_changed();
            }
            ToHost::Otherwise { prompt } => self.otherwise = Some(prompt),
            ToHost::Detached => {
                self.window_here = false;
                for (_, read) in std::mem::take(&mut self.reads) {
                    self.finish_read(read, None);
                }
                // A question asked a moment ago, to a window now gone.
                if let Some(tool) = self.thread.asking() {
                    let what = if tool.title.is_empty() { tool.kind.clone() } else { tool.title.clone() };
                    self.notify_desktop(&format!("Allow: {what}?"));
                }
            }
            // Several git runs: off the loop, which goes on streaming.
            ToHost::Preview { ix } => {
                let (cwd, name, tree, tx) = (self.spec.cwd.clone(), self.checkpoint_name(), self.thread.checkpoints.get(&ix).cloned(), self.tx.clone());
                std::thread::spawn(move || {
                    let files = tree.and_then(|tree| restorable(&cwd, &name, &tree)).map(|(_, files)| files);
                    if let Some(tx) = tx {
                        let _ = tx.send(Event::Tell(ToWindow::Restorable { ix, files }));
                    }
                });
            }
            ToHost::Restore { ix } => self.restore(ix),
            ToHost::Stop => {}
        }
    }

    /// Model, mode and the like as they are to be: a conversation gone on
    /// with keeps its own, the spec has what was chosen last, in whatever
    /// task that was.
    fn options_now(&self) -> Vec<(String, String)> {
        let kept: Vec<(String, String)> = match self.prompted() && !self.anew {
            true => self.thread.options.iter().map(|o| (o.id.clone(), o.current.clone())).collect(),
            false => Vec::new(),
        };
        let spec = self.spec.options.iter().filter(|(id, _)| !kept.iter().any(|(k, _)| k == id)).cloned();
        spec.chain(kept.iter().cloned()).collect()
    }

    fn prompted(&self) -> bool {
        self.thread.entries.iter().any(|e| matches!(e, Entry::User { .. }))
    }

    /// The prompts that wait, from now; none left, nothing is held.
    fn queue(&mut self, prompts: Vec<Prompt>) {
        let none = prompts.is_empty();
        self.emit(Op::Queued { prompts });
        if none {
            self.send_first = false;
            self.hold(false);
        }
    }

    /// What waits, waits for you: not sent on its own.
    fn hold(&mut self, held: bool) {
        self.held(held, 0);
    }

    /// `going`: so many of the first go all the same.
    fn held(&mut self, held: bool, going: usize) {
        let held = held && !self.thread.queued.is_empty();
        let going = if held { going.min(self.thread.queued.len()) } else { 0 };
        if (self.thread.held, self.thread.going) != (held, going) {
            self.emit(Op::Held { held, going });
        }
    }

    /// A pasted picture into its file beside the journal: the thread has its
    /// path, not its bytes. It goes with the conversation, as its subagents' files do.
    fn keep_image(&self, image: wire::Image) -> Option<Picture> {
        if let Some(path) = image.path {
            return Some(Picture { mime: image.mime, path });
        }
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD.decode(&image.data).ok()?;
        let ext = image.mime.strip_prefix("image/").filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("png");
        let file = self.kept_dir().join(format!("image-{:016x}.{ext}", crate::paths::stable_hash(&bytes)));
        if !file.is_file() {
            std::fs::create_dir_all(file.parent()?).ok()?;
            crate::fsx::write_atomic(&file, &bytes).ok()?;
        }
        Some(Picture { mime: image.mime, path: file.display().to_string() })
    }

    /// Where the files that go with the conversation are.
    fn kept_dir(&self) -> PathBuf {
        match &self.spec.journal {
            Some(journal) => super::children_dir(journal),
            None => std::env::temp_dir().join("ideae-acp-children"),
        }
    }

    fn prompt(&mut self, prompt: Prompt) {
        let prompt = Prompt { text: prompt.text.trim_end().to_string(), ..prompt };
        if prompt.text.is_empty() && prompt.images.is_empty() {
            return;
        }
        let mut queued = self.thread.queued.clone();
        // Nothing would take it now: kept with those that wait, not lost.
        let refused = if self.over_budget {
            Some("This agent's daily limit is spent: your prompt was not sent, it waits above the input. Raise the limit in its profile (Settings → Agents), or go on tomorrow.")
        } else if !self.thread.status.live() || (self.agent.is_none() && self.thread.status != Status::Starting) {
            Some("The agent has ended: your prompt was not sent, it waits above the input. Restart it to go on.")
        } else {
            None
        };
        if let Some(why) = refused {
            queued.push(prompt);
            self.queue(queued);
            self.hold(true);
            return self.notice(why.into());
        }
        let busy = self.prompting || matches!(self.thread.status, Status::Starting | Status::Working | Status::Asking | Status::SignIn);
        if busy {
            // Written now, it does not wait with those held: before them.
            let (held, going) = (self.thread.held, self.thread.going.min(queued.len()));
            queued.insert(if held { going } else { queued.len() }, prompt);
            self.queue(queued);
            return self.held(held, going + 1);
        }
        if self.thread.session.is_none() {
            return;
        }
        self.limit_unheld(self.turned);
        let ix = self.push_prompt(prompt);
        self.send_prompt(ix);
    }

    /// Your prompt into the thread, its turn begun.
    fn push_prompt(&mut self, prompt: Prompt) -> usize {
        let ix = self.thread.entries.len();
        let Prompt { text, files, images } = prompt;
        self.emit(Op::Push { entry: Entry::User { text } });
        self.emit(Op::Turn { ix, turn: Turn { files, images, started: now_ms(), ..Default::default() } });
        // Told in the midst of a turn, a question may be waiting for you still.
        if self.asks.is_empty() {
            self.emit(Op::Status { status: Status::Working });
        } else {
            self.asking_since = Some(Instant::now());
        }
        // The files as they are before it, to come back to: taken before the
        // agent has it (it may change them at once), after the window shows it.
        if let Some(tree) = super::checkpoint::take(&self.spec.cwd, &self.checkpoint_name()) {
            self.emit(Op::Checkpoint { ix, tree });
            self.prune_checkpoints();
        }
        ix
    }

    /// What the agent is sent of a prompt.
    fn blocks(&self, prompt: &Prompt) -> Vec<Value> {
        let Prompt { text, files, images } = prompt;
        let mut blocks = vec![json!({ "type": "text", "text": text })];
        for file in files {
            let name = file.strip_prefix(&self.spec.cwd).unwrap_or(file).to_string_lossy().into_owned();
            blocks.push(json!({ "type": "resource_link", "uri": format!("file://{}", file.display()), "name": name }));
        }
        if self.thread.images {
            use base64::Engine as _;
            blocks.extend(images.iter().filter_map(|i| {
                let data = base64::engine::general_purpose::STANDARD.encode(std::fs::read(&i.path).ok()?);
                Some(json!({ "type": "image", "mimeType": i.mime, "data": data }))
            }));
        }
        blocks
    }

    fn send_prompt(&mut self, ix: usize) {
        let Some(session) = self.thread.session.clone() else { return };
        let Some(Entry::User { text }) = self.thread.entries.get(ix) else { return };
        let Turn { files, images, .. } = self.thread.turns.get(&ix).cloned().unwrap_or_default();
        let mut blocks = self.blocks(&Prompt { text: text.clone(), files, images });
        (self.prompting, self.stopping) = (true, false);
        if let Some(notice) = std::mem::take(&mut self.cut).notice(crate::cut::now()) {
            blocks.push(json!({ "type": "text", "text": notice }));
        }
        let mut params = json!({ "sessionId": session, "prompt": blocks });
        if self.thread.steers {
            params["_meta"] = json!({ "ideae": { "entry": ix } });
        }
        self.call(Call::Prompt, "session/prompt", params);
    }

    /// The queued prompt at `at` into the turn under way: it is the next
    /// thing the agent hears. One it has no turn for any more is sent as
    /// any other, once that turn has ended ([`Self::answered`]).
    fn tell(&mut self, at: usize) {
        if at >= self.thread.queued.len() {
            return;
        }
        if !self.thread.steers || !self.prompting || self.stopping {
            return self.from_window(ToHost::SendNow { at });
        }
        let mut queued = self.thread.queued.clone();
        let prompt = queued.remove(at);
        let going = self.thread.going - usize::from(at < self.thread.going);
        self.queue(queued);
        self.held(self.thread.held, going);
        self.steer(prompt);
    }

    fn steer(&mut self, prompt: Prompt) {
        let Some(session) = self.thread.session.clone() else { return };
        self.next_told += 1;
        let told = self.next_told;
        self.told.push(told);
        let blocks = self.blocks(&prompt);
        let mut prompts = self.thread.telling.clone();
        prompts.push(prompt);
        self.emit(Op::Telling { prompts });
        self.call(Call::Steer, "_ideae/steer", json!({ "sessionId": session, "prompt": blocks, "_meta": { "ideae": { "told": told } } }));
    }

    /// The agent hears number `told` now: into the conversation, the files
    /// as they are before it kept. Its entry.
    fn heard(&mut self, told: u64) -> Option<usize> {
        let at = self.told.iter().position(|t| *t == told).filter(|_| self.prompting && !self.stopping)?;
        self.told.remove(at);
        let mut prompts = self.thread.telling.clone();
        let prompt = prompts.remove(at);
        self.emit(Op::Telling { prompts });
        self.flush();
        self.end_turn(false);
        Some(self.push_prompt(prompt))
    }

    /// What was told and not heard, taken back.
    fn take_told(&mut self) -> Vec<Prompt> {
        self.told.clear();
        let prompts = self.thread.telling.clone();
        if !prompts.is_empty() {
            self.emit(Op::Telling { prompts: Vec::new() });
        }
        prompts
    }

    fn instead(&mut self, ix: usize, prompt: Prompt, files_back: bool) {
        if self.thread.status == Status::Starting {
            if let Some((_, before, _)) = self.changing.replace((ix, prompt, files_back)) {
                self.not_instead(before, "Another prompt was changed before this one was sent: it waits above the input.");
            }
            return;
        }
        let mine = matches!(self.thread.entries.get(ix), Some(Entry::User { .. }));
        let (true, true, Some(session)) = (mine, self.thread.steers, self.thread.session.clone()) else {
            return self.not_instead(prompt, "This agent cannot go back in its conversation: nothing was changed, what you wrote waits above the input.");
        };
        if self.prompting || !matches!(self.thread.status, Status::Idle | Status::Done) {
            return self.not_instead(prompt, "The agent is not free: nothing was changed, what you wrote waits above the input.");
        }
        let mut put_back = None;
        if files_back {
            let Some((tree, now, changed)) = self.restorable(ix) else {
                return self.not_instead(prompt, "The files as they were before that prompt are kept no more: nothing was changed, what you wrote waits above the input.");
            };
            let restored = super::checkpoint::restore(&self.spec.cwd, &tree, &changed);
            for (_, path) in &changed {
                (self.out)(ToWindow::Wrote { path: self.spec.cwd.join(path) });
            }
            if let Err(e) = restored {
                self.not_instead(prompt, &format!("The files could not all be put back, the conversation stays as it was, what you wrote waits above the input: {e}"));
                // Some may have gone back: the way to where they were stays.
                let at = self.thread.entries.len() - 1;
                return self.emit(Op::Checkpoint { ix: at, tree: now });
            }
            put_back = (!changed.is_empty()).then_some((now, changed));
        }
        self.flush();
        self.emit(Op::Cut { ix });
        self.reindex_tools();
        self.shown_at.retain(|_, at| *at < ix);
        self.call(Call::Back, "_ideae/back", json!({ "sessionId": session, "entry": ix }));
        if let Some((now, changed)) = put_back {
            let at = self.thread.entries.len();
            self.notice(format!("Files put back as they were before the prompt you changed: {}.", named(&changed)));
            self.emit(Op::Checkpoint { ix: at, tree: now });
        }
        self.prompt(prompt);
    }

    /// It could not be: said, and what was written kept.
    fn not_instead(&mut self, prompt: Prompt, why: &str) {
        let mut queued = self.thread.queued.clone();
        queued.push(prompt);
        self.queue(queued);
        self.hold(true);
        self.notice(why.into());
    }

    /// The last prompt's turn is over; `failed`: not because the agent was done.
    fn end_turn(&mut self, failed: bool) {
        self.waited();
        let Some((&ix, turn)) = self.thread.turns.last_key_value().filter(|(_, t)| t.ended.is_none()) else { return };
        let turn = Turn { ended: Some(now_ms()), failed, ..turn.clone() };
        self.emit(Op::Turn { ix, turn });
        // Several git runs: off the loop.
        if let (Some(tree), Some(tx)) = (self.thread.checkpoints.get(&ix).cloned(), self.tx.clone()) {
            let (cwd, name) = (self.spec.cwd.clone(), self.checkpoint_name());
            std::thread::spawn(move || {
                if let Some(now) = super::checkpoint::take(&cwd, &name) {
                    let _ = tx.send(Event::Changed { ix, changed: super::checkpoint::counted(&cwd, &tree, &now) });
                }
            });
        }
        if failed {
            // What waited was to come after it, not in its place.
            self.hold(true);
        }
    }

    /// The time a question waited, onto its turn.
    fn waited(&mut self) {
        let Some(since) = self.asking_since.take() else { return };
        if let Some((&ix, turn)) = self.thread.turns.last_key_value().filter(|(_, t)| t.ended.is_none()) {
            let turn = Turn { waited: turn.waited + since.elapsed().as_millis() as u64, ..turn.clone() };
            self.emit(Op::Turn { ix, turn });
        }
    }

    /// The oldest checkpoints' refs dropped past the last KEPT (a tree two
    /// prompts share stays while a newer one has it); their buttons then
    /// say they are gone.
    fn prune_checkpoints(&mut self) {
        const KEPT: usize = 50;
        let count = self.thread.checkpoints.len();
        if count <= KEPT {
            return;
        }
        let newer: std::collections::HashSet<&String> = self.thread.checkpoints.values().skip(count - KEPT).collect();
        // The one that just fell out: those before it went earlier.
        let Some(tree) = self.thread.checkpoints.values().nth(count - KEPT - 1).filter(|t| !newer.contains(t)).cloned() else { return };
        super::checkpoint::drop_one(&self.spec.cwd, &self.checkpoint_name(), &tree);
    }

    /// A desktop notification, for when no window shows the chat.
    fn notify_desktop(&self, body: &str) {
        let Some(name) = &self.spec.notify_as else { return };
        if cfg!(test) {
            return;
        }
        if let Some(notify) = NOTIFY.get() {
            notify(&format!("{name} needs your answer"), body);
        }
    }

    /// Questions nobody answered in the time set: declined with the
    /// agent's own "reject", so it goes on with something else.
    fn decline_unanswered(&mut self) {
        let secs = self.spec.unanswered_secs;
        if secs == 0 || self.asked_at.is_empty() {
            return;
        }
        let limit = Duration::from_secs(secs);
        let waited = if secs % 60 == 0 { format!("{} minutes", secs / 60) } else { format!("{secs} s") };
        let late: Vec<u64> = self.asked_at.iter().filter(|(_, at)| at.elapsed() >= limit).map(|(r, _)| *r).collect();
        for request in late {
            self.asked_at.remove(&request);
            let reject = self.thread.entries.iter().find_map(|e| match e {
                Entry::Tool(t) => t.permission.as_ref().filter(|p| p.request == request).and_then(|p| p.options.iter().find(|o| o.kind == "reject_once").or_else(|| p.options.iter().find(|o| !o.allows())).map(|o| o.id.clone())),
                _ => None,
            });
            self.answer(request, reject, Some(format!("Declined: no answer in {waited}")));
        }
    }

    fn checkpoint_name(&self) -> String {
        super::checkpoint::thread_name(self.spec.journal.as_deref())
    }

    /// Entry `ix`'s checkpoint, the files now as a tree, and what differs.
    fn restorable(&self, ix: usize) -> Option<(String, String, Vec<(char, String)>)> {
        let tree = self.thread.checkpoints.get(&ix)?.clone();
        let (now, changed) = restorable(&self.spec.cwd, &self.checkpoint_name(), &tree)?;
        Some((tree, now, changed))
    }

    /// The files back as at entry `ix`, told in the chat with a way back.
    fn restore(&mut self, ix: usize) {
        if self.prompting || matches!(self.thread.status, Status::Working | Status::Asking) {
            return self.notice("The agent is working: stop its turn before putting files back.".into());
        }
        let Some((tree, now, changed)) = self.restorable(ix) else {
            return self.notice("That checkpoint is gone: the files stay as they are.".into());
        };
        if changed.is_empty() {
            return self.notice("Nothing changed since: the files are as they were.".into());
        }
        if let Err(e) = super::checkpoint::restore(&self.spec.cwd, &tree, &changed) {
            // Some may have gone back: the way to where they were stays.
            let at = self.thread.entries.len();
            self.notice(format!("The files could not all be put back: {e}"));
            self.emit(Op::Checkpoint { ix: at, tree: now });
            return;
        }
        let what = match self.thread.entries.get(ix) {
            Some(Entry::User { text }) => format!("before “{}”", text.lines().next().unwrap_or_default().chars().take(60).collect::<String>()),
            _ => "before the files were put back".to_string(),
        };
        let at = self.thread.entries.len();
        self.notice(format!("Files put back as they were {what}: {}. The agent is not told; say so in your next prompt if it should know.", named(&changed)));
        self.emit(Op::Checkpoint { ix: at, tree: now });
        for (_, path) in &changed {
            (self.out)(ToWindow::Wrote { path: self.spec.cwd.join(path) });
        }
    }

    fn next_queued(&mut self) {
        // Still starting or asking: the queue waits as it is, in its order.
        let busy = matches!(self.thread.status, Status::Starting | Status::Working | Status::Asking | Status::SignIn);
        if self.thread.queued.is_empty() || self.prompting || busy || !self.thread.status.live() || self.thread.session.is_none() {
            return;
        }
        let first = std::mem::take(&mut self.send_first);
        if self.over_budget {
            return self.hold(true);
        }
        if self.thread.held && !first && self.thread.going == 0 {
            return;
        }
        let going = self.thread.going.saturating_sub(1);
        let mut queued = self.thread.queued.clone();
        let next = queued.remove(0);
        self.queue(queued);
        self.held(self.thread.held, going);
        self.prompt(next);
    }

    /// The turn stopped by you: what waits for its end is kept, held.
    fn cancel(&mut self) {
        self.send_first = false;
        self.hold(true);
        self.stop_turn();
    }

    fn stop_turn(&mut self) {
        // Outside a turn too: a subagent in the background may ask.
        if !self.prompting && self.asks.is_empty() {
            return;
        }
        let Some(session) = self.thread.session.clone() else { return };
        self.stopping = self.prompting;
        self.notify("session/cancel", json!({ "sessionId": session }));
        let waiting: Vec<u64> = self.asks.keys().copied().collect();
        for request in waiting {
            self.answer(request, None, Some("Cancelled".into()));
        }
    }

    /// `option` None declines: with the agent's own "reject", else as cancelled.
    fn answer(&mut self, request: u64, option: Option<String>, why: Option<String>) {
        self.asked_at.remove(&request);
        let Some(rpc) = self.asks.remove(&request) else { return };
        let Some(judge::Case { ix, options, .. }) = self.case_over(request) else { return };
        let Some(Entry::Tool(mut tool)) = self.thread.entries.get(ix).cloned() else { return };
        tool.permission = None;
        tool.judging = false;
        let picked = match &option {
            Some(id) => options.iter().find(|o| &o.id == id),
            None if why.is_none() => options.iter().find(|o| o.kind == "reject_once").or_else(|| options.iter().find(|o| !o.allows())),
            None => None,
        };
        let outcome = match picked {
            Some(o) => json!({ "outcome": { "outcome": "selected", "optionId": o.id } }),
            None => json!({ "outcome": { "outcome": "cancelled" } }),
        };
        tool.decided = Some(why.unwrap_or_else(|| picked.map_or("Declined".into(), |o| o.name.clone())));
        self.respond(rpc, outcome);
        self.emit(Op::Set { ix, entry: Entry::Tool(tool) });
        if self.thread.asking().is_none() && self.thread.status == Status::Asking {
            self.waited();
            let status = if self.prompting { Status::Working } else { Status::Done };
            self.emit(Op::Status { status });
            // What came while it was asked, with no turn's end to go at.
            self.next_queued();
        }
    }

    fn choose(&mut self, id: String, value: String) {
        let Some(session) = self.thread.session.clone() else { return };
        let Some(option) = self.thread.options.iter().find(|o| o.id == id).cloned() else { return };
        // Its process may be started again: with this, not with what it began with.
        self.spec.options.retain(|(known, _)| *known != id);
        self.spec.options.push((id.clone(), value.clone()));
        let call = Call::Choose { id: id.clone(), value: value.clone() };
        match option.legacy.as_deref() {
            Some("mode") => self.call(call, "session/set_mode", json!({ "sessionId": session, "modeId": value })),
            Some("model") => self.call(call, "session/set_model", json!({ "sessionId": session, "modelId": value })),
            _ => self.call(call, "session/set_config_option", json!({ "sessionId": session, "configId": id, "value": value })),
        };
    }

    // ------------------------------------------------------------- the agent

    fn from_agent(&mut self, msg: Value) {
        let method = msg.get("method").and_then(Value::as_str).map(str::to_string);
        match (method, msg.get("id").cloned()) {
            (Some(method), Some(id)) => self.agent_request(&method, id, msg.get("params").cloned().unwrap_or(Value::Null)),
            (Some(method), None) => {
                if method == "session/update" {
                    if let Some(update) = msg.pointer("/params/update") {
                        if let Some(judge) = msg.pointer("/params/sessionId").and_then(Value::as_str).filter(|id| self.judge.owns(id)) {
                            return self.judge_update(judge, update);
                        }
                        let from = msg.pointer("/params/sessionId").and_then(Value::as_str);
                        if self.judge.opening() && from.is_some_and(|id| Some(id) != self.thread.session.as_deref() && !self.children.contains_key(id)) {
                            return;
                        }
                        // A subagent's session: to its own file.
                        match msg.pointer("/params/sessionId").and_then(Value::as_str).filter(|id| self.children.contains_key(*id)) {
                            Some(child) if update.get("sessionUpdate").and_then(Value::as_str) == Some("subagent_update") => {
                                let child = child.to_string();
                                self.child_announced(Some(child), update);
                            }
                            // Told again by a session loaded: its file has it.
                            Some(_) if self.replaying => {}
                            Some(child) => {
                                let file = self.children[child].clone();
                                child_wrote(&file, update);
                            }
                            None => self.update(update),
                        }
                    }
                }
            }
            (None, Some(id)) => {
                let Some(call) = id.as_u64().and_then(|id| self.calls.remove(&id)) else { return };
                match msg.get("error") {
                    Some(error) => self.failed(call, error),
                    None => self.answered(call, msg.get("result").cloned().unwrap_or(Value::Null)),
                }
            }
            _ => {}
        }
    }

    fn answered(&mut self, call: Call, result: Value) {
        match call {
            Call::Initialize => {
                self.starting = None;
                self.load_session = result.pointer("/agentCapabilities/loadSession").and_then(Value::as_bool).unwrap_or(false);
                let images = result.pointer("/agentCapabilities/promptCapabilities/image").and_then(Value::as_bool).unwrap_or(false);
                if images != self.thread.images {
                    self.emit(Op::Images { yes: images });
                }
                let steers = result.pointer("/agentCapabilities/_meta/ideae/steer").and_then(Value::as_bool).unwrap_or(false);
                if steers != self.thread.steers {
                    self.emit(Op::Steers { yes: steers });
                }
                self.auth_methods = auth_methods(&result);
                self.judge.end_with = ["delete", "close"].iter().zip(["session/delete", "session/close"]).find(|(can, _)| result.pointer(&format!("/agentCapabilities/sessionCapabilities/{can}")).is_some_and(|c| !c.is_null() && c != false)).map(|(_, method)| method);
                if let Some(info) = result.get("agentInfo") {
                    let name = info.get("title").or_else(|| info.get("name")).and_then(Value::as_str).unwrap_or_default();
                    let version = info.get("version").and_then(Value::as_str).unwrap_or_default();
                    let name = format!("{name} {version}").trim().to_string();
                    if !name.is_empty() {
                        self.emit(Op::Agent { name });
                    }
                }
                self.open_session();
            }
            Call::NewSession | Call::LoadSession => {
                self.replaying = false;
                // A new session where one was to be gone on with: told what it needs.
                let first = match call {
                    Call::NewSession => self.otherwise.take(),
                    _ => {
                        self.otherwise = None;
                        None
                    }
                };
                if let Some(id) = result.get("sessionId").and_then(Value::as_str).map(str::to_string).or_else(|| self.spec.resume.clone()) {
                    if self.thread.session.as_deref() != Some(id.as_str()) {
                        self.emit(Op::Session { id });
                    }
                }
                let options = config_options(&result);
                // A new session is chosen for as the spec says, ideae's own agent's as it was started.
                let wanted = match call {
                    Call::NewSession if self.spec.own.is_none() => self.spec.options.clone(),
                    _ => self.options_now(),
                };
                self.anew = false;
                if let Some(whom) = self.spec.own.as_ref().map(crate::own::Connection::whom).filter(|w| *w != self.thread.whom) {
                    self.emit(Op::Whom { whom });
                }
                if !options.is_empty() || !self.thread.options.is_empty() {
                    self.emit(Op::Options { options });
                }
                let status = if self.prompted() { Status::Done } else { Status::Idle };
                self.emit(Op::Status { status });
                if !self.thread.auth.is_empty() {
                    self.emit(Op::Auth { methods: Vec::new() });
                }
                for (id, value) in wanted {
                    let known = self.thread.options.iter().find(|o| o.id == id);
                    if known.is_some_and(|o| o.current != value && o.values.iter().any(|v| v.value == value)) {
                        self.choose(id, value);
                    }
                }
                if let Some(first) = first {
                    self.prompt(Prompt { text: first, ..Default::default() });
                }
                if let Some((ix, prompt, files_back)) = self.changing.take() {
                    self.instead(ix, prompt, files_back);
                }
                self.next_queued();
            }
            Call::Prompt => {
                self.prompting = false;
                self.flush();
                self.turn_used(result.get("usage").and_then(acp_tokens));
                let reason = result.get("stopReason").and_then(Value::as_str).unwrap_or_default();
                if let Some(why) = stopped_short(reason) {
                    self.notice(why);
                }
                // One cancelled may have used nothing to tell of.
                self.turned |= reason != "cancelled";
                self.limit_unheld(false);
                // It ended before it heard what it was told: that is a prompt then.
                let mut unheard = self.take_told();
                if reason == "cancelled" || self.stopping || self.over_budget {
                    self.untold(unheard);
                } else if !unheard.is_empty() {
                    self.end_turn(false);
                    let ix = self.push_prompt(unheard.remove(0));
                    self.send_prompt(ix);
                    unheard.into_iter().for_each(|prompt| self.steer(prompt));
                    return;
                }
                self.end_turn(false);
                if self.thread.status.live() && self.thread.status != Status::SignIn {
                    self.emit(Op::Status { status: Status::Done });
                }
                self.next_queued();
            }
            Call::Choose { id, value } => {
                let options = config_options(&result);
                if options.is_empty() {
                    self.emit(Op::Choose { id, value });
                } else {
                    self.emit(Op::Options { options });
                }
            }
            Call::Authenticate => {
                self.emit(Op::Auth { methods: Vec::new() });
                self.open_session();
            }
            Call::Steer | Call::Back => {}
            Call::Judge { request, step } => self.judge_answered(request, step, result),
            Call::JudgeEnd => self.judge_ended(),
        }
    }

    /// Told to a turn that was stopped or failed before it heard: it waits
    /// with the prompts that do, after those that go all the same.
    fn untold(&mut self, unheard: Vec<Prompt>) {
        if unheard.is_empty() {
            return;
        }
        let going = if self.thread.held { self.thread.going } else { 0 };
        let mut queued = self.thread.queued.clone();
        let at = going.max(usize::from(self.send_first)).min(queued.len());
        queued.splice(at..at, unheard);
        self.queue(queued);
        self.held(true, going);
    }

    fn failed(&mut self, call: Call, error: &Value) {
        let code = error.get("code").and_then(Value::as_i64).unwrap_or_default();
        let message = error.get("message").and_then(Value::as_str).unwrap_or("failed").to_string();
        let message = match error.pointer("/data/message").or_else(|| error.get("data")).and_then(Value::as_str) {
            Some(more) if !message.contains(more) => format!("{message}: {more}"),
            _ => message,
        };
        if matches!(call, Call::Prompt) {
            let unheard = self.take_told();
            self.untold(unheard);
        }
        match call {
            Call::Steer => {}
            Call::Back => self.notice(format!("The agent may still remember what was taken out: {message}")),
            Call::Judge { request, .. } => self.judge_failed(request, message),
            Call::JudgeEnd => self.judge_ended(),
            Call::LoadSession if code != AUTH_REQUIRED => {
                // The agent no longer has it: a new one, the thread kept for reading.
                self.replaying = false;
                self.notice(format!("The agent could not continue its session ({message}); a new one was started."));
                self.new_session();
            }
            _ if code == AUTH_REQUIRED => {
                self.replaying = false;
                if std::mem::take(&mut self.prompting) {
                    self.end_turn(true);
                }
                self.notice(message);
                self.emit(Op::Auth { methods: self.auth_methods.clone() });
                self.emit(Op::Status { status: Status::SignIn });
            }
            Call::Prompt => {
                self.prompting = false;
                self.notice(message);
                self.end_turn(true);
                self.emit(Op::Status { status: Status::Done });
                self.next_queued();
            }
            Call::Initialize | Call::NewSession => {
                self.starting = None;
                self.notice(message);
                self.emit(Op::Status { status: Status::Exited(None) });
            }
            Call::LoadSession | Call::Authenticate | Call::Choose { .. } => self.notice(message),
        }
    }

    fn open_session(&mut self) {
        // A session never prompted is kept by no agent: there is nothing to
        // load. One asked for by id (another agent's, carried on) may be.
        let prompted = self.prompted();
        match self.spec.resume.clone().or_else(|| self.thread.session.clone()) {
            Some(id) if self.load_session && (prompted || self.spec.resume.is_some()) => {
                // Its replay is the journal's again, unless this window has none.
                self.replaying = !self.thread.entries.is_empty();
                if self.thread.session.as_ref() != Some(&id) {
                    self.count_anew(None);
                }
                let servers = self.mcp_servers();
                self.call(Call::LoadSession, "session/load", json!({ "sessionId": id, "cwd": self.spec.cwd, "mcpServers": servers }));
            }
            _ => self.new_session(),
        }
    }

    /// Another session than the thread's: what that one used is not its
    /// own. `cost`: what it cost so far, where that is known.
    fn count_anew(&mut self, cost: Option<f64>) {
        self.cost_seen = cost;
        if self.thread.usage.as_ref().is_some_and(|u| *u != Usage::default()) {
            self.emit(Op::Usage { usage: Usage::default() });
        }
    }

    /// What the turn that ended used, where the agent says: added to its
    /// session's, unless the agent keeps that total itself.
    fn turn_used(&mut self, tokens: Option<Tokens>) {
        let mut usage = self.thread.usage.clone().unwrap_or_default();
        usage.turn = tokens;
        if let Some(tokens) = tokens.filter(|_| !usage.total_told) {
            usage.session.get_or_insert_default().add(&tokens);
        }
        self.used(usage);
    }

    /// Its budget spent: the turn stops here.
    fn within_budget(&mut self) {
        let Some(budget) = self.spec.budget.filter(|budget| !self.over_budget && self.spent >= *budget) else { return };
        self.over_budget = true;
        self.cancel();
        self.notice(format!(
            "Stopped: this agent's daily limit is reached ({} in this run, {} were left today). Raise it in its profile (Settings → Agents) and restart it to go on.",
            super::money(self.spent, "USD"),
            super::money(budget, "USD")
        ));
    }

    fn used(&mut self, usage: Usage) {
        if self.thread.usage.clone().unwrap_or_default() != usage {
            self.emit(Op::Usage { usage });
        }
    }

    /// A daily limit goes by the dollars the agent tells: one that cannot
    /// hold is said, once a run. `quiet`: the agent had its time to tell.
    fn limit_unheld(&mut self, quiet: bool) {
        if self.spec.budget.is_none() || self.limit_told {
            return;
        }
        // $0 after a turn that asked its model nothing (a command, one cancelled) tells nothing of the price.
        let asked = self.thread.usage.as_ref().is_some_and(|u| u.turn.is_some() || (quiet && u.session.is_none() && u.used > 0));
        let why = match self.thread.usage.as_ref().and_then(Usage::price) {
            Some((_, currency)) if currency != "USD" => format!("it tells its cost in {currency}, not in dollars"),
            Some((amount, _)) if amount <= 0.0 && asked => "it tells a cost of $0, so its model is free or its price is not known to it".into(),
            None if quiet => "it does not tell what it costs".into(),
            _ => return,
        };
        self.limit_told = true;
        self.notice(format!("This agent's daily limit does not stop it: {why}."));
    }

    fn new_session(&mut self) {
        self.count_anew(Some(0.0));
        let servers = self.mcp_servers();
        self.call(Call::NewSession, "session/new", json!({ "cwd": self.spec.cwd, "mcpServers": servers }));
    }

    /// ideae's own server, on stdio, which every ACP agent takes.
    fn mcp_servers(&self) -> Value {
        match &self.spec.mcp {
            Some((command, args, env)) => json!([{
                "name": "ideae",
                "command": command,
                "args": args,
                "env": env.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect::<Vec<_>>(),
            }]),
            None => json!([]),
        }
    }

    fn agent_request(&mut self, method: &str, rpc: Value, params: Value) {
        // The judge answers from what it was shown: it does nothing here.
        if let Some(session) = params.get("sessionId").and_then(Value::as_str).filter(|id| self.judge.owns(id)) {
            match method {
                "session/request_permission" => {
                    let no = params.get("options").and_then(Value::as_array).into_iter().flatten().find(|o| o.get("kind").and_then(Value::as_str) == Some("reject_once")).and_then(|o| o.get("optionId")).cloned();
                    self.respond(rpc, json!({ "outcome": no.map_or_else(|| json!({ "outcome": "cancelled" }), |id| json!({ "outcome": "selected", "optionId": id })) }))
                }
                _ => self.respond_error(rpc, -32601, "a permission check has no tools"),
            }
            return self.judge_acted(session);
        }
        match method {
            "session/request_permission" => self.permission(rpc, params),
            "fs/read_text_file" => {
                let path = PathBuf::from(params.get("path").and_then(Value::as_str).unwrap_or_default());
                let line = params.get("line").and_then(Value::as_u64).map(|n| n as usize);
                let limit = params.get("limit").and_then(Value::as_u64).map(|n| n as usize);
                let read = PendingRead { rpc, path, line, limit, until: Instant::now() + BUFFER_WAIT };
                // No window, no edits of its that are not on disk.
                if !self.window_here {
                    return self.finish_read(read, None);
                }
                self.next_request += 1;
                let request = self.next_request;
                (self.out)(ToWindow::Read { request, path: read.path.clone() });
                self.reads.insert(request, read);
            }
            "fs/write_text_file" => {
                let path = PathBuf::from(params.get("path").and_then(Value::as_str).unwrap_or_default());
                let content = params.get("content").and_then(Value::as_str).unwrap_or_default();
                let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, content));
                match written {
                    Ok(()) => {
                        self.respond(rpc, Value::Null);
                        (self.out)(ToWindow::Wrote { path });
                    }
                    Err(e) => self.respond_error(rpc, -32603, &e.to_string()),
                }
            }
            "_ideae/heard" if self.spec.own.is_some() => match params.get("told").and_then(Value::as_u64).and_then(|told| self.heard(told)) {
                Some(ix) => self.respond(rpc, json!({ "entry": ix })),
                None => self.respond_error(rpc, -32602, "it was not told that, or is being stopped"),
            },
            m if m.starts_with("terminal/") => self.terminal_request(m, rpc, &params),
            _ => self.respond_error(rpc, -32601, &format!("{method} is not supported")),
        }
    }

    fn terminal_request(&mut self, method: &str, rpc: Value, params: &Value) {
        let id = params.get("terminalId").and_then(Value::as_str).unwrap_or_default().to_string();
        let exit_status = |exit: &Option<(Option<i32>, Option<String>)>| exit.as_ref().map(|(code, signal)| json!({ "exitCode": code, "signal": signal }));
        match method {
            "terminal/create" => {
                let Some(tx) = self.tx.clone() else { return self.respond_error(rpc, -32603, "no host loop") };
                let command = params.get("command").and_then(Value::as_str).unwrap_or_default();
                let args = strings(params.get("args"));
                let mut env = crate::env::run_made(self.spec.env.iter().filter(|(name, _)| !self.spec.keys.contains(name)).cloned().collect());
                env.extend(params.get("env").and_then(Value::as_array).into_iter().flatten().filter_map(|v| {
                    Some((v.get("name")?.as_str()?.to_string(), v.get("value")?.as_str()?.to_string()))
                }));
                let cwd = params.get("cwd").and_then(Value::as_str).map(PathBuf::from).unwrap_or_else(|| self.spec.cwd.clone());
                let limit = params.get("outputByteLimit").and_then(Value::as_u64).map(|n| n as usize);
                self.next_terminal += 1;
                let id = format!("t{}", self.next_terminal);
                match super::terminal::Term::start(id.clone(), command, &args, &env, &cwd, limit, tx) {
                    Ok(term) => {
                        self.terminals.insert(id.clone(), term);
                        self.respond(rpc, json!({ "terminalId": id }));
                    }
                    Err(e) => self.respond_error(rpc, -32603, &format!("{command}: {e}")),
                }
            }
            "terminal/output" => match self.terminals.get(&id) {
                Some(term) => {
                    let (output, truncated) = term.output();
                    let status = exit_status(&term.exit);
                    self.respond(rpc, json!({ "output": output, "truncated": truncated, "exitStatus": status }));
                }
                None => self.respond_error(rpc, -32602, "no such terminal"),
            },
            "terminal/wait_for_exit" => match self.terminals.get_mut(&id) {
                Some(term) => match &term.exit {
                    Some((code, signal)) => {
                        let result = json!({ "exitCode": code, "signal": signal });
                        self.respond(rpc, result);
                    }
                    None => term.waiting.push(rpc),
                },
                None => self.respond_error(rpc, -32602, "no such terminal"),
            },
            "terminal/kill" => {
                if let Some(term) = self.terminals.get(&id) {
                    term.kill();
                }
                self.respond(rpc, Value::Null);
            }
            "terminal/release" => {
                // Its last output first, onto its card for good.
                self.show_terminals();
                self.shown_at.remove(&id);
                if let Some(term) = self.terminals.remove(&id) {
                    term.kill();
                }
                self.respond(rpc, Value::Null);
            }
            _ => self.respond_error(rpc, -32601, &format!("{method} is not supported")),
        }
    }

    fn term_exited(&mut self, id: String, code: Option<i32>, signal: Option<String>) {
        let Some(term) = self.terminals.get_mut(&id) else { return };
        term.exit = Some((code, signal.clone()));
        let waiting = std::mem::take(&mut term.waiting);
        for rpc in waiting {
            self.respond(rpc, json!({ "exitCode": code, "signal": signal }));
        }
        // Its last output, whatever the agent does next.
        self.show_terminals();
    }

    /// What the commands printed since, onto the cards of their tool calls.
    /// Live, it goes to the window alone; its last output, once it ended,
    /// to the journal too (written there at every look, a long build's
    /// output filled it).
    fn show_terminals(&mut self) {
        let mut changed: Vec<(usize, String, bool)> = Vec::new();
        for (id, term) in self.terminals.iter_mut() {
            let Some(&ix) = self.shown_at.get(id) else { continue };
            if term.shown == usize::MAX {
                continue;
            }
            let written = term.written();
            if written != term.shown || term.exit.is_some() {
                let last = term.exit.is_some();
                term.shown = if last { usize::MAX } else { written };
                changed.push((ix, term.tail(if last { OUTPUT_KEPT } else { OUTPUT_LIVE }), last));
            }
        }
        for (ix, output, last) in changed {
            if let Some(Entry::Tool(tool)) = self.thread.entries.get(ix) {
                if tool.output != output {
                    let mut tool = tool.clone();
                    tool.output = output;
                    let op = Op::Set { ix, entry: Entry::Tool(tool) };
                    if last {
                        self.emit(op);
                    } else {
                        self.flush();
                        self.thread.apply(op.clone());
                        (self.out)(ToWindow::Op { op });
                    }
                }
            }
        }
    }

    fn finish_read(&mut self, read: PendingRead, buffer: Option<String>) {
        let text = match buffer {
            Some(text) => Ok(text),
            None => std::fs::read_to_string(&read.path),
        };
        match text {
            Ok(text) => {
                let text = match (read.line, read.limit) {
                    (None, None) => text,
                    (line, limit) => {
                        let from = line.unwrap_or(1).saturating_sub(1);
                        text.split_inclusive('\n').skip(from).take(limit.unwrap_or(usize::MAX)).collect()
                    }
                };
                self.respond(read.rpc, json!({ "content": text }));
            }
            Err(e) => self.respond_error(read.rpc, -32002, &format!("{}: {e}", read.path.display())),
        }
    }

    fn expire_reads(&mut self) {
        let now = Instant::now();
        let late: Vec<u64> = self.reads.iter().filter(|(_, r)| r.until <= now).map(|(id, _)| *id).collect();
        for id in late {
            if let Some(read) = self.reads.remove(&id) {
                self.finish_read(read, None);
            }
        }
    }

    fn update(&mut self, update: &Value) {
        let kind = update.get("sessionUpdate").and_then(Value::as_str).unwrap_or_default();
        // A loaded session's conversation, told again: the journal has it.
        // What it offers now (commands, choices, usage) is still news.
        let told_again = matches!(kind, "agent_message_chunk" | "agent_thought_chunk" | "user_message_chunk" | "tool_call" | "tool_call_update" | "plan");
        if told_again && self.replaying {
            return;
        }
        let text = || update.get("content").map(block_text).unwrap_or_default();
        match kind {
            "agent_message_chunk" => self.stream(text(), |t| Entry::Agent { text: t }),
            "agent_thought_chunk" => self.stream(text(), |t| Entry::Thought { text: t }),
            "user_message_chunk" => self.stream(text(), |t| Entry::User { text: t }),
            "tool_call" | "tool_call_update" => {
                self.tool_update(update, false);
            }
            "plan" => {
                let items = update
                    .get("entries")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|e| PlanItem {
                        text: e.get("content").and_then(Value::as_str).unwrap_or_default().to_string(),
                        status: e.get("status").and_then(Value::as_str).unwrap_or("pending").to_string(),
                    })
                    .collect();
                let last_prompt = self.thread.entries.iter().rposition(|e| matches!(e, Entry::User { .. }));
                let plan = self.thread.entries.iter().rposition(|e| matches!(e, Entry::Plan { .. })).filter(|&ix| last_prompt.is_none_or(|p| ix > p));
                match plan {
                    Some(ix) => self.emit(Op::Set { ix, entry: Entry::Plan { items } }),
                    None => self.emit(Op::Push { entry: Entry::Plan { items } }),
                }
            }
            "available_commands_update" => {
                let commands = update
                    .get("availableCommands")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|c| {
                        Some(SlashCommand {
                            name: c.get("name")?.as_str()?.to_string(),
                            description: c.get("description").and_then(Value::as_str).unwrap_or_default().to_string(),
                        })
                    })
                    .collect();
                self.emit(Op::Commands { commands });
            }
            "current_mode_update" => {
                let value = update.get("currentModeId").and_then(Value::as_str).unwrap_or_default().to_string();
                if let Some(option) = self.thread.option("mode") {
                    let id = option.id.clone();
                    self.emit(Op::Choose { id, value });
                }
            }
            "config_option_update" => {
                let options = config_options(update);
                if !options.is_empty() {
                    self.emit(Op::Options { options });
                }
            }
            "usage_update" => {
                let n = |key: &str| update.get(key).and_then(Value::as_u64).unwrap_or_default();
                let mut usage = Usage { used: n("used"), size: n("size"), ..self.thread.usage.clone().unwrap_or_default() };
                if let Some((amount, currency)) = update.get("cost").and_then(told_cost) {
                    if currency == "USD" {
                        // Less than before: the agent began its count anew.
                        let grown = match self.cost_seen {
                            Some(seen) if amount >= seen => amount - seen,
                            Some(_) => amount,
                            // Told as the session opens: what it cost before. In a turn: that turn's too.
                            None if self.prompting || self.turned => amount,
                            None => 0.0,
                        };
                        self.cost_seen = Some(amount);
                        usage.spent = Some(usage.dollars().unwrap_or(0.0) + grown);
                        self.spent += grown;
                    }
                    usage.cost = Some(if currency == "USD" { format!("${amount:.2}") } else { format!("{amount:.2} {currency}") });
                    usage.amount = Some(amount);
                    usage.currency = Some(currency);
                }
                // The agent's own total of the session's tokens; `null`: it keeps none any more.
                if let Some(total) = update.get("cumulativeUsage") {
                    usage.session = acp_tokens(total);
                    usage.total_told = usage.session.is_some();
                }
                self.used(usage);
                self.within_budget();
            }
            "subagent_update" => self.child_announced(None, update),
            // ideae's own agent: a word of the app's, not of the model's.
            "_ideae_notice" if self.spec.own.is_some() => {
                if let Some(text) = update.get("text").and_then(Value::as_str) {
                    self.notice(text.to_string());
                }
            }
            "session_info_update" => {
                if let Some(title) = update.get("title").and_then(Value::as_str) {
                    self.emit(Op::Title { title: title.to_string() });
                }
            }
            _ => {}
        }
    }

    /// A subagent's session announced (by the agent's own session, or by
    /// the subagent `parent`), or what is known of it changed: kept in the
    /// thread for the window, its state in its file too.
    fn child_announced(&mut self, parent: Option<String>, update: &Value) {
        let Some(id) = update.get("sessionId").and_then(Value::as_str).filter(|id| !id.is_empty()) else { return };
        // A session loaded tells its subagents again: those the thread has are of before, as they were.
        if self.replaying && self.thread.children.iter().any(|c| c.id == id) {
            return;
        }
        let dir = self.kept_dir();
        let file = self.children.entry(id.to_string()).or_insert_with(|| dir.join(format!("acp-{}.jsonl", id.replace(['/', '\\'], "_")))).clone();
        let mut child = self.thread.children.iter().find(|c| c.id == id).cloned().unwrap_or_else(|| super::thread::ChildInfo { id: id.to_string(), state: "running".into(), parent, ..Default::default() });
        child.transcript = file.display().to_string();
        let text = |key: &str| update.get(key).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        if let Some(title) = text("title") {
            child.title = Some(title);
        }
        if let Some(about) = text("description") {
            child.about = Some(about);
        }
        if let Some(state) = update.pointer("/state/state").and_then(Value::as_str) {
            child.state = state.to_string();
            child_wrote(&file, update);
        }
        if self.thread.children.iter().any(|c| *c == child) {
            return;
        }
        self.emit(Op::Child { child });
    }

    /// Streamed text: onto the entry being written, else a new one.
    fn stream(&mut self, text: String, make: impl Fn(String) -> Entry) {
        if text.is_empty() {
            return;
        }
        let last = self.thread.entries.len().checked_sub(1);
        let same_kind = last.and_then(|ix| self.thread.entries.get(ix)).is_some_and(|e| std::mem::discriminant(e) == std::mem::discriminant(&make(String::new())));
        match (last, same_kind) {
            (Some(ix), true) => match &mut self.streaming {
                Some((at, pending)) if *at == ix => pending.push_str(&text),
                _ => {
                    self.flush();
                    self.streaming = Some((ix, text));
                }
            },
            _ => self.emit(Op::Push { entry: make(text) }),
        }
    }

    /// A tool call, new or updated, from what the agent sent of it.
    fn tool_update(&mut self, call: &Value, asked: bool) -> usize {
        let id = call.get("toolCallId").and_then(Value::as_str).unwrap_or_default().to_string();
        let (ix, mut tool) = match self.tools.get(&id).and_then(|&ix| match self.thread.entries.get(ix) {
            Some(Entry::Tool(tool)) => Some((ix, tool.clone())),
            _ => None,
        }) {
            Some(found) => found,
            None => (usize::MAX, Tool { id: id.clone(), status: "pending".into(), ..Default::default() }),
        };
        if let Some(title) = call.get("title").and_then(Value::as_str) {
            tool.title = title.to_string();
        }
        if let Some(kind) = call.get("kind").and_then(Value::as_str) {
            tool.kind = kind.to_string();
        }
        if let Some(status) = call.get("status").and_then(Value::as_str) {
            tool.status = status.to_string();
        }
        if let Some(locations) = call.get("locations").and_then(Value::as_array).filter(|l| !l.is_empty()) {
            tool.locations = locations
                .iter()
                .filter_map(|l| Some(Location { path: l.get("path")?.as_str()?.to_string(), line: l.get("line").and_then(Value::as_u64).map(|n| n as u32) }))
                .collect();
        }
        if let Some(content) = call.get("content").and_then(Value::as_array).filter(|c| !c.is_empty()) {
            let mut output = String::new();
            let mut diffs = Vec::new();
            for item in content {
                match item.get("type").and_then(Value::as_str) {
                    Some("diff") => diffs.push(Diff {
                        path: item.get("path").and_then(Value::as_str).unwrap_or_default().to_string(),
                        old: item.get("oldText").and_then(Value::as_str).map(str::to_string),
                        new: item.get("newText").and_then(Value::as_str).unwrap_or_default().to_string(),
                    }),
                    Some("terminal") => {
                        tool.terminal = item.get("terminalId").and_then(Value::as_str).map(str::to_string);
                        if let (Some(term), true) = (&tool.terminal, ix != usize::MAX) {
                            self.shown_at.insert(term.clone(), ix);
                        }
                    }
                    Some("content") => {
                        let text = item.get("content").map(block_text).unwrap_or_default();
                        if !text.is_empty() {
                            if !output.is_empty() {
                                output.push('\n');
                            }
                            output.push_str(&text);
                        }
                    }
                    _ => {}
                }
            }
            if !diffs.is_empty() {
                tool.diffs = diffs;
            }
            if !output.is_empty() {
                tool.output = tail(&output, OUTPUT_KEPT);
            }
        }
        if matches!(tool.status.as_str(), "completed" | "failed") {
            self.raw_inputs.remove(&id);
        } else if let Some(raw) = call.get("rawInput").filter(|raw| raw.as_object().is_some_and(|o| !o.is_empty())) {
            self.raw_inputs.insert(id.clone(), raw.clone());
        }
        if let Some(about) = call.get("rawInput").and_then(|raw| about(&self.spec.cwd, raw)) {
            tool.about = Some(about);
        }
        // Said by its title already.
        if tool.about.as_ref().is_some_and(|about| tool.title.contains(about.as_str())) {
            tool.about = None;
        }
        if !asked && matches!(tool.status.as_str(), "completed" | "failed") {
            tool.permission = None;
            tool.judging = false;
        }
        if ix == usize::MAX {
            let ix = self.thread.entries.len();
            if let Some(term) = &tool.terminal {
                self.shown_at.insert(term.clone(), ix);
            }
            self.tools.insert(id, ix);
            self.emit(Op::Push { entry: Entry::Tool(tool) });
            ix
        } else {
            self.emit(Op::Set { ix, entry: Entry::Tool(tool) });
            ix
        }
    }

    fn agent_gone(&mut self) {
        let mid_turn = std::mem::take(&mut self.prompting);
        self.starting = None;
        let unheard = self.take_told();
        self.untold(unheard);
        let Some(agent) = self.agent.take() else { return };
        let Ended { code, signal, said, broken_npx } = ended(agent);
        // A command of its own that ended processes: likely what ended it
        // (an agent cleaning up may take its own adapter for a stray one).
        let own_kill = self.thread.entries.iter().rev().take(8).find_map(|e| match e {
            Entry::Tool(t) if t.kind == "execute" && !matches!(t.status.as_str(), "completed") && ends_processes(&t.title) => Some(t.title.chars().take(80).collect::<String>()),
            _ => None,
        });
        // What it said last, when it reads as an error: an agent's own
        // debug lines say nothing of why it ended.
        let error_said = said.clone().filter(|s| s.to_lowercase().contains("error") || s.contains("panic") || s.contains("Traceback"));
        let words = match (code.flatten(), signal) {
            (Some(0), _) => None,
            // The shell that started it found no such program.
            (Some(127), _) => Some(missing_program(&self.spec.command)),
            (Some(code), _) => Some(error_said.or(said).unwrap_or_else(|| format!("exit code {code}"))),
            (None, Some(signal)) => Some(match &own_kill {
                Some(command) => format!("its process was ended (signal {signal}), it seems by its own command `{command}`"),
                None => format!("its process was ended by signal {signal}, not by the app"),
            }),
            (None, None) => said,
        };
        let abnormal = signal.is_some() || code.flatten().is_some_and(|c| c != 0);
        let asked: Vec<u64> = self.asks.keys().copied().collect();
        for request in asked {
            self.asks.remove(&request);
        }
        self.judge.gone();
        self.raw_inputs.clear();
        if matches!(self.thread.status, Status::Working | Status::Asking) || self.prompting {
            self.cut.turn = Some(None);
        }
        let stuck: Vec<usize> = (0..self.thread.entries.len())
            .filter(|&ix| matches!(&self.thread.entries[ix], Entry::Tool(t) if t.permission.is_some() || t.judging || matches!(t.status.as_str(), "pending" | "in_progress")))
            .collect();
        for ix in stuck {
            if let Some(Entry::Tool(mut tool)) = self.thread.entries.get(ix).cloned() {
                let asked = tool.permission.take().is_some() | std::mem::take(&mut tool.judging);
                if asked {
                    tool.decided = Some("The agent ended".into());
                }
                let running = matches!(tool.status.as_str(), "pending" | "in_progress");
                if running {
                    tool.status = "failed".into();
                    self.cut.calls.push(crate::cut::Run { what: tool.title.clone(), since: None });
                }
                if asked || running {
                    self.emit(Op::Set { ix, entry: Entry::Tool(tool) });
                }
            }
        }
        if mid_turn {
            self.end_turn(true);
        }
        self.calls.clear();
        self.reads.clear();
        for term in self.terminals.values() {
            term.kill();
        }
        // npx's copy of it cut short at an earlier start (npm never mends
        // that): cleared, and started again, once.
        if let (Some(dir), Some(tx), false) = (broken_npx, self.tx.clone(), self.npx_mended) {
            self.npx_mended = true;
            if std::fs::remove_dir_all(&dir).is_ok() {
                self.notice("npx kept a copy of this agent whose download was cut short at an earlier start, which npm does not mend: it was cleared, and the agent is downloaded and started again.".into());
                self.emit(Op::Status { status: Status::Starting });
                return self.start(tx);
            }
        }
        // Ended in the middle of its work, and not a moment ago: once more,
        // going on with its session.
        // Or ended by something it did not choose (a signal, a failure), its
        // turn closed in time or not.
        let again = (mid_turn || abnormal) && self.thread.session.is_some() && self.restarted.is_none_or(|at| at.elapsed() > RESTART_EVERY);
        if let (true, Some(tx)) = (again, self.tx.clone()) {
            self.restarted = Some(Instant::now());
            let why = words.map(|w| format!(" ({})", w.lines().last().unwrap_or_default())).unwrap_or_default();
            let when = if mid_turn { "in the middle of its turn" } else { "unexpectedly" };
            self.notice(format!("The agent stopped {when}{why}; it was started again and goes on with its session. Its last turn may need to be asked again."));
            self.emit(Op::Status { status: Status::Starting });
            return self.start(tx);
        }
        self.emit(Op::Status { status: Status::Exited(words) });
    }

    // -------------------------------------------------------------- plumbing

    fn call(&mut self, call: Call, method: &str, params: Value) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.calls.insert(id, call);
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn respond(&mut self, id: Value, result: Value) {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    fn respond_error(&mut self, id: Value, code: i64, message: &str) {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }));
    }

    fn send(&mut self, msg: Value) {
        let stdin = match &mut self.agent {
            Some(Agent::Process { stdin, .. }) => stdin,
            Some(Agent::Own { tx, .. }) => {
                let _ = tx.send(msg);
                return;
            }
            None => return,
        };
        let mut line = serde_json::to_vec(&msg).unwrap_or_default();
        line.push(b'\n');
        if stdin.write_all(&line).and_then(|_| stdin.flush()).is_err() {
            // It is gone; its end is told when its output closes.
        }
    }

    fn notice(&mut self, text: String) {
        self.emit(Op::Push { entry: Entry::Notice { text } });
    }

    /// Applies a change, keeps it in the journal and tells the window.
    fn emit(&mut self, op: Op) {
        self.flush();
        self.record(op);
    }

    fn record(&mut self, op: Op) {
        if let Some(journal) = &mut self.journal {
            let line = wire::line(&op);
            if journal.write_all(&line).is_ok() {
                self.journal_bytes += line.len() as u64;
            }
        }
        self.thread.apply(op.clone());
        (self.out)(ToWindow::Op { op });
    }

    /// Streamed text that waited, as one change.
    fn flush(&mut self) {
        if let Some((ix, text)) = self.streaming.take() {
            self.record(Op::Append { ix, text });
        }
    }

    /// A journal that grew large (a command's output shown live is written
    /// again with every change) is written anew as one snapshot.
    fn compact_journal(&mut self) {
        if self.journal_bytes < JOURNAL_MOST || self.journal_bytes < self.snapshot_bytes * 4 || self.streaming.is_some() {
            return;
        }
        let Some(path) = self.spec.journal.clone() else { return };
        // Closed first: Windows does not replace a file that is open.
        self.journal = None;
        match write_snapshot(&path, &self.thread) {
            Some((file, bytes)) => {
                self.journal = Some(file);
                self.journal_bytes = bytes;
                self.snapshot_bytes = bytes;
            }
            None => {
                self.journal = std::fs::OpenOptions::new().append(true).open(&path).ok();
                self.snapshot_bytes = self.journal_bytes;
            }
        }
    }

    fn reindex_tools(&mut self) {
        self.tools = self
            .thread
            .entries
            .iter()
            .enumerate()
            .filter_map(|(ix, e)| match e {
                Entry::Tool(tool) => Some((tool.id.clone(), ix)),
                _ => None,
            })
            .collect();
    }

    /// The agent and the commands it runs, ended together: asked, then
    /// killed, before this host goes (a thread left to kill later goes
    /// with it).
    fn stop_agent(&mut self) {
        // Its input closed: some agents end on that alone.
        let mut agent = match self.agent.take() {
            Some(Agent::Process { child, stdin, .. }) => {
                drop(stdin);
                Some(child)
            }
            Some(Agent::Own { tx, gone }) => {
                drop(tx);
                // What it still writes of its conversation is on disk then.
                let _ = gone.recv_timeout(Duration::from_millis(1500));
                None
            }
            None => None,
        };
        #[cfg(unix)]
        {
            let groups: Vec<i32> = self.terminals.values().map(|t| t.group() as i32).chain(agent.as_ref().map(|c| c.id() as i32)).collect();
            for &group in &groups {
                // SAFETY: the agent's and its commands' own process groups.
                unsafe { libc::kill(-group, libc::SIGTERM) };
            }
            let until = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < until {
                let agent_done = agent.as_mut().is_none_or(|c| c.try_wait().ok().flatten().is_some());
                if agent_done && self.terminals.values().all(|t| t.ended()) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            for &group in &groups {
                unsafe { libc::kill(-group, libc::SIGKILL) };
            }
            if let Some(child) = &mut agent {
                let _ = child.wait();
            }
        }
        #[cfg(not(unix))]
        {
            for term in self.terminals.values() {
                term.kill();
            }
            if let Some(child) = &mut agent {
                end(child);
            }
        }
    }
}

/// How an agent's process ended, and what it said last.
struct Ended {
    code: Option<Option<i32>>,
    signal: Option<i32>,
    said: Option<String>,
    broken_npx: Option<PathBuf>,
}

fn ended(agent: Agent) -> Ended {
    let Agent::Process { mut child, stderr, .. } = agent else {
        return Ended { code: None, signal: None, said: Some("ideae's agent failed inside: this is a bug of ideae".into()), broken_npx: None };
    };
    #[cfg_attr(not(unix), allow(unused_mut))]
    let (mut code, mut signal): (Option<Option<i32>>, Option<i32>) = (None, None);
    for _ in 0..20 {
        if let Ok(Some(status)) = child.try_wait() {
            code = Some(status.code());
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt as _;
                signal = status.signal();
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if code.is_none() {
        // It closed its output and runs on: of no use any more.
        end(&mut child);
    }
    // Its error stream may hold the reason a moment after.
    std::thread::sleep(Duration::from_millis(50));
    let stderr = stderr.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let broken_npx = half_installed_npx(&String::from_utf8_lossy(&stderr.iter().copied().collect::<Vec<u8>>()));
    Ended { code, signal, said: last_lines(&stderr), broken_npx }
}

/// The first of the files changed, and how many more.
fn named(changed: &[(char, String)]) -> String {
    let names: Vec<&str> = changed.iter().take(4).map(|(_, p)| p.as_str()).collect();
    let more = changed.len().saturating_sub(names.len());
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("{}{more}", names.join(", "))
}

/// ideae's own agent, in this process: it hears and says over channels what
/// others do over their pipes.
fn start_own(spec: &HostSpec, options: &[(String, String)], mut conn: crate::own::Connection, dir: PathBuf, tx: mpsc::Sender<Event>) -> Agent {
    for (id, value) in options {
        match id.as_str() {
            "model" => conn.model = value.clone(),
            "effort" => conn.effort = if value == "default" { String::new() } else { value.clone() },
            _ => {}
        }
    }
    let mcp = spec.mcp.as_ref().map(|(_, _, env)| crate::mcp::Who::of_env(|name| env.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())));
    let (gone_tx, gone) = mpsc::channel();
    let out = tx.clone();
    let start = crate::own::agent::Start { conn, cwd: spec.cwd.clone(), dir, mcp };
    let tx = crate::own::agent::start(
        start,
        Box::new(move |msg| {
            let _ = out.send(Event::Agent(msg));
        }),
        move || {
            drop(gone_tx);
            let _ = tx.send(Event::AgentGone);
        },
    );
    Agent::Own { tx, gone }
}

fn spawn_agent(spec: &HostSpec, tx: mpsc::Sender<Event>) -> std::io::Result<Agent> {
    let env = crate::env::run_made(spec.env.clone());
    let mut command = if cfg!(windows) {
        // Quoted words whole: a program under `C:\Users\Jane Doe\…`.
        let words = command_words(&spec.command);
        let mut command = crate::procs::command(words.first().map(String::as_str).unwrap_or_default());
        command.args(&words[1.min(words.len())..]);
        command
    } else {
        let mut command = std::process::Command::new("sh");
        let line = format!("exec {}", spec.command);
        if spec.login_shell {
            command.arg("-c").arg(r#"exec "${SHELL:-/bin/sh}" -lc "$1""#).arg("sh").arg(line);
        } else {
            command.arg("-c").arg(line);
        }
        command
    };
    command
        .current_dir(&spec.cwd)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .env_remove(crate::hook::SOCK_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        // Its own group, ended whole: the adapter and the agent it runs.
        command.process_group(0);
    }
    let mut child = crate::procs::spawn_tied(&mut command)?;
    let stdin = child.stdin.take().ok_or_else(|| std::io::Error::other("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("no stdout"))?;
    let stderr_pipe = child.stderr.take();
    let stderr: Arc<Mutex<VecDeque<u8>>> = Arc::default();
    let log_path = spec.journal.as_deref().map(log_path);
    // Its program alone: the rest of its line may hold what is private.
    let program = spec.command.split_whitespace().find(|w| !w.contains('=')).unwrap_or_default().to_string();
    if let Some(mut pipe) = stderr_pipe {
        let kept = stderr.clone();
        std::thread::spawn(move || {
            // What it says on its error stream, for when it goes wrong: in a
            // file of the user's alone, one older part kept past LOG_MOST.
            let mut log = log_path.as_deref().and_then(|p| {
                let mut options = std::fs::OpenOptions::new();
                options.create(true).append(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                options.open(p).ok()
            });
            if let Some(log) = &mut log {
                let _ = writeln!(log, "--- started at {} (unix time): {program}", chrono_now());
            }
            let mut buf = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let (Some(file), Some(path)) = (&mut log, log_path.as_deref()) {
                    let _ = file.write_all(&buf[..n]);
                    if file.metadata().is_ok_and(|m| m.len() > LOG_MOST) {
                        let _ = std::fs::rename(path, path.with_extension("log.old"));
                        log = private_file(path).ok();
                    }
                }
                let mut kept = kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                kept.extend(&buf[..n]);
                let excess = kept.len().saturating_sub(STDERR_KEPT);
                kept.drain(..excess);
            }
        });
    }
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).split(b'\n') {
            let Ok(line) = line else { break };
            if let Some(msg) = wire::parse::<Value>(&line) {
                if tx.send(Event::Agent(msg)).is_err() {
                    return;
                }
            }
        }
        let _ = tx.send(Event::AgentGone);
    });
    Ok(Agent::Process { child, stdin, stderr })
}

fn end(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as i32;
        // SAFETY: signals the agent's own process group.
        unsafe { libc::kill(-pid, libc::SIGTERM) };
        for _ in 0..20 {
            if child.try_wait().ok().flatten().is_some() {
                // What it started may take a moment longer.
                std::thread::sleep(Duration::from_millis(100));
                unsafe { libc::kill(-pid, libc::SIGKILL) };
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        unsafe { libc::kill(-pid, libc::SIGKILL) };
        let _ = child.wait();
    }
    // The tree: npx.cmd's node and what the adapter started, not the wrapper alone.
    #[cfg(not(unix))]
    {
        let _ = crate::procs::command("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"]).status();
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// A command line's words, double quotes keeping spaces in one.
fn command_words(line: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    words.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        words.push(word);
    }
    words
}

fn last_lines(bytes: &VecDeque<u8>) -> Option<String> {
    let text = String::from_utf8_lossy(&bytes.iter().copied().collect::<Vec<u8>>()).into_owned();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(3);
    Some(lines[start..].join("\n")).filter(|s| !s.is_empty())
}

/// The files now as a tree and what differs from `tree`; None when git no
/// longer has it (its ref gone with an archive).
fn restorable(cwd: &Path, name: &str, tree: &str) -> Option<(String, Vec<(char, String)>)> {
    let exists = crate::procs::command("git").current_dir(cwd).args(["cat-file", "-e", tree]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if !exists {
        return None;
    }
    let now = super::checkpoint::take(cwd, name)?;
    let changed = super::checkpoint::changes(cwd, tree, &now);
    Some((now, changed))
}

/// The agent's log, next to its journal.
pub fn log_path(journal: &Path) -> PathBuf {
    journal.with_extension("log")
}

/// Seconds since the epoch, as the log's marks.
fn chrono_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A new file only the user reads.
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    // Made before with another mode: made the user's now.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    Ok(file)
}

/// A command line that ends processes.
fn ends_processes(command: &str) -> bool {
    command.split(|c: char| c.is_whitespace() || c == ';' || c == '&' || c == '|').any(|w| matches!(w, "kill" | "pkill" | "killall" | "taskkill"))
}

/// The folder of npx's cache an agent's start failed on, when it is a
/// download cut short: `_npx/<hash>` with packages but no package.json,
/// which npm reports as ENOENT at every start after and never mends.
fn half_installed_npx(stderr: &str) -> Option<PathBuf> {
    // "… ENOENT: no such file or directory, open '<cache>/_npx/<hash>/package.json'"
    let at = stderr.find("ENOENT")?;
    let line = stderr[at..].lines().find(|l| l.contains("_npx") && l.contains("package.json") && l.contains("open '"))?;
    let path = line.split("open '").nth(1)?.split('\'').next()?;
    let dir = Path::new(path).parent()?.to_path_buf();
    // Only that: a folder of npx's own cache, without what would make it whole.
    let in_npx = dir.parent().and_then(|p| p.file_name()).is_some_and(|n| n == "_npx");
    (in_npx && dir.is_dir() && !dir.join("package.json").exists()).then_some(dir)
}

/// What a missing program needs, said for the programs agents are run by.
fn missing_program(command: &str) -> String {
    let program = command.split_whitespace().find(|w| !w.contains('=')).unwrap_or(command);
    let name = Path::new(program).file_name().and_then(|n| n.to_str()).unwrap_or(program);
    match name {
        "npx" | "node" | "npm" => format!("`{name}` was not found: this agent needs Node.js (nodejs.org)"),
        "uvx" | "uv" => format!("`{name}` was not found: this agent needs uv (docs.astral.sh/uv)"),
        _ => format!("`{name}` was not found: is it installed, and on PATH?"),
    }
}

/// The thread kept from earlier runs, the journal open to go on with, its
/// size, and what the run before had under way when it ended. It is
/// written anew as one snapshot, so it does not grow without end.
fn open_journal(path: Option<&Path>) -> (Thread, Option<std::fs::File>, u64, crate::cut::Cut) {
    let mut cut = crate::cut::Cut::default();
    let Some(path) = path else { return (Thread::default(), None, 0, cut) };
    let mut thread = Thread::default();
    if let Ok(text) = std::fs::read(path) {
        let lines: Vec<&[u8]> = text.split(|&b| b == b'\n').filter(|l| !l.is_empty()).collect();
        let mut unread = 0;
        for (n, line) in lines.iter().enumerate() {
            match wire::parse::<Op>(line) {
                Some(op) => thread.apply(op),
                // The last line cut short by a crash is expected; others are not.
                None if n + 1 < lines.len() || n == 0 => unread += 1,
                None => {}
            }
        }
        // Not read whole (another build's format, a bug): kept aside, not
        // written over by what little was read.
        if unread > 0 {
            let aside = path.with_extension(format!("jsonl.unread-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())));
            if let Ok(mut copy) = private_file(&aside) {
                let _ = copy.write_all(&text);
            }
            thread.entries.push(Entry::Notice { text: format!("Part of the conversation kept here could not be read; it is kept as {}.", aside.display()) });
        }
    }
    // Stale from the run before: nothing is asked or running now.
    if matches!(thread.status, Status::Working | Status::Asking) {
        cut.turn = Some(None);
    }
    thread.status = Status::Starting;
    // What waited still does, for you to say when: its turn is no more.
    let told = std::mem::take(&mut thread.telling);
    thread.queued.splice(0..0, told);
    thread.held = !thread.queued.is_empty();
    thread.going = 0;
    if let Some(mut turn) = thread.turns.last_entry().filter(|t| t.get().ended.is_none()) {
        turn.get_mut().failed = true;
        turn.get_mut().ended = Some(turn.get().started);
    }
    thread.auth.clear();
    for entry in &mut thread.entries {
        if let Entry::Tool(tool) = entry {
            tool.permission = None;
            tool.judging = false;
            if matches!(tool.status.as_str(), "pending" | "in_progress") {
                tool.status = "failed".into();
                cut.calls.push(crate::cut::Run { what: tool.title.clone(), since: None });
            }
        }
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
        // Conversations, command output and all: the user's alone.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let (file, bytes) = write_snapshot(path, &thread).map_or((None, 0), |(f, b)| (Some(f), b));
    (thread, file, bytes, cut)
}

/// The journal as one snapshot, put in place whole: the one before stays
/// until the new one is on disk. The file is left open to append to.
fn write_snapshot(path: &Path, thread: &Thread) -> Option<(std::fs::File, u64)> {
    // As `Op::Reset`, written from the thread as it is: no copy of it.
    #[derive(serde::Serialize)]
    #[serde(tag = "op")]
    enum Snapshot<'a> {
        Reset { thread: &'a Thread },
    }
    let line = wire::line(&Snapshot::Reset { thread });
    let new = crate::fsx::part_beside(path);
    let mut file = private_file(&new).ok()?;
    let written = file.write_all(&line).and_then(|()| file.sync_data()).and_then(|()| std::fs::rename(&new, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
        return None;
    }
    let file = std::fs::OpenOptions::new().append(true).open(path).ok()?;
    Some((file, line.len() as u64))
}

/// An amount an agent tells, and its currency.
pub(crate) fn told_cost(cost: &Value) -> Option<(f64, String)> {
    let amount = cost.get("amount")?.as_f64().filter(|a| a.is_finite() && *a >= 0.0)?;
    Some((amount, cost.get("currency").and_then(Value::as_str).unwrap_or("USD").to_uppercase()))
}

/// Why a turn ended before its work was done, where it did.
fn stopped_short(reason: &str) -> Option<String> {
    Some(match reason {
        "" | "end_turn" | "cancelled" => return None,
        "max_tokens" => "The turn was cut short: the model reached the most tokens it may write or hold. Ask it to go on, or sum the conversation up first (/compact, if it has it).".into(),
        "max_turn_requests" => "The turn was cut short: the agent reached the most requests it makes to its model in one turn. Ask it to go on.".into(),
        "refusal" => "The model refused to go on with this. The agent leaves this prompt out of what it sends next: put it in other words.".into(),
        other => format!("The turn was cut short: {}.", other.replace('_', " ")),
    })
}

fn auth_methods(init: &Value) -> Vec<AuthMethod> {
    init.get("authMethods")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let terminal = match m.get("type").and_then(Value::as_str) {
                Some("terminal") => Some(strings(m.get("args"))),
                _ => m.pointer("/_meta/terminal-auth").map(|t| strings(t.get("args"))),
            };
            Some(AuthMethod {
                id: m.get("id")?.as_str()?.to_string(),
                name: m.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                description: m.get("description").and_then(Value::as_str).map(str::to_string),
                terminal,
            })
        })
        .collect()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect()
}

/// The choices a session offers: its config options, or an older agent's
/// modes and models made into two.
fn config_options(result: &Value) -> Vec<ConfigOption> {
    if let Some(options) = result.get("configOptions").and_then(Value::as_array) {
        return options
            .iter()
            .filter_map(|o| {
                let mut values = Vec::new();
                for v in o.get("options").and_then(Value::as_array).into_iter().flatten() {
                    // Grouped: { group, name, options: [...] }.
                    match v.get("options").and_then(Value::as_array) {
                        Some(group) => values.extend(group.iter().filter_map(option_value)),
                        None => values.extend(option_value(v)),
                    }
                }
                let current = match o.get("currentValue") {
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                    None => return None,
                };
                Some(ConfigOption {
                    id: o.get("id")?.as_str()?.to_string(),
                    name: o.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                    category: o.get("category").and_then(Value::as_str).unwrap_or_default().to_string(),
                    current,
                    values,
                    legacy: None,
                })
            })
            .collect();
    }
    let mut options = Vec::new();
    if let Some(modes) = result.get("modes") {
        options.push(ConfigOption {
            id: "mode".into(),
            name: "Mode".into(),
            category: "mode".into(),
            current: modes.get("currentModeId").and_then(Value::as_str).unwrap_or_default().to_string(),
            values: modes
                .get("availableModes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    Some(OptionValue {
                        value: m.get("id")?.as_str()?.to_string(),
                        name: m.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                        description: m.get("description").and_then(Value::as_str).map(str::to_string),
                    })
                })
                .collect(),
            legacy: Some("mode".into()),
        });
    }
    if let Some(models) = result.get("models") {
        options.push(ConfigOption {
            id: "model".into(),
            name: "Model".into(),
            category: "model".into(),
            current: models.get("currentModelId").and_then(Value::as_str).unwrap_or_default().to_string(),
            values: models
                .get("availableModels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    Some(OptionValue {
                        value: m.get("modelId")?.as_str()?.to_string(),
                        name: m.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                        description: m.get("description").and_then(Value::as_str).map(str::to_string),
                    })
                })
                .collect(),
            legacy: Some("model".into()),
        });
    }
    options
}

fn option_value(v: &Value) -> Option<OptionValue> {
    Some(OptionValue {
        value: match v.get("value")? {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        },
        name: v.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
        description: v.get("description").and_then(Value::as_str).map(str::to_string),
    })
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// What a tool call is about, out of what it was given: the command, what is
/// looked for and where, the file, from the worktree when inside it.
fn about(cwd: &Path, raw: &Value) -> Option<String> {
    let text = |keys: &[&str]| keys.iter().find_map(|k| raw.get(k)).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
    let inside = |path: &str| match Path::new(path).strip_prefix(cwd) {
        Ok(rest) if rest.as_os_str().is_empty() => ".".to_string(),
        Ok(rest) => rest.display().to_string(),
        Err(_) => path.to_string(),
    };
    if let Some(command) = text(&["command", "cmd"]) {
        return Some(command.to_string());
    }
    let path = text(&["filePath", "file_path", "path", "notebook_path", "directory"]).map(inside);
    match (text(&["pattern", "query", "regex", "url"]), path) {
        (Some(what), Some(path)) => Some(format!("{what} in {path}")),
        (Some(what), None) => Some(what.to_string()),
        (None, path) => path,
    }
}

/// A content block as text: what an image or a resource is, by its name.
/// A subagent's session update, a line of its file.
fn child_wrote(file: &Path, update: &Value) {
    use std::io::Write as _;
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(f, "{update}");
    }
}

fn block_text(block: &Value) -> String {
    match block.get("type").and_then(Value::as_str) {
        Some("text") => block.get("text").and_then(Value::as_str).unwrap_or_default().to_string(),
        Some("image") => "[image]".into(),
        Some("resource_link") => block.get("name").or_else(|| block.get("uri")).and_then(Value::as_str).unwrap_or_default().to_string(),
        Some("resource") => block
            .pointer("/resource/text")
            .or_else(|| block.pointer("/resource/uri"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

fn tail(text: &str, keep: usize) -> String {
    if text.len() <= keep {
        return text.to_string();
    }
    let mut from = text.len() - keep;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    format!("…{}", &text[from..])
}

// ------------------------------------------------------------------ entries

/// `ideae --acp-host`: the spec in [`SPEC_ENV`], the window on standard
/// input and output (through the daemon).
pub fn run_process() {
    // The spec: the first line of input (as the daemon starts it), or
    // the variable (tests).
    let mut stdin = std::io::stdin().lock();
    let from_env = std::env::var(SPEC_ENV).ok();
    let spec: Option<HostSpec> = match from_env {
        Some(text) => serde_json::from_str(&text).ok(),
        None => {
            let mut first = String::new();
            let _ = stdin.read_line(&mut first);
            serde_json::from_str(first.trim()).ok()
        }
    };
    let Some(spec) = spec else {
        eprintln!("ideae --acp-host: no spec on its first line or in {SPEC_ENV}");
        std::process::exit(2);
    };
    // SAFETY: before any thread is started.
    unsafe { std::env::remove_var(SPEC_ENV) };
    drop(stdin);
    // A line of its own for the first message, whatever was printed before.
    println!();
    let (tx, rx) = mpsc::channel();
    #[cfg(unix)]
    on_termination(tx.clone());
    let input = tx.clone();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().split(b'\n') {
            let Ok(line) = line else { break };
            if let Some(msg) = wire::parse::<ToHost>(&line) {
                if input.send(Event::Window(msg)).is_err() {
                    return;
                }
            }
        }
        let _ = input.send(Event::WindowGone);
    });
    let out = Box::new(|msg: ToWindow| {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(&wire::line(&msg));
        let _ = stdout.flush();
    });
    Host::new(spec, out).serve(tx, rx);
}

/// Where a signal to end is written, for the thread that tells the host.
#[cfg(unix)]
static ENDING: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// SIGTERM or SIGHUP (the daemon ending the session, or itself) ends the
/// host as a window's Stop does: its agent and their commands with it,
/// which are in groups of their own and would be left running.
#[cfg(unix)]
fn on_termination(tx: mpsc::Sender<Event>) {
    extern "C" fn handler(_: libc::c_int) {
        let fd = ENDING.load(std::sync::atomic::Ordering::Relaxed);
        if fd >= 0 {
            // SAFETY: write is async-signal-safe; one byte to our own pipe.
            unsafe { libc::write(fd, b"x".as_ptr().cast(), 1) };
        }
    }
    let mut fds = [0i32; 2];
    // SAFETY: a pipe of this process, its ends kept for its life.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return;
    }
    ENDING.store(fds[1], std::sync::atomic::Ordering::Relaxed);
    std::thread::spawn(move || {
        let mut byte = [0u8; 1];
        // SAFETY: the read end of the pipe made above.
        if unsafe { libc::read(fds[0], byte.as_mut_ptr().cast(), 1) } == 1 {
            let _ = tx.send(Event::WindowGone);
        }
    });
    // SAFETY: the handler only writes to the pipe.
    unsafe {
        libc::signal(libc::SIGTERM, handler as *const () as libc::sighandler_t);
        libc::signal(libc::SIGHUP, handler as *const () as libc::sighandler_t);
    }
}

/// A host on a thread of this process, for a window with no daemon: what
/// the window sends, and what it hears.
pub fn spawn_in_process(spec: HostSpec) -> (mpsc::Sender<Event>, async_channel::Receiver<ToWindow>) {
    let (tx, rx) = mpsc::channel();
    let (out_tx, out_rx) = async_channel::unbounded();
    let serve_tx = tx.clone();
    std::thread::Builder::new()
        .name("acp-host".into())
        .spawn(move || {
            let out = Box::new(move |msg: ToWindow| {
                let _ = out_tx.send_blocking(msg);
            });
            Host::new(spec, out).serve(serve_tx, rx);
        })
        .expect("a thread for the agent's host");
    (tx, out_rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// npx's cache left half-installed by a start cut short: found from what
    /// npm says, and only that folder.
    #[test]
    fn a_download_cut_short_in_npx_s_cache_is_found() {
        let cache = std::env::temp_dir().join(format!("ideae-npx-{}", std::process::id())).join("_npx");
        let broken = cache.join("51a65f6ed666c7d8");
        std::fs::create_dir_all(broken.join("node_modules")).unwrap();
        let said = format!(
            "npm error code ENOENT\nnpm error syscall open\nnpm error path {p}\nnpm error enoent Could not read package.json: Error: ENOENT: no such file or directory, open '{p}'\n",
            p = broken.join("package.json").display()
        );
        assert_eq!(half_installed_npx(&said), Some(broken.clone()));
        // Whole after all, or another error: left alone.
        std::fs::write(broken.join("package.json"), "{}").unwrap();
        assert_eq!(half_installed_npx(&said), None);
        assert_eq!(half_installed_npx("npm error code E404\nnpm error 404 Not Found"), None);
        let _ = std::fs::remove_dir_all(cache.parent().unwrap());
    }

    /// A journal it cannot read whole is kept aside, never written over.
    #[test]
    fn a_journal_not_read_whole_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("ideae-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let push = |text: &str| String::from_utf8(wire::line(&Op::Push { entry: Entry::User { text: text.into() } })).unwrap();
        std::fs::write(&path, format!("{{\"op\":\"Reset\",\"thread\":{{\"what\":1}},\"broken\n{}{}{{\"op\":\"Push\"", push("one"), push("two"))).unwrap();
        let (thread, _file, _, _) = open_journal(Some(&path));
        assert!(matches!(&thread.entries[..2], [Entry::User { .. }, Entry::User { .. }]), "what could be read: {:?}", thread.entries);
        let aside: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("unread")).collect();
        assert_eq!(aside.len(), 1, "kept aside");
        assert!(std::fs::read_to_string(aside[0].path()).unwrap().contains("broken"));

        // A last line cut short by a crash alone is no reason.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, format!("{}{{\"op\":\"Pu", push("one"))).unwrap();
        let (thread, _file, _, _) = open_journal(Some(&path));
        assert_eq!(thread.entries.len(), 1);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A run that ended mid-turn: its calls under way are told, once, with
    /// the next prompt.
    #[test]
    fn what_a_run_had_under_way_is_told_with_the_next_prompt() {
        let dir = std::env::temp_dir().join(format!("ideae-journal-cut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let line = |op: &Op| String::from_utf8(wire::line(op)).unwrap();
        let tool = |title: &str, status: &str| Entry::Tool(Tool { id: title.into(), title: title.into(), status: status.into(), ..Default::default() });
        let journal = [
            Op::Push { entry: Entry::User { text: "build it".into() } },
            Op::Push { entry: tool("cargo build", "completed") },
            Op::Push { entry: Entry::Tool(Tool { id: "t".into(), title: "cargo test".into(), status: "in_progress".into(), judging: true, ..Default::default() }) },
            Op::Status { status: Status::Working },
        ];
        std::fs::write(&path, journal.iter().map(line).collect::<String>()).unwrap();
        let (thread, _file, _, cut) = open_journal(Some(&path));
        assert_eq!(cut.turn, Some(None));
        assert_eq!(cut.calls.iter().map(|r| r.what.as_str()).collect::<Vec<_>>(), ["cargo test"]);
        assert!(matches!(&thread.entries[2], Entry::Tool(t) if t.status == "failed" && !t.judging));
        assert!(cut.notice(0).unwrap().contains("\"what\":\"cargo test\""));
        // Read again: told already, by the snapshot written.
        let (_, _file, _, cut) = open_journal(Some(&path));
        assert!(cut.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
