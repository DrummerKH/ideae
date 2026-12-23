//! The loop: the model is asked, what it calls is done, it is asked again
//! with the results, until it calls nothing more. Here is the agent's side
//! of ACP too: a thread takes the host's messages, a prompt runs on one of
//! its own, and what it needs of the host (a file, a command, a yes) it
//! asks for and waits.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::api::{self, Ask, Call, CallResult, End, Msg, Picture, Piece, Said, Spec, Wire, Without};
use super::catalogue::Model;
use super::history::{History, Record};
use super::http::{Failure, Kind, Stop};
use super::providers::{self, Link};
use super::{Connection, prompt, tools};
use crate::acp::policy;
use crate::acp::thread::{Location, Tool};
use crate::mcp::{self, Who};

/// ACP's "sign in first".
const AUTH_REQUIRED: i64 = -32000;
/// How the window gives a key: no method the agent runs.
pub const KEY_METHOD: &str = "ideae-key";
/// Requests of one turn: past it something goes round in circles.
const STEPS_MOST: usize = 400;
/// What a model holds when nobody says.
const HOLDS: u64 = 128_000;
/// A longer conversation is slower and dearer with each step, and no better remembered.
const HELD_MOST: u64 = 500_000;
/// Below this little work fits.
const HOLDS_LITTLE: u64 = 24_000;
/// Below this one step's results may take no more than a third of it.
const HOLDS_FEW: u64 = 64_000;
const TRIES: u32 = 7;
/// Times in a row the same call gives the same: then it is told, then stopped.
const SAME_TOLD: usize = 3;
const SAME_MOST: usize = 6;
/// Times a turn is asked to go on when it stopped short of an answer.
const NUDGES: usize = 3;

pub struct Start {
    pub conn: Connection,
    pub cwd: PathBuf,
    /// Where conversations are kept.
    pub dir: PathBuf,
    /// ideae's own tools: whose agent it is, where the window listens.
    pub mcp: Option<(Who, String)>,
}

type Out = Box<dyn Fn(Value) + Send + Sync>;

/// Starts it: what the host sends, it takes from the channel, and ends when
/// that is closed. `out` hears it; `gone` is called when it ends.
pub fn start(start: Start, out: Out, gone: impl FnOnce() + Send + 'static) -> mpsc::Sender<Value> {
    struct Gone<F: FnOnce()>(Option<F>);
    impl<F: FnOnce()> Drop for Gone<F> {
        fn drop(&mut self) {
            if let Some(gone) = self.0.take() {
                gone();
            }
        }
    }
    let (tx, rx) = mpsc::channel::<Value>();
    let gone = Gone(Some(gone));
    std::thread::Builder::new()
        .name("own-agent".into())
        .spawn(move || {
            let _gone = gone;
            let own = Arc::new(Own { start, out, link: Mutex::default(), judge_link: Mutex::default(), models: Mutex::default(), waits: Mutex::default(), next: AtomicU64::new(1), sessions: Mutex::default() });
            for msg in rx {
                own.clone().hear(msg);
            }
            // The host is gone: nothing goes on without it.
            let sessions: Vec<_> = lock(&own.sessions).values().cloned().collect();
            for session in sessions {
                own.cancel(&session);
            }
            // What a turn still writes is on disk before the host goes.
            let until = Instant::now() + Duration::from_secs(1);
            while Instant::now() < until && lock(&own.sessions).values().any(|s| lock(&s.turn).running) {
                std::thread::sleep(Duration::from_millis(10));
            }
        })
        .expect("a thread for the agent");
    tx
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An answer of the host awaited: for which session, and by whom.
type Waits = HashMap<u64, (String, mpsc::Sender<Result<Value, String>>)>;

struct Own {
    start: Start,
    out: Out,
    link: Mutex<Option<Arc<Link>>>,
    /// The same for questions about permissions: one stopped ends its connection.
    judge_link: Mutex<Option<Arc<Link>>>,
    models: Mutex<Option<Arc<Vec<(String, Model)>>>>,
    waits: Mutex<Waits>,
    next: AtomicU64,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
}

struct Session {
    id: String,
    /// Asked about a permission: no tools, nothing kept.
    judge: bool,
    history: Mutex<History>,
    /// The model and how hard it thinks.
    chosen: Mutex<(String, String)>,
    turn: Mutex<Turn>,
    /// By the model that refused it: another takes what one does not.
    without: Mutex<HashMap<String, Without>>,
    /// What each file held when the model last saw it.
    seen: Mutex<HashMap<PathBuf, u64>>,
    /// Folders whose own rules it was told of.
    ruled: Mutex<HashSet<PathBuf>>,
    free: Mutex<Vec<PathBuf>>,
    /// What the model holds here, once its server said.
    holds: Mutex<HashMap<String, u64>>,
}

#[derive(Default)]
struct Turn {
    /// From the prompt taken to its answer sent.
    running: bool,
    stop: Option<Stop>,
    /// Said by you while it works, not yet heard: answered as taken once it
    /// is, or as not taken after the turn's own answer, for the host to send
    /// it as a prompt.
    said: Vec<Told>,
}

#[derive(Clone)]
struct Told {
    /// The request it came in.
    id: Value,
    text: String,
    images: Vec<Picture>,
    /// The host's number of it.
    told: Value,
}

enum Waited {
    Answer(Value),
    Refused(String),
    Late,
    Stopped,
}

struct Rpc {
    code: i64,
    said: String,
}

fn rpc(said: impl Into<String>) -> Rpc {
    Rpc { code: -32603, said: said.into() }
}

impl Own {
    // ------------------------------------------------------------ the host

    fn hear(self: Arc<Self>, msg: Value) {
        let id = msg.get("id").cloned();
        let Some(method) = msg.get("method").and_then(Value::as_str).map(str::to_string) else {
            let waits = id.as_ref().and_then(Value::as_u64).and_then(|id| lock(&self.waits).remove(&id));
            if let Some((_, tx)) = waits {
                let _ = tx.send(match msg.get("error").filter(|e| !e.is_null()) {
                    Some(e) => Err(e.get("message").and_then(Value::as_str).unwrap_or("it failed").to_string()),
                    None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                });
            }
            return;
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let session = params.get("sessionId").and_then(Value::as_str).and_then(|id| lock(&self.sessions).get(id).cloned());
        let Some(id) = id else {
            if let ("session/cancel", Some(session)) = (method.as_str(), session) {
                self.cancel(&session);
            }
            return;
        };
        match (method.as_str(), session) {
            // The network, a command that prints the key: not on this thread, which answers go through.
            ("session/new" | "session/load" | "session/prompt", session) => {
                if let ("session/prompt", Some(session)) = (method.as_str(), &session) {
                    let mut turn = lock(&session.turn);
                    if turn.running {
                        drop(turn);
                        return self.answer(id, Err(rpc("a turn is under way")));
                    }
                    *turn = Turn { running: true, stop: Some(Stop::default()), ..Default::default() };
                }
                let own = self.clone();
                let run = move || {
                    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match (method.as_str(), &session) {
                        ("session/prompt", Some(session)) => own.prompt(session, &params),
                        ("session/prompt", None) => Err(rpc("no such session")),
                        _ => own.open(&method, &params),
                    }));
                    let answer = ran.unwrap_or_else(|_| Err(rpc("ideae's agent failed inside: this is a bug of ideae. Your prompt can be sent again.")));
                    let Some(session) = session.filter(|_| method == "session/prompt") else { return own.answer(id, answer) };
                    // Held over the answer: a prompt that comes on it finds this turn over.
                    let mut turn = lock(&session.turn);
                    let unheard = std::mem::take(&mut *turn).said;
                    own.answer(id, answer);
                    for told in unheard {
                        own.answer(told.id, Ok(json!({ "taken": false })));
                    }
                };
                if let Err(e) = std::thread::Builder::new().name("own-turn".into()).spawn(run) {
                    eprintln!("no thread for ideae's agent: {e}");
                }
            }
            ("initialize", _) => {
                let result = json!({
                    "protocolVersion": 1,
                    "agentInfo": { "name": "ideae", "title": "ideae", "version": env!("CARGO_PKG_VERSION") },
                    "agentCapabilities": {
                        "loadSession": true,
                        "promptCapabilities": { "image": true, "embeddedContext": true },
                        "sessionCapabilities": { "delete": {} },
                        "_meta": { "ideae": { "steer": true } },
                    },
                    "authMethods": [{ "id": KEY_METHOD, "name": "Give a key", "description": format!("The key to {}", providers::name(&self.start.conn.provider)) }],
                });
                self.answer(id, Ok(result));
            }
            ("session/delete", session) => {
                if let Some(session) = session {
                    self.cancel(&session);
                    lock(&self.sessions).remove(&session.id);
                }
                self.answer(id, Ok(Value::Null));
            }
            ("session/set_config_option", Some(session)) => {
                let (option, value) = (word(&params, "configId"), word(&params, "value"));
                {
                    let mut chosen = lock(&session.chosen);
                    match option {
                        "model" => chosen.0 = value.to_string(),
                        "effort" => chosen.1 = if value == "default" { String::new() } else { value.to_string() },
                        _ => {}
                    }
                }
                let options = self.options(&session);
                self.answer(id, Ok(json!({ "configOptions": options })));
            }
            // Said while it works: heard with the next results.
            ("_ideae/steer", Some(session)) => {
                let (text, images) = self.said(&params);
                let mut turn = lock(&session.turn);
                if turn.running {
                    return turn.said.push(Told { id, text, images, told: params.pointer("/_meta/ideae/told").cloned().unwrap_or(Value::Null) });
                }
                self.answer(id, Ok(json!({ "taken": false })));
            }
            ("_ideae/back", Some(session)) => {
                let entry = params.get("entry").and_then(Value::as_u64);
                let busy = lock(&session.turn).running;
                let done = match entry {
                    Some(_) if busy => Err(rpc("a turn is under way")),
                    Some(entry) => lock(&session.history).add(Record::Back { entry }).map(|_| Value::Null).map_err(|e| rpc(e.to_string())),
                    None => Err(rpc("no entry to go back to")),
                };
                lock(&session.seen).clear();
                self.answer(id, done);
            }
            (method, None) if method.starts_with("session/") || method.starts_with("_ideae/") => self.answer(id, Err(rpc("no such session"))),
            (method, _) => self.answer(id, Err(Rpc { code: -32601, said: format!("{method} is not supported") })),
        }
    }

    fn answer(&self, id: Value, result: Result<Value, Rpc>) {
        (self.out)(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": e.code, "message": e.said } }),
        });
    }

    fn update(&self, session: &Session, update: Value) {
        (self.out)(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": session.id, "update": update } }));
    }

    /// A word of ideae's own in the chat.
    fn notice(&self, session: &Session, text: String) {
        if !session.judge {
            self.update(session, json!({ "sessionUpdate": "_ideae_notice", "text": text }));
        }
    }

    fn ask_host(&self, session: &Session, method: &str, mut params: Value, limit: Option<Duration>, stop: &Stop) -> Waited {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        lock(&self.waits).insert(id, (session.id.clone(), tx));
        if stop.stopped() {
            lock(&self.waits).remove(&id);
            return Waited::Stopped;
        }
        params["sessionId"] = json!(session.id);
        (self.out)(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let got = match limit {
            Some(limit) => rx.recv_timeout(limit).map_err(|e| e == mpsc::RecvTimeoutError::Timeout),
            None => rx.recv().map_err(|_| false),
        };
        match got {
            Ok(Ok(v)) => Waited::Answer(v),
            Ok(Err(e)) => Waited::Refused(e),
            Err(true) => {
                lock(&self.waits).remove(&id);
                Waited::Late
            }
            Err(false) => Waited::Stopped,
        }
    }

    /// The turn stopped: what it waits for, given up.
    fn cancel(&self, session: &Session) {
        if let Some(stop) = &lock(&session.turn).stop {
            stop.stop();
        }
        lock(&self.waits).retain(|_, (of, _)| *of != session.id);
    }

    // ------------------------------------------------------------ sessions

    fn link_of(&self, session: &Session) -> Result<Arc<Link>, Rpc> {
        let link = self.link()?;
        if !session.judge {
            return Ok(link);
        }
        Ok(lock(&self.judge_link).get_or_insert_with(|| Arc::new(link.again())).clone())
    }

    fn link(&self) -> Result<Arc<Link>, Rpc> {
        let mut link = lock(&self.link);
        if let Some(link) = &*link {
            return Ok(link.clone());
        }
        let conn = self.start.conn.clone().with_key().map_err(|said| Rpc { code: AUTH_REQUIRED, said })?;
        if conn.key.is_empty() && providers::preset(&conn.provider).is_some_and(|p| !p.keys.is_empty()) {
            return Err(Rpc { code: AUTH_REQUIRED, said: format!("{} needs a key.", providers::name(&conn.provider)) });
        }
        let made = Arc::new(Link::new(&conn).map_err(rpc)?);
        *link = Some(made.clone());
        Ok(made)
    }

    fn open(self: &Arc<Self>, method: &str, params: &Value) -> Result<Value, Rpc> {
        let link = self.link()?;
        let judge = params.pointer("/_meta/ideae/judge").and_then(Value::as_bool) == Some(true);
        let (id, history) = match (method, word(params, "sessionId")) {
            ("session/load", id) if !id.is_empty() => {
                let history = History::open_priced(History::file(&self.start.dir, id), Self::past_price);
                if history.is_empty() {
                    return Err(rpc("its history is not on this machine"));
                }
                (id.to_string(), history)
            }
            _ => {
                static MADE: AtomicU64 = AtomicU64::new(0);
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
                let mark = crate::paths::stable_hash(format!("{now} {} {} {}", std::process::id(), MADE.fetch_add(1, Ordering::Relaxed), self.start.cwd.display()).as_bytes());
                let id = format!("{:x}-{mark:016x}", now / 1_000_000_000);
                let history = if judge { History::scratch() } else { History::open(History::file(&self.start.dir, &id)) };
                (id, history)
            }
        };
        let conn = &self.start.conn;
        let mut chosen = (conn.model.clone(), conn.effort.clone());
        // The host says which: its chat has what was chosen in it last.
        if let (true, Some((_, model, effort))) = (chosen.0.is_empty(), history.state().model.filter(|(provider, ..)| *provider == conn.provider)) {
            chosen = (model.to_string(), effort.to_string());
        }
        if chosen.0.is_empty() {
            chosen.0 = self.listed(&link).map_err(|e| failed(&link, e))?.first().map(|m| m.0.clone()).ok_or_else(|| rpc("no model is chosen, and it lists none"))?;
        }
        let free = prompt::told(&self.start.cwd, None, HOLDS).free;
        let session = Arc::new(Session {
            id: id.clone(),
            judge,
            history: Mutex::new(history),
            chosen: Mutex::new(chosen),
            turn: Mutex::default(),
            without: Mutex::default(),
            seen: Mutex::default(),
            ruled: Mutex::default(),
            free: Mutex::new(free),
            holds: Mutex::default(),
        });
        lock(&self.sessions).insert(id.clone(), session.clone());
        let options = self.options(&session);
        if !judge {
            self.update(&session, json!({ "sessionUpdate": "available_commands_update", "availableCommands": [{ "name": "compact", "description": "Sum the conversation up, to go on with less of it" }] }));
            self.tell_used(&session);
            // The list may take a while, or not come: the chat is there meanwhile.
            if lock(&self.models).is_none() {
                let own = self.clone();
                std::thread::spawn(move || {
                    if own.listed(&link).is_ok() {
                        let options = own.options(&session);
                        own.update(&session, json!({ "sessionUpdate": "config_option_update", "configOptions": options }));
                        own.tell_used(&session);
                    }
                });
            }
        }
        Ok(json!({ "sessionId": id, "configOptions": options }))
    }

    fn listed(&self, link: &Link) -> Result<Arc<Vec<(String, Model)>>, Failure> {
        if let Some(models) = &*lock(&self.models) {
            return Ok(models.clone());
        }
        let stop = Stop::default();
        super::catalogue::refresh(&stop);
        let models = Arc::new(link.models(&stop)?);
        *lock(&self.models) = Some(models.clone());
        Ok(models)
    }

    fn info(&self, model: &str) -> Model {
        let listed = lock(&self.models).as_ref().and_then(|l| l.iter().find(|(id, _)| id == model)).map(|(_, m)| m.clone());
        let info = listed.or_else(|| super::catalogue::get().find(&self.start.conn.provider, model)).unwrap_or_default();
        super::catalogue::now(&self.start.conn.provider, model, info)
    }

    /// An answer kept with no cost (its price was not known then), at the price listed now.
    fn past_price(provider: &str, model: &str) -> Option<Model> {
        super::catalogue::get().find(provider, model).filter(|m| m.price.is_some())
    }

    /// How much of a conversation the model holds here; 0: nobody says.
    fn holds(&self, session: &Session, link: &Link, model: &str, stop: &Stop) -> u64 {
        if link.server.is_none() {
            return self.info(model).context;
        }
        if let Some(holds) = lock(&session.holds).get(model) {
            return *holds;
        }
        // What the server gives it, which may be far less than it could hold.
        let holds = link.holds(model, stop).unwrap_or(self.info(model).context);
        lock(&session.holds).insert(model.to_string(), holds);
        if holds > 0 && holds < HOLDS_LITTLE {
            let how = match link.server {
                Some(providers::Server::Ollama) => " Start Ollama with OLLAMA_CONTEXT_LENGTH=65536, or set the context length in its settings.",
                Some(providers::Server::LmStudio) => " Load it in LM Studio with a longer context.",
                Some(providers::Server::LlamaCpp) => " Start llama-server with a larger -c.",
                _ => "",
            };
            self.notice(session, format!("{model} holds only {holds} tokens as it is run now: too little for work on code.{how}"));
        }
        holds
    }

    /// The same, a usual one where nobody says.
    fn room_of(&self, session: &Session, link: &Link, model: &str, stop: &Stop) -> u64 {
        match self.holds(session, link, model, stop) {
            0 => HOLDS,
            n => n,
        }
    }

    fn options(&self, session: &Session) -> Value {
        let (model, effort) = lock(&session.chosen).clone();
        let link = lock(&self.link).clone();
        let listed = lock(&self.models).clone();
        let mut models: Vec<Value> = listed.iter().flat_map(|l| l.iter()).map(|(id, m)| json!({ "value": id, "name": if m.name.is_empty() { id } else { &m.name }, "description": about(&super::catalogue::now(&self.start.conn.provider, id, m.clone())) })).collect();
        if !listed.is_some_and(|l| l.iter().any(|(id, _)| *id == model)) {
            let info = self.info(&model);
            models.insert(0, json!({ "value": model, "name": if info.name.is_empty() { &model } else { &info.name }, "description": about(&info) }));
        }
        let mut options = vec![json!({ "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": model, "options": models })];
        let efforts = link.map(|l| providers::efforts(&l, &self.info(&model))).unwrap_or_default();
        if !efforts.is_empty() {
            let named = |e: &str| match e {
                providers::OFF => "Off".to_string(),
                e => e.chars().take(1).flat_map(char::to_uppercase).chain(e.chars().skip(1)).collect(),
            };
            let current = if efforts.contains(&effort) { effort } else { "default".into() };
            let values: Vec<Value> = std::iter::once(json!({ "value": "default", "name": "Default" })).chain(efforts.iter().map(|e| json!({ "value": e, "name": named(e) }))).collect();
            options.push(json!({ "id": "effort", "name": "Thinking", "category": "thought_level", "type": "select", "currentValue": current, "options": values }));
        }
        json!(options)
    }

    fn tell_used(&self, session: &Session) {
        let model = lock(&session.chosen).0.clone();
        let size = lock(&session.holds).get(&model).copied().unwrap_or_else(|| self.info(&model).context);
        let history = lock(&session.history);
        let mut update = json!({ "sessionUpdate": "usage_update", "used": history.held().unwrap_or(0) + history.since(), "size": size });
        // One with a part that has no price would tell less than it cost.
        if let Some(cost) = history.cost.filter(|_| history.priced) {
            update["cost"] = json!({ "amount": cost, "currency": "USD" });
        }
        drop(history);
        self.update(session, update);
    }

    // -------------------------------------------------------------- a turn

    /// A prompt's words and pictures; a picture kept beside the conversation.
    fn said(&self, params: &Value) -> (String, Vec<Picture>) {
        use base64::Engine as _;
        let (mut text, mut images) = (String::new(), Vec::new());
        let mut say = |more: &str| {
            if !text.is_empty() && !more.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(more);
        };
        for block in params.get("prompt").and_then(Value::as_array).into_iter().flatten() {
            match word(block, "type") {
                "text" => say(word(block, "text")),
                "resource_link" => say(&format!("[The user points at {}]", word(block, "uri").trim_start_matches("file://"))),
                "resource" => say(&format!("[{}]\n{}", block.pointer("/resource/uri").and_then(Value::as_str).unwrap_or_default(), block.pointer("/resource/text").and_then(Value::as_str).unwrap_or_default())),
                "image" => {
                    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(word(block, "data")) else { continue };
                    let mime = word(block, "mimeType").to_string();
                    images.extend(self.keep(&bytes, &mime));
                }
                _ => {}
            }
        }
        (text, images)
    }

    fn keep(&self, bytes: &[u8], mime: &str) -> Option<Picture> {
        let ext = mime.strip_prefix("image/").filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("png");
        let file = self.start.dir.join(format!("image-{:016x}.{ext}", crate::paths::stable_hash(bytes)));
        if !file.is_file() {
            std::fs::create_dir_all(&self.start.dir).ok()?;
            crate::fsx::write_atomic(&file, bytes).ok()?;
        }
        Some(Picture { mime: mime.into(), path: file.display().to_string() })
    }

    fn prompt(&self, session: &Session, params: &Value) -> Result<Value, Rpc> {
        let link = self.link_of(session)?;
        let stop = lock(&session.turn).stop.clone().unwrap_or_default();
        let (text, images) = self.said(params);
        let entry = entry_of(params);
        let before = lock(&session.history).total;
        let done = if text.trim() == "/compact" || text.starts_with("/compact ") {
            let more = text.trim_start_matches("/compact").trim().to_string();
            if lock(&session.history).state().msgs.is_empty() {
                self.notice(session, "There is nothing to sum up yet.".into());
                Ok("end_turn")
            } else {
                self.sum_up(session, &link, &stop, entry, &more, false).map(|_| "end_turn")
            }
        } else {
            self.begin(session, &link, &stop).and_then(|_| {
                let first = Record::User { text, images, entry };
                lock(&session.history).add(first).map_err(kept)?;
                self.turn(session, &link, &stop, entry)
            })
        };
        let reason = match done {
            Ok(reason) => reason,
            Err(f) if f.kind == Kind::Stopped || stop.stopped() => "cancelled",
            Err(f) => return Err(failed(&link, f)),
        };
        let now = lock(&session.history).total;
        let (input, cached, kept, output) = (now.input - before.input, now.cached - before.cached, now.kept - before.kept, now.output - before.output);
        let mut result = json!({ "stopReason": reason });
        if output + input + cached > 0 {
            result["usage"] = json!({ "inputTokens": input, "outputTokens": output, "cachedReadTokens": cached, "cachedWriteTokens": kept, "totalTokens": input + output + cached + kept });
        }
        Ok(result)
    }

    /// What it is told first and its tools, once; the model, when it is another.
    fn begin(&self, session: &Session, link: &Link, stop: &Stop) -> Result<(), Failure> {
        let model = lock(&session.chosen).0.clone();
        let holds = self.room_of(session, link, &model, stop);
        let mut history = lock(&session.history);
        if !history.records().iter().any(|r| matches!(r, Record::Begin { .. })) {
            history.add(self.first(session, holds)).map_err(kept)?;
        }
        let (model, effort) = lock(&session.chosen).clone();
        let provider = self.start.conn.provider.clone();
        if history.state().model != Some((&provider, &model, &effort)) {
            history.add(Record::Model { provider, model, effort }).map_err(kept)?;
        }
        Ok(())
    }

    fn first(&self, session: &Session, holds: u64) -> Record {
        if session.judge {
            return Record::Begin { system: "You answer one question about a command. You have no tools and need none.".into(), tools: Vec::new() };
        }
        let mut specs = tools::specs();
        let mut about = None;
        if let Some((who, _)) = &self.start.mcp {
            crate::out::ensure_excluded(&who.root);
            about = Some(mcp::instructions(who));
            for tool in mcp::tools_of(who).as_array().into_iter().flatten() {
                specs.push(Spec { name: word(tool, "name").into(), about: word(tool, "description").into(), takes: tool.get("inputSchema").cloned().unwrap_or_else(|| json!({ "type": "object", "properties": {} })) });
            }
        }
        let told = prompt::told(&self.start.cwd, about.as_deref(), holds);
        *lock(&session.free) = told.free;
        Record::Begin { system: told.system, tools: specs }
    }

    fn turn(&self, session: &Session, link: &Link, stop: &Stop, entry: Option<u64>) -> Result<&'static str, Failure> {
        let (mut nudges, mut worked, mut squeezed) = (0, false, false);
        let mut same: (u64, usize) = (0, 0);
        for _ in 0..STEPS_MOST {
            self.heard(session, stop)?;
            let model = lock(&session.chosen).0.clone();
            let holds = self.room_of(session, link, &model, stop);
            let (held, since, foldable) = {
                let history = lock(&session.history);
                (history.held().unwrap_or(0), history.since(), history.foldable())
            };
            // Not for a little: summed up again at every step, it would get nowhere.
            let worth = foldable > full_at(holds) / 4 || foldable > 0 && held + since + 1_000 > holds;
            if !session.judge && held + since > full_at(holds) && !squeezed && worth {
                self.sum_up(session, link, stop, None, "", true)?;
                squeezed = true;
                continue;
            }
            let (said, end) = match self.asked(session, link, stop, holds.saturating_sub(held + since)) {
                Err(f) if f.kind == Kind::TooLong && !squeezed && !session.judge && foldable > 0 => {
                    self.sum_up(session, link, stop, None, "", true)?;
                    squeezed = true;
                    continue;
                }
                other => other?,
            };
            // Room was made; the next time it fills it is made again.
            squeezed = false;
            let calls = said.calls.clone();
            let text = said.text.clone();
            if end == End::Refused {
                lock(&session.history).add(Record::Said(said)).map_err(kept)?;
                self.tell_used(session);
                // What was refused would be refused again with all that follows it.
                if let Some(entry) = entry {
                    lock(&session.history).add(Record::Back { entry }).map_err(kept)?;
                }
                return Ok("refusal");
            }
            lock(&session.history).add(Record::Said(said)).map_err(kept)?;
            self.tell_used(session);
            if calls.is_empty() {
                if session.judge {
                    return Ok("end_turn");
                }
                if let Some(nudge) = nudge(&text, end, worked).filter(|_| nudges < NUDGES) {
                    nudges += 1;
                    lock(&session.history).add(Record::User { text: nudge.into(), images: Vec::new(), entry: None }).map_err(kept)?;
                    continue;
                }
                // Said meanwhile: heard before the turn ends.
                if lock(&session.turn).said.is_empty() {
                    return Ok(if end == End::Length { "max_tokens" } else { "end_turn" });
                }
                continue;
            }
            worked = true;
            let mut results = Vec::new();
            for call in &calls {
                let result = if stop.stopped() {
                    CallResult { id: call.id.clone(), text: "Not done: the user stopped the turn.".into(), failed: true, images: Vec::new() }
                } else if end == End::Length && api::object(&call.args).get("INVALID_JSON").is_some() {
                    CallResult { id: call.id.clone(), text: "Not done: your answer was cut off at the most you may write at once, in the middle of this call. Make it in smaller parts.".into(), failed: true, images: Vec::new() }
                } else {
                    self.run(session, call, stop)
                };
                results.push(result);
            }
            for n in tools::fit(&mut results, if holds < HOLDS_FEW { full_at(holds) / 3 } else { full_at(holds) / 2 }) {
                // Not seen whole: not to be written over from what was left of it.
                if let Some(path) = tools::word(&api::object(&calls[n].args), &["path", "file_path", "filePath", "file"]).filter(|_| calls[n].name == "read") {
                    lock(&session.seen).remove(&tools::path(&self.start.cwd, path));
                }
            }
            let mark = crate::paths::stable_hash(format!("{:?}{:?}", calls.iter().map(|c| (&c.name, &c.args)).collect::<Vec<_>>(), results.iter().map(|r| &r.text).collect::<Vec<_>>()).as_bytes());
            // Waiting for a command is no going round in circles.
            let waits = calls.iter().any(|c| c.name == "shell" && api::object(&c.args).get("terminal").is_some());
            same = if same.0 == mark && !waits { (mark, same.1 + 1) } else { (mark, 1) };
            if same.1 >= SAME_TOLD {
                if let Some(last) = results.last_mut() {
                    last.text.push_str(&format!("\n[You made this same call {} times in a row and it gave the same each time. Do something else, or say what stops you.]", same.1));
                }
            }
            lock(&session.history).add(Record::Results { results }).map_err(kept)?;
            if stop.stopped() {
                return Ok("cancelled");
            }
            if same.1 >= SAME_MOST {
                self.notice(session, format!("Stopped: the model made the same call {} times in a row with the same result. Tell it what to do instead, or choose another model.", same.1));
                return Ok("end_turn");
            }
        }
        Ok("max_turn_requests")
    }

    /// What you said while it worked, into the conversation. The host puts
    /// it in the chat now, where it is heard, and says which entry it is.
    fn heard(&self, session: &Session, stop: &Stop) -> Result<(), Failure> {
        loop {
            let Some(Told { id, text, images, told }) = lock(&session.turn).said.first().cloned() else { return Ok(()) };
            let entry = match self.ask_host(session, "_ideae/heard", json!({ "told": told }), None, stop) {
                Waited::Answer(v) => v.get("entry").and_then(Value::as_u64),
                // Stopped meanwhile: not taken, it is the host's again.
                _ if stop.stopped() => return Err(Failure::new(Kind::Stopped, "stopped")),
                _ => {
                    lock(&session.turn).said.remove(0);
                    self.answer(id, Ok(json!({ "taken": false })));
                    continue;
                }
            };
            lock(&session.turn).said.remove(0);
            self.answer(id, Ok(json!({ "taken": true })));
            lock(&session.history).add(Record::User { text: format!("{MEANWHILE}{text}"), images, entry }).map_err(kept)?;
        }
    }

    /// The model asked for its next answer, again when it fails in passing.
    fn asked(&self, session: &Session, link: &Link, stop: &Stop, room: u64) -> Result<(Said, End), Failure> {
        let (model, effort) = lock(&session.chosen).clone();
        let info = self.info(&model);
        let effort = match session.judge {
            // A short look, not a long thought.
            true => providers::efforts(link, &info).into_iter().find(|e| e != providers::OFF && e != "on").unwrap_or_default(),
            false => providers::effort(link, &info, &effort),
        };
        let (system, specs, msgs) = {
            let history = lock(&session.history);
            let state = history.state();
            (state.system.to_string(), state.tools.to_vec(), state.msgs)
        };
        let ask = Ask { link, model: &model, info: &info, effort: &effort, system: &system, tools: &specs, msgs: &msgs, most: most(link, &info, room), session: &session.id };
        self.answered(session, &ask, stop, true)
    }

    fn answered(&self, session: &Session, ask: &Ask, stop: &Stop, shown: bool) -> Result<(Said, End), Failure> {
        let mut tries = 0;
        loop {
            let mut partial = String::new();
            let mut written = None;
            let mut on = |piece: Piece| {
                let written = written.get_or_insert(0);
                let (kind, text) = match piece {
                    Piece::Text(t) => {
                        partial.push_str(t);
                        ("agent_message_chunk", t)
                    }
                    Piece::Thought(t) => ("agent_thought_chunk", t),
                    Piece::Call(_) => return,
                };
                *written += text.chars().count() as u64;
                if shown && !text.is_empty() {
                    self.update(session, json!({ "sessionUpdate": kind, "content": { "type": "text", "text": text } }));
                }
            };
            let without = lock(&session.without).remove(ask.model).unwrap_or_default();
            let got = api::talk(ask, &without, stop, &mut on);
            lock(&session.without).insert(ask.model.to_string(), without);
            let failure = match got {
                Ok(done) => return Ok(done),
                Err(f) => f,
            };
            let stopped = failure.kind == Kind::Stopped;
            // Cut off once it had begun to answer, it is paid for as well,
            // and what it took is not told: about so much, the conversation
            // before it read from the cache.
            if let Some(written) = written {
                let mut history = lock(&session.history);
                let (cached, input) = (history.held().unwrap_or(0), history.since());
                let used = api::Used { cached, input, output: written / 4 + 1, ..Default::default() }.priced(ask.info);
                // What it had said is kept, as words alone: its calls were not made.
                let text = if stopped && shown { partial.trim_end().to_string() } else { String::new() };
                if stopped && !text.is_empty() {
                    let _ = history.add(Record::Said(Said { text, used, ..Default::default() }));
                } else {
                    let _ = history.add(Record::Spent { used });
                }
            }
            if stopped {
                return Err(failure);
            }
            let left_out = lock(&session.without).entry(ask.model.to_string()).or_default().learn(&failure);
            if let Some(what) = left_out {
                if what == "images" && shown {
                    self.notice(session, format!("{} takes no pictures: it is told there was one, not shown it.", ask.model));
                }
                continue;
            }
            tries += 1;
            if !failure.passes() || tries >= TRIES {
                return Err(failure);
            }
            let pause = failure.after.unwrap_or_else(|| Duration::from_secs(1 << tries.min(6)));
            // An hour's wait is not one to sit through.
            if pause > Duration::from_secs(120) {
                return Err(failure);
            }
            if shown && (tries >= 3 || !partial.is_empty() || pause > Duration::from_secs(15)) {
                self.notice(session, format!("{}. Asked again in {} s ({tries} of {}).", failure.said.trim_end_matches('.'), pause.as_secs().max(1), TRIES - 1));
            }
            if !stop.pause(pause) {
                return Err(Failure::new(Kind::Stopped, "stopped"));
            }
        }
    }

    // ------------------------------------------------------------ summing up

    fn sum_up(&self, session: &Session, link: &Link, stop: &Stop, entry: Option<u64>, more: &str, midway: bool) -> Result<(), Failure> {
        self.notice(session, "Summing the conversation up…".into());
        let (model, effort) = lock(&session.chosen).clone();
        let info = self.info(&model);
        let effort = providers::effort(link, &info, &effort);
        let holds = self.room_of(session, link, &model, stop);
        // A prompt not yet answered, results it has not seen: no part of what
        // was, they stay whole, after the summary.
        let (system, specs, mut msgs, held, pending) = {
            let history = lock(&session.history);
            let state = history.state();
            let mut pending = if midway { history.unused() } else { Vec::new() };
            let mut msgs = state.msgs;
            msgs.truncate(msgs.len() - pending.len());
            for record in &mut pending {
                if let (Record::Said(said), Wire::Messages) = (record, link.wire) {
                    // Its thought is sealed to the words before it, which go.
                    (said.by, said.raw) = (String::new(), Value::Null);
                }
            }
            (state.system.to_string(), state.tools.to_vec(), msgs, history.held().unwrap_or(0) + history.since(), pending)
        };
        let users: Vec<String> = msgs.iter().filter_map(|m| if let Msg::User { text, .. } = m { Some(text.clone()) } else { None }).collect();
        let mut wanted = SUM_UP.to_string();
        if !more.is_empty() {
            wanted.push_str(&format!("\n\nThe user asks of the summary: {more}"));
        }
        let whole = msgs.clone();
        msgs.push(Msg::User { text: wanted.clone(), images: Vec::new() });
        // First with all of it, which the model has in its cache; then, if that
        // does not fit or it goes on working instead, with the words alone.
        let room = holds.saturating_sub(held);
        let first = if room > 4_000 {
            let ask = Ask { link, model: &model, info: &info, effort: &effort, system: &system, tools: &specs, msgs: &msgs, most: most(link, &info, room), session: &session.id };
            self.answered(session, &ask, stop, false)
        } else {
            Err(Failure::new(Kind::TooLong, "it does not fit"))
        };
        let mut spent = api::Used::default();
        let said = match first {
            Ok((said, _)) if said.text.trim().chars().count() > 80 => said,
            Err(f) if !matches!(f.kind, Kind::TooLong | Kind::Bad) => return Err(f),
            other => {
                spent = other.map(|(s, _)| s.used).unwrap_or_default();
                let text = format!("{}\n\n{wanted}", transcript(&whole, holds / 2));
                let msgs = [Msg::User { text, images: Vec::new() }];
                let ask = Ask { link, model: &model, info: &info, effort: &effort, system: "You sum up a coding agent's work for the agent that goes on with it.", tools: &[], msgs: &msgs, most: most(link, &info, holds / 2), session: "" };
                self.answered(session, &ask, stop, false)?.0
            }
        };
        if said.text.trim().is_empty() {
            return Err(Failure::new(Kind::Bad, "the model gave no summary of the conversation: choose another model, or start a new chat"));
        }
        let mut text = said.text.trim().to_string();
        let last = last_words(&users, (holds / 10).min(12_000));
        if !last.is_empty() {
            text.push_str(&format!("\n\nThe user's last words, as written, oldest first:\n\n{last}"));
        }
        if midway && !matches!(pending.last(), Some(Record::User { .. })) {
            text.push_str("\n\nYou were in the middle of the work: go on from where the summary ends, without asking whether to.");
        }
        let used = api::Used {
            input: said.used.input + spent.input,
            cached: said.used.cached + spent.cached,
            kept: said.used.kept + spent.kept,
            output: said.used.output + spent.output,
            cost: match (said.used.cost, spent.cost) {
                (None, None) => None,
                (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
            },
        };
        let first = self.first(session, holds);
        let now = {
            let mut history = lock(&session.history);
            history.add(Record::Summary { text, used, entry }).map_err(kept)?;
            // The rules and the tools as they are now: its cache begins anew anyway.
            history.add(first).map_err(kept)?;
            for prompt in pending {
                history.add(prompt).map_err(kept)?;
            }
            history.since()
        };
        lock(&session.seen).clear();
        self.notice(session, format!("The conversation was summed up: about {} tokens before, {} now.", thousands(held), thousands(now)));
        self.tell_used(session);
        Ok(())
    }

    // --------------------------------------------------------------- calls

    fn run(&self, session: &Session, call: &Call, stop: &Stop) -> CallResult {
        let args = api::object(&call.args);
        // Its own ids may come again in another turn; the chat's do not.
        let id = format!("own-{}", self.next.fetch_add(1, Ordering::Relaxed));
        let id = format!("{id}-{:08x}", crate::paths::stable_hash(format!("{}{}", session.id, call.id).as_bytes()) as u32);
        let at = At { own: self, session, stop, id };
        let done = if let Some(written) = args.get("INVALID_JSON").and_then(Value::as_str) {
            Err(format!("The call was not made: its arguments are not a JSON object. {}", serde_json::from_str::<Value>(written).err().map(|e| e.to_string()).unwrap_or_default()))
        } else {
            match call.name.as_str() {
                "read" => at.read(&args),
                "edit" => at.edit(&args),
                "write" => at.write(&args),
                "shell" => at.shell(&args),
                name => at.tool(name, args),
            }
        };
        match done {
            Ok((text, images)) => CallResult { id: call.id.clone(), text, failed: false, images },
            Err(text) => CallResult { id: call.id.clone(), text, failed: true, images: Vec::new() },
        }
    }
}

const SUM_UP: &str = "The conversation is about to be replaced by your summary of it, and you will go on from that alone. Write the summary now, as text; call no tools. Leave out nothing you need to go on, and nothing you do not:
1. What the user asked for, and every wish and limit they stated since.
2. What was done: files made or changed, and what in them; commands that matter and how they ended.
3. What was found out that would take time to find again: where things are (paths, names, lines), how they work, what did not work and why.
4. What is left, in order, and what you were doing at this moment.
Write it in the user's language.";

/// Before what you say in the midst of a turn.
const MEANWHILE: &str = "[The user says this while you work; take it into account and go on.]\n\n";

/// The chat's entry a prompt is of.
fn entry_of(params: &Value) -> Option<u64> {
    params.pointer("/_meta/ideae/entry").and_then(Value::as_u64)
}

fn word<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn kept(e: std::io::Error) -> Failure {
    Failure::new(Kind::Bad, format!("the conversation could not be written to disk: {e}"))
}

/// A failure as it is told in the chat.
fn failed(link: &Link, f: Failure) -> Rpc {
    let name = providers::name(&link.provider);
    let keys = providers::preset(&link.provider).map(|p| p.keys).filter(|k| !k.is_empty());
    let said = match f.kind {
        Kind::Key => format!("{name} refused the key: {}", f.said),
        Kind::Money => format!("{name} has nothing left to pay with: {}{}", f.said, keys.map(|k| format!(". Its account: {k}")).unwrap_or_default()),
        Kind::TooLong => format!("The conversation does not fit into the model, even summed up: {}", f.said),
        Kind::Network if link.server.is_some() => format!("{name} does not answer at {}: is it running? ({})", link.base, f.said),
        _ => format!("{name}: {}", f.said),
    };
    Rpc { code: if f.kind == Kind::Key { AUTH_REQUIRED } else { -32603 }, said }
}

fn full_at(holds: u64) -> u64 {
    (holds - (holds / 8).min(40_000)).min(HELD_MOST)
}

/// The most the model is let write at once.
fn most(link: &Link, info: &Model, room: u64) -> u64 {
    let most = if link.provider == "anthropic" { 64_000 } else { 32_000 };
    let can = if info.output == 0 { most } else { info.output };
    can.min(most).min(room.saturating_sub(room / 16)).max(1_024)
}

fn thousands(n: u64) -> String {
    if n < 1000 { n.to_string() } else { format!("{}k", (n + 500) / 1000) }
}

fn about(model: &Model) -> String {
    let holds = match model.context {
        0 => String::new(),
        n if n >= 1_000_000 => format!("{}M", n / 1_000_000),
        n => thousands(n),
    };
    let price = model.price.map(|[input, output, ..]| if input + output == 0.0 { "free".into() } else { format!("${} in, ${} out per 1M", round(input), round(output)) }).unwrap_or_default();
    [holds, price].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn round(price: f64) -> String {
    let text = format!("{price:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// What to say to a model that stopped short: it said nothing, wrote a call
/// as text, or said what it would do and did not. None: its answer stands.
fn nudge(text: &str, end: End, worked: bool) -> Option<&'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Some(if end == End::Length {
            "[ideae] You thought up to the most you may write and gave no answer. Think less and go on: call a tool, or answer."
        } else {
            "[ideae] Your answer was empty. Go on with the work by calling a tool, or say what came of it."
        });
    }
    if end == End::Length {
        return None;
    }
    if ["<tool_call", "<|tool_call", "<function=", "<invoke ", "<｜DSML｜", "<|python_tag|>"].iter().any(|m| text.contains(m)) {
        return Some("[ideae] You wrote a tool call as text: it was not made. Make it as a call.");
    }
    let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default().trim();
    let low = last.to_lowercase();
    let short = last.chars().count() < 400;
    let begins = ["let me ", "let's ", "i'll ", "i will ", "now i'll", "now i will", "now let me", "now let's", "next, i'll", "next i'll", "i'm going to ", "сейчас ", "теперь ", "давайте ", "давай ", "далее я", "приступаю", "начну "];
    let words = ["let me know", "сейчас всё", "сейчас все", "теперь всё", "теперь все"];
    let sentence = low.rsplit(['.', '!']).find(|s| !s.trim().is_empty()).unwrap_or(&low).trim().to_string();
    let promises = short && !low.contains('?') && begins.iter().any(|b| sentence.starts_with(b)) && !words.iter().any(|w| sentence.starts_with(w)) && (low.ends_with(':') || low.ends_with('…') || low.ends_with("...") || worked);
    (promises || (short && low.ends_with(':') && worked)).then_some("[ideae] You said what you would do and called no tool, which ends your turn. If it is still to be done, do it now; if all is done, say so in a line.")
}

/// The conversation as text, its results cut, within about `most` tokens:
/// its start and its end when it is longer.
fn transcript(msgs: &[Msg], most: u64) -> String {
    let cut = |t: &str, n: usize| crate::text::ellipsized(t, n).into_owned();
    let parts: Vec<String> = msgs
        .iter()
        .map(|m| match m {
            Msg::User { text, .. } => format!("USER: {}", cut(text, 8_000)),
            Msg::Said(said) => {
                let calls: String = said.calls.iter().map(|c| format!("\nCALLED {} {}", c.name, cut(&c.args, 1_500))).collect();
                format!("AGENT: {}{calls}", cut(&said.text, 6_000))
            }
            Msg::Results(results) => results.iter().map(|r| format!("RESULT: {}", cut(&r.text, 1_500))).collect::<Vec<_>>().join("\n"),
        })
        .collect();
    let size = |p: &String| super::history::tokens(p);
    let (mut head, mut tail, mut left) = (0, parts.len(), most);
    // A third of it for how it began.
    while head < tail && size(&parts[head]) < left.saturating_sub(most * 2 / 3) {
        left -= size(&parts[head]);
        head += 1;
    }
    while tail > head && size(&parts[tail - 1]) < left {
        left -= size(&parts[tail - 1]);
        tail -= 1;
    }
    let gap = if tail > head { format!("[{} messages left out here]\n\n", tail - head) } else { String::new() };
    format!("The work so far:\n\n{}\n\n{gap}{}", parts[..head].join("\n\n"), parts[tail..].join("\n\n"))
}

/// The user's last prompts, within about `most` tokens, their own marks left out.
fn last_words(users: &[String], most: u64) -> String {
    let mut left = most;
    let mut out: Vec<&str> = Vec::new();
    for text in users.iter().rev().filter(|t| !t.starts_with("[ideae]") && !t.starts_with("This conversation went on from")) {
        let size = super::history::tokens(text);
        if size > left {
            break;
        }
        left -= size;
        out.push(text);
    }
    out.reverse();
    out.iter().map(|t| format!("> {}", t.trim().replace('\n', "\n> "))).collect::<Vec<_>>().join("\n\n")
}

// ------------------------------------------------------------------- tools

type Done = Result<(String, Vec<Picture>), String>;

const STOPPED: &str = "Not done: the user stopped the turn.";

/// One call under way, as the chat shows it.
struct At<'a> {
    own: &'a Own,
    session: &'a Session,
    stop: &'a Stop,
    id: String,
}

impl At<'_> {
    fn begun(&self, title: &str, kind: &str, raw: &Value, more: Value) -> Value {
        let mut call = json!({ "toolCallId": self.id, "title": title, "kind": kind, "status": "pending", "rawInput": raw });
        for (key, value) in more.as_object().into_iter().flatten() {
            call[key] = value.clone();
        }
        let mut update = call.clone();
        update["sessionUpdate"] = json!("tool_call");
        self.own.update(self.session, update);
        call
    }

    fn now(&self, status: &str, more: Value) {
        let mut update = json!({ "sessionUpdate": "tool_call_update", "toolCallId": self.id, "status": status });
        for (key, value) in more.as_object().into_iter().flatten() {
            update[key] = value.clone();
        }
        self.own.update(self.session, update);
    }

    /// Ended as `done` says, shown so.
    fn end(&self, done: Done, shown: Option<String>) -> Done {
        let (status, text) = match &done {
            Ok((text, _)) => ("completed", shown.unwrap_or_else(|| text.clone())),
            Err(why) => ("failed", why.clone()),
        };
        let content = if text.is_empty() { json!([]) } else { json!([{ "type": "content", "content": { "type": "text", "text": text } }]) };
        self.now(status, json!({ "content": content }));
        done
    }

    fn host(&self, method: &str, params: Value) -> Result<Value, String> {
        match self.own.ask_host(self.session, method, params, None, self.stop) {
            Waited::Answer(v) => Ok(v),
            Waited::Refused(e) => Err(e),
            Waited::Late | Waited::Stopped => Err(STOPPED.into()),
        }
    }

    /// Whether it may: the host answers by its rules, its judge, or you.
    fn allowed(&self, call: &Value) -> Result<(), String> {
        let options = json!([
            { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
            { "optionId": "no", "name": "Decline", "kind": "reject_once" },
        ]);
        let answer = self.host("session/request_permission", json!({ "toolCall": call, "options": options }))?;
        match answer.pointer("/outcome/optionId").and_then(Value::as_str) {
            Some("yes") => Ok(()),
            _ if self.stop.stopped() => Err(STOPPED.into()),
            _ if answer.pointer("/_meta/ideae/unanswered").is_some_and(Value::is_string) => Err(answer["_meta"]["ideae"]["unanswered"].as_str().unwrap_or_default().to_string()),
            _ => Err("The user declined this. Do not try it another way: go on without it, or say why it is needed and ask.".into()),
        }
    }

    fn path(&self, args: &Value) -> Result<PathBuf, String> {
        match tools::word(args, &["path", "file_path", "filePath", "file"]) {
            Some(p) if !p.trim().is_empty() => Ok(tools::path(&self.own.start.cwd, p)),
            _ => Err("path is missing: which file?".into()),
        }
    }

    fn shown(&self, path: &Path) -> String {
        path.strip_prefix(&self.own.start.cwd).ok().filter(|p| !p.as_os_str().is_empty()).unwrap_or(path).display().to_string()
    }

    /// Whether reading `path` is a matter of course: in the worktree and no
    /// file of keys, a skill listed, what the agent itself kept.
    fn free(&self, path: &Path, call: &Value) -> bool {
        let tool = Tool { kind: "read".into(), locations: vec![Location { path: path.display().to_string(), line: None }], ..Default::default() };
        policy::decide(&self.own.start.cwd, &tool, call).is_some() || policy::holds(&self.own.start.dir, path) || policy::must_ask(&self.own.start.cwd, &tool, call).is_none() && lock(&self.session.free).iter().any(|dir| policy::holds(dir, path))
    }

    fn text_of(&self, path: &Path) -> Result<String, String> {
        const MOST: u64 = 20 << 20;
        match std::fs::metadata(path) {
            Ok(meta) if meta.len() > MOST => return Err(format!("{} is {} MB: too large to read whole. Look at a part of it with the shell.", self.shown(path), meta.len() >> 20)),
            // Not on disk: a folder that is not there, a name mistaken.
            Err(e) => return Err(format!("{}: {e}{}", self.shown(path), alike(path).map(|p| format!(". There is {}", self.shown(&p))).unwrap_or_default())),
            Ok(_) => {}
        }
        // The host knows what is typed in the editor and not saved yet.
        let got = self.host("fs/read_text_file", json!({ "path": path }))?;
        Ok(word(&got, "content").to_string())
    }

    fn saw(&self, path: &Path, text: &str) {
        lock(&self.session.seen).insert(path.to_path_buf(), crate::paths::stable_hash(text.as_bytes()));
    }

    fn read(&self, args: &Value) -> Done {
        let path = self.path(args)?;
        let line = tools::number(args, "offset");
        let mut location = json!({ "path": path });
        if let Some(line) = line {
            location["line"] = json!(line);
        }
        let call = self.begun(&format!("Read {}", self.shown(&path)), "read", args, json!({ "locations": [location] }));
        if !self.free(&path, &call) {
            if let Err(why) = self.allowed(&call) {
                return self.end(Err(why), None);
            }
        }
        if path.is_dir() {
            return self.end(Ok((tools::listed(&path), Vec::new())), None);
        }
        if let Some(mime) = tools::picture(&path) {
            let done = match std::fs::read(&path) {
                Ok(bytes) if bytes.len() as u64 > tools::PICTURE_MOST => Err("The picture is over 5 MB: make a smaller copy of it with the shell.".into()),
                Ok(bytes) => self.own.keep(&bytes, mime).map(|p| ("The picture:".to_string(), vec![p])).ok_or_else(|| "It could not be kept.".to_string()),
                Err(e) => Err(format!("{}: {e}", self.shown(&path))),
            };
            return self.end(done, Some(String::new()));
        }
        let done = self.text_of(&path).map(|text| {
            self.saw(&path, &text);
            let mut out = tools::shown(&text, line, tools::number(args, "limit"));
            if let Some(rules) = self.rules(&path) {
                out.push_str(&format!("[This folder has rules of its own: read {} before you change anything here.]\n", self.shown(&rules)));
            }
            (out, Vec::new())
        });
        let lines = done.as_ref().map_or(0, |(t, _)| t.lines().count());
        self.end(done, Some(format!("{lines} lines")))
    }

    /// Rules of a folder below the worktree's own, told once.
    fn rules(&self, path: &Path) -> Option<PathBuf> {
        let cwd = &self.own.start.cwd;
        let doc = path.ancestors().skip(1).take_while(|d| *d != cwd && d.starts_with(cwd)).find_map(|d| prompt::doc_in(cwd, d)).filter(|d| d != path)?;
        lock(&self.session.ruled).insert(doc.clone()).then_some(doc)
    }

    /// Writes the file once it is allowed, and says what changed.
    fn put(&self, path: &Path, before: Option<&str>, after: &str, args: &Value, note: &str) -> Done {
        let (old, new, line) = tools::changed(before.unwrap_or_default(), after);
        let diff = json!({ "type": "diff", "path": path, "oldText": before.map(|_| old), "newText": if before.is_some() { new } else { after.to_string() } });
        let verb = if before.is_some() { "Edit" } else { "Write" };
        let call = self.begun(&format!("{verb} {}", self.shown(path)), "edit", args, json!({ "locations": [{ "path": path, "line": line }], "content": [diff] }));
        let written = self.allowed(&call).and_then(|_| {
            // It may have waited for you a long time: what is there now is what counts.
            match before {
                Some(before) if self.text_of(path).as_deref() != Ok(before) => return Err(format!("{} changed while you waited to be allowed: read it again.", self.shown(path))),
                None if path.exists() => return Err(format!("{} was made while you waited to be allowed: read it first.", self.shown(path))),
                _ => {}
            }
            self.host("fs/write_text_file", json!({ "path": path, "content": after }))
        });
        match written {
            Ok(_) => {
                self.saw(path, after);
                self.now("completed", json!({}));
                Ok((format!("Done: {}, line {line}.{note}", self.shown(path)), Vec::new()))
            }
            Err(why) => self.end(Err(why), None),
        }
    }

    /// An edit that was not made, shown as one all the same.
    fn unmade(&self, path: &Path, args: &Value, why: String) -> Done {
        self.begun(&format!("Edit {}", self.shown(path)), "edit", &json!({ "path": args.get("path") }), json!({ "locations": [{ "path": path }] }));
        self.end(Err(why), None)
    }

    fn edit(&self, args: &Value) -> Done {
        let path = self.path(args)?;
        let old = tools::word(args, &["old_text", "old_string", "oldText", "oldString"]);
        let new = tools::word(args, &["new_text", "new_string", "newText", "newString"]);
        let (Some(old), Some(new)) = (old, new) else { return self.unmade(&path, args, "old_text and new_text are both needed.".into()) };
        // What is in a file of keys is not told by a miss either.
        let look = json!({ "toolCallId": self.id, "kind": "read", "rawInput": { "path": path } });
        if !self.free(&path, &look) {
            let call = self.begun(&format!("Edit {}", self.shown(&path)), "edit", args, json!({ "locations": [{ "path": path }], "content": [{ "type": "diff", "path": path, "oldText": old, "newText": new }] }));
            if let Err(why) = self.allowed(&call) {
                return self.end(Err(why), None);
            }
            let done = self.text_of(&path).and_then(|before| {
                let edited = tools::edit(&before, old, new, tools::yes(args, "replace_all"))?;
                self.host("fs/write_text_file", json!({ "path": path, "content": edited.text }))?;
                self.saw(&path, &edited.text);
                Ok((format!("Done: {}, line {}.", self.shown(&path), edited.line), Vec::new()))
            });
            return self.end(done, Some(String::new()));
        }
        let before = match self.text_of(&path) {
            Ok(text) => text,
            Err(why) => return self.unmade(&path, args, why),
        };
        match tools::edit(&before, old, new, tools::yes(args, "replace_all")) {
            Ok(edited) => {
                let mut note = String::new();
                if edited.places > 1 {
                    note.push_str(&format!(" {} places.", edited.places));
                }
                if let Some(more) = edited.note {
                    note.push_str(&format!(" ({more}.)"));
                }
                self.put(&path, Some(&before), &edited.text, args, &note)
            }
            Err(why) => self.unmade(&path, args, why),
        }
    }

    fn write(&self, args: &Value) -> Done {
        let path = self.path(args)?;
        let Some(content) = tools::word(args, &["content", "text", "contents"]) else { return self.unmade(&path, args, "content is missing.".into()) };
        // A link that leads nowhere yet is written through as well.
        if !path.exists() {
            return self.put(&path, None, content, args, "");
        }
        let look = json!({ "toolCallId": self.id, "kind": "read", "rawInput": { "path": path } });
        if !self.free(&path, &look) {
            // Asked about before it is looked into.
            let call = self.begun(&format!("Write {}", self.shown(&path)), "edit", args, json!({ "locations": [{ "path": path }], "content": [{ "type": "diff", "path": path, "oldText": null, "newText": content }] }));
            if let Err(why) = self.allowed(&call) {
                return self.end(Err(why), None);
            }
            let done = self.text_of(&path).and_then(|before| {
                self.may_replace(&path, &before, content)?;
                self.host("fs/write_text_file", json!({ "path": path, "content": content }))?;
                self.saw(&path, content);
                Ok((format!("Done: {}.", self.shown(&path)), Vec::new()))
            });
            return self.end(done, Some(String::new()));
        }
        let before = match self.text_of(&path).and_then(|before| self.may_replace(&path, &before, content).map(|_| before)) {
            Ok(text) => text,
            Err(why) => return self.unmade(&path, args, why),
        };
        self.put(&path, Some(&before), content, args, "")
    }

    /// Written over unseen, what somebody put there would be lost.
    fn may_replace(&self, path: &Path, before: &str, content: &str) -> Result<(), String> {
        if before == content {
            return Err("The file holds this text already: nothing to write.".into());
        }
        match lock(&self.session.seen).get(path).copied() {
            Some(seen) if seen == crate::paths::stable_hash(before.as_bytes()) => Ok(()),
            Some(_) => Err("The file changed since you read it: read it again first.".into()),
            None => Err("The file is there and you have not read it: read it first, or use edit.".into()),
        }
    }

    fn shell(&self, args: &Value) -> Done {
        const FIRST: Duration = Duration::from_secs(3);
        let limit = Duration::from_secs(tools::number(args, "timeout_seconds").or_else(|| tools::number(args, "timeout")).unwrap_or(120).clamp(1, 1800));
        if let Some(terminal) = tools::word(args, &["terminal"]).filter(|t| !t.is_empty()) {
            let stop = tools::yes(args, "stop");
            self.begun(&format!("{} {terminal}", if stop { "Stop" } else { "Wait for" }), "other", args, json!({ "content": [{ "type": "terminal", "terminalId": terminal }] }));
            if stop {
                let _ = self.host("terminal/kill", json!({ "terminalId": terminal }));
            }
            return self.waited(terminal, if stop { Duration::from_secs(10) } else { limit }, false);
        }
        let Some(command) = tools::word(args, &["command", "cmd"]).filter(|c| !c.trim().is_empty()) else { return Err("command is missing.".into()) };
        let dir = tools::word(args, &["workdir", "cwd"]).filter(|d| !d.trim().is_empty()).map_or_else(|| self.own.start.cwd.clone(), |d| tools::path(&self.own.start.cwd, d));
        // What is judged is what is run: the model's other names for them go.
        let mut raw = args.clone();
        if let Some(raw) = raw.as_object_mut() {
            raw.retain(|name, _| !matches!(name.as_str(), "cmd" | "cwd"));
            raw.insert("command".into(), json!(command));
            raw.insert("workdir".into(), json!(dir));
            raw.insert("shell".into(), json!(if cfg!(windows) { "cmd" } else { "sh" }));
        }
        let call = self.begun(command.lines().next().unwrap_or(command), "execute", &raw, json!({}));
        if let Err(why) = self.allowed(&call) {
            return self.end(Err(why), None);
        }
        if !dir.is_dir() {
            return self.end(Err(format!("{} is not a folder.", dir.display())), None);
        }
        let (program, flag) = if cfg!(windows) { ("cmd", "/C") } else { (prompt::shell(), "-c") };
        let made = self.host("terminal/create", json!({ "command": program, "args": [flag, command], "cwd": dir, "outputByteLimit": 4 << 20, "env": [{ "name": "GIT_PAGER", "value": "cat" }, { "name": "PAGER", "value": "cat" }, { "name": "GIT_EDITOR", "value": "true" }] }));
        let terminal = match made {
            Ok(v) => word(&v, "terminalId").to_string(),
            Err(why) => return self.end(Err(why), None),
        };
        self.now("in_progress", json!({ "content": [{ "type": "terminal", "terminalId": terminal }] }));
        let background = tools::yes(args, "background");
        self.waited(&terminal, if background { FIRST } else { limit }, background)
    }

    /// A command's end, or what it printed until `limit`.
    fn waited(&self, terminal: &str, limit: Duration, background: bool) -> Done {
        let since = Instant::now();
        let params = json!({ "terminalId": terminal });
        let ended = self.own.ask_host(self.session, "terminal/wait_for_exit", params.clone(), Some(limit), self.stop);
        if let Waited::Refused(why) = &ended {
            return self.end(Err(format!("{terminal}: {why}")), None);
        }
        if matches!(ended, Waited::Stopped) {
            // Told past the stop: what it began is ended.
            let after = Stop::default();
            self.own.ask_host(self.session, "terminal/kill", params, Some(Duration::from_secs(2)), &after);
            self.now("failed", json!({}));
            return Err("Stopped by the user while it ran.".into());
        }
        let got = self.host("terminal/output", params.clone())?;
        let text = word(&got, "output");
        let clean = plain(text);
        let whole = (clean.chars().count() > 30_000).then(|| {
            let file = self.own.start.dir.join(format!("out-{}.txt", self.id));
            std::fs::create_dir_all(&self.own.start.dir).and_then(|_| crate::fsx::write_atomic(&file, clean.as_bytes())).ok().map(|_| file)
        });
        let mut out = tools::output(clean.trim_end(), whole.flatten().as_deref());
        if got.get("truncated").and_then(Value::as_bool) == Some(true) {
            out.insert_str(0, "[its beginning was too long to be kept]\n");
        }
        let exit = got.get("exitStatus").filter(|e| !e.is_null());
        let code = exit.and_then(|e| e.get("exitCode")).and_then(Value::as_i64);
        if exit.is_some() {
            let _ = self.host("terminal/release", params);
        }
        let ending = match (exit, code) {
            (Some(_), Some(0)) if out.is_empty() => "[done, no output]".into(),
            (Some(_), Some(0)) => String::new(),
            (Some(_), Some(code)) => format!("[exit code {code}]"),
            (Some(e), None) => format!("[ended by {}]", e.get("signal").and_then(Value::as_str).unwrap_or("a signal")),
            (None, _) if background => format!("[it runs on in the background as terminal {terminal}]"),
            (None, _) => format!("[still running after {} s, as terminal {terminal}: wait for more, or stop it]", since.elapsed().as_secs().max(1)),
        };
        if !ending.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&ending);
        }
        // The card shows the terminal itself.
        self.now(if exit.is_none() || code == Some(0) { "completed" } else { "failed" }, json!({}));
        Ok((out, Vec::new()))
    }

    /// One of ideae's own tools, asked of the window.
    fn tool(&self, name: &str, args: Value) -> Done {
        let known = {
            let history = lock(&self.session.history);
            history.state().tools.iter().any(|t| t.name == name)
        };
        let Some((who, address)) = self.own.start.mcp.as_ref().filter(|_| known) else { return Err(format!("There is no tool {name}.")) };
        if name == "update_plan" {
            // The chat's own plan, which ideae follows: no window need be open.
            let steps = args.get("plan").and_then(Value::as_array).cloned().unwrap_or_default();
            let entries: Vec<Value> = steps.iter().map(|s| json!({ "content": word(s, "step"), "status": word(s, "status"), "priority": "medium" })).collect();
            self.own.update(self.session, json!({ "sessionUpdate": "plan", "entries": entries }));
            return Ok((format!("The plan is shown: {} of {} steps done.", steps.iter().filter(|s| word(s, "status") == "completed").count(), steps.len()), Vec::new()));
        }
        let kind = match name {
            "definition" | "references" | "hover" | "symbols" | "open_files" | "diagnostics" | "ticket" | "agent_changes" => "search",
            _ => "other",
        };
        self.begun(&name.replace('_', " "), kind, &args, json!({}));
        let request = mcp::Request { root: who.root.clone(), token: who.token.clone(), tool: name.into(), args, agent: who.agent.clone() };
        let answer = mcp::ask(address, &request, &|| !self.stop.stopped());
        let done = if answer.error { Err(answer.text) } else { Ok((tools::output(&answer.text, None), Vec::new())) };
        self.end(done, None)
    }
}

/// A file of the same name elsewhere near: another extension, another case.
fn alike(path: &Path) -> Option<PathBuf> {
    let stem = path.file_stem()?.to_string_lossy().to_lowercase();
    std::fs::read_dir(path.parent()?).ok()?.flatten().map(|e| e.path()).find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == stem))
}

/// Output without a terminal's colors and with its redrawn lines as they
/// were last.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                Some(']') => while chars.next().is_some_and(|c| c != '\u{7}' && c != '\u{1b}') {},
                _ => {}
            },
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' => out.truncate(out.rfind('\n').map_or(0, |at| at + 1)),
            c => out.push(c),
        }
    }
    out
}

// Its commands are written for sh.
#[cfg(all(test, unix))]
#[path = "agent_tests.rs"]
mod tests;
