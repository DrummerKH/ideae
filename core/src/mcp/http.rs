//! ideae's MCP server over HTTP (MCP's Streamable HTTP) on this machine's
//! loopback, served by the daemon: one for all the Claude Code agents it
//! runs, where `ideae --mcp` was a process of each. Their config
//! ([`claude_config`]) names the port, the worktree and its token by the
//! agent's terminal's variables, which Claude Code puts into the URL and
//! the headers. A tool's call goes to the window as the stdio server's
//! does; with no window open it says so, the daemon staying when windows go.
//!
//! Only this user's agents get an answer: every request carries a
//! worktree's token (`Authorization: Bearer`), checked here with the
//! window's key; it listens on the loopback alone; what a browser sends
//! (an `Origin`, a `Host` not the loopback's: a page's DNS rebinding) is
//! refused before anything else is read.

use std::io::{self, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Answer, CREW_ENV, ID_ENV, PORT_ENV, Request, TICKET_ENV, TOKEN_ENV, Who};

/// Whether a token is its worktree's.
pub type Verify = dyn Fn(&Path, &str) -> bool + Send + Sync;
/// A tool's call, asked of the window while the second says its agent still waits ([`super::ask`]).
pub type Ask = dyn Fn(Request, &dyn Fn() -> bool) -> Answer + Send + Sync;

/// The calls under way, by worktree, agent and the call's id: one its agent cancels is given up on.
type Calls = std::sync::Mutex<std::collections::HashMap<(PathBuf, Option<String>, String), Arc<std::sync::atomic::AtomicBool>>>;
static CALLS: std::sync::LazyLock<Calls> = std::sync::LazyLock::new(Default::default);

const MAX_HEAD: usize = 16 << 10;
const MAX_BODY: usize = 4 << 20;
/// Connections at once: every agent's calls, a few each, and its waits.
const MAX_OPEN: usize = 256;
/// While a call runs, something goes to the agent this often: progress
/// where it asked for it (Claude Code counts a tool's silence from the
/// last), else a comment, so that no idle limit on the way cuts a long one
/// (`wait_for`, `run_check`).
const BEAT: Duration = Duration::from_secs(15);

/// Claude Code's `--mcp-config` for ideae's server over HTTP: what differs
/// by agent comes from its terminal's variables.
pub fn claude_config() -> Value {
    let var = |name: &str| format!("${{{name}}}");
    let maybe = |name: &str| format!("${{{name}:-}}");
    json!({ "mcpServers": { "ideae": {
        "type": "http",
        "url": format!("http://127.0.0.1:{}/mcp", var(PORT_ENV)),
        "headers": {
            "Authorization": format!("Bearer {}", var(TOKEN_ENV)),
            "X-Ideae-Root": var(ID_ENV),
            "X-Ideae-Agent": maybe(crate::hook::AGENT_ENV),
            "X-Ideae-Crew": maybe(CREW_ENV),
            "X-Ideae-Ticket": maybe(TICKET_ENV),
        },
    } } })
}

/// A worktree's path as a header carries it: its UTF-8, percent-encoded
/// but for what a path is mostly made of.
pub fn encode_root(root: &Path) -> String {
    let mut out = String::new();
    for b in root.to_string_lossy().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn decode_root(text: &str) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut it = text.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex = [it.next()?, it.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    String::from_utf8(bytes).ok().filter(|s| !s.is_empty()).map(PathBuf::from)
}

/// Listens on a port of the loopback the system chooses.
pub fn bind() -> io::Result<TcpListener> {
    TcpListener::bind(("127.0.0.1", 0))
}

/// Answers on `listener`, a thread for each connection.
pub fn serve(listener: TcpListener, verify: Arc<Verify>, ask: Arc<Ask>) -> io::Result<()> {
    serve_beating(listener, verify, ask, BEAT)
}

fn serve_beating(listener: TcpListener, verify: Arc<Verify>, ask: Arc<Ask>, beat: Duration) -> io::Result<()> {
    let port = listener.local_addr()?.port();
    let open = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new().name("mcp-http".into()).spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                // Out of descriptors, say: not a loop that spins.
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            if open.fetch_add(1, Ordering::Relaxed) >= MAX_OPEN {
                open.fetch_sub(1, Ordering::Relaxed);
                continue;
            }
            let (verify, ask, done) = (verify.clone(), ask.clone(), open.clone());
            let spawned = std::thread::Builder::new().name("mcp-http-call".into()).spawn(move || {
                let end = stream.try_clone();
                let _ = handle(stream, port, &*verify, ask, beat);
                if let Ok(end) = end {
                    close_gently(end);
                }
                done.fetch_sub(1, Ordering::Relaxed);
            });
            if spawned.is_err() {
                open.fetch_sub(1, Ordering::Relaxed);
            }
        }
    })?;
    Ok(())
}

/// The answer sent, the connection ended without a reset: what the client
/// sent and was not read (a refused request's body) is read and dropped
/// first, or Windows resets it and the client loses the answer.
fn close_gently(mut stream: TcpStream) {
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut rest = [0u8; 8192];
    let mut left = 1 << 20;
    while left > 0 {
        match stream.read(&mut rest) {
            Ok(0) | Err(_) => break,
            Ok(n) => left -= n.min(left),
        }
    }
}

struct Head {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn count(&self, name: &str) -> usize {
        self.headers.iter().filter(|(n, _)| n == name).count()
    }
}

/// A request read whole within its time: a client that sends a byte now
/// and then holds a connection no longer than one that sends nothing.
struct Within {
    stream: TcpStream,
    until: std::time::Instant,
}

impl io::Read for Within {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

fn read_head(reader: &mut impl io::BufRead) -> Option<Head> {
    let mut lines = Vec::new();
    let mut read = 0;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).ok()?;
        read += n;
        if n == 0 || read > MAX_HEAD {
            return None;
        }
        let line = line.trim_end_matches(['\r', '\n']).to_string();
        if line.is_empty() {
            break;
        }
        lines.push(line);
    }
    let mut first = lines.first()?.split(' ');
    let (method, target, version) = (first.next()?.to_string(), first.next()?, first.next()?);
    if !version.starts_with("HTTP/1.") {
        return None;
    }
    let path = target.split('?').next().unwrap_or_default().to_string();
    let headers = lines[1..]
        .iter()
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Some(Head { method, path, headers })
}

fn respond(stream: &mut TcpStream, status: &str, extra: &str, body: &[u8], kind: &str) -> io::Result<()> {
    let mut out = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n{extra}", body.len());
    if !kind.is_empty() {
        out.push_str(&format!("Content-Type: {kind}\r\n"));
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(body);
    stream.write_all(&bytes)
}

fn refuse(stream: &mut TcpStream, status: &str, why: &str) -> io::Result<()> {
    let body = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32000, "message": why } });
    respond(stream, status, "", body.to_string().as_bytes(), "application/json")
}

fn handle(mut stream: TcpStream, port: u16, verify: &Verify, ask: Arc<Ask>, beat: Duration) -> io::Result<()> {
    // A client that sends nothing holds nothing long.
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let until = std::time::Instant::now() + Duration::from_secs(10);
    let mut reader = BufReader::new(Within { stream: stream.try_clone()?, until }.take((MAX_HEAD + MAX_BODY) as u64));
    let Some(head) = read_head(&mut reader) else {
        return refuse(&mut stream, "400 Bad Request", "not a request");
    };
    let loopback = |host: &str| [format!("127.0.0.1:{port}"), format!("localhost:{port}")].iter().any(|h| h.eq_ignore_ascii_case(host));
    if head.count("host") != 1 || !head.get("host").is_some_and(loopback) {
        return refuse(&mut stream, "403 Forbidden", "not this machine's loopback");
    }
    if head.get("origin").is_some() {
        return refuse(&mut stream, "403 Forbidden", "not for a browser's pages");
    }
    if head.path != "/mcp" {
        return refuse(&mut stream, "404 Not Found", "ideae's MCP server is at /mcp");
    }
    if head.method != "POST" {
        // No stream of the server's own (GET) and no sessions (DELETE).
        return respond(&mut stream, "405 Method Not Allowed", "Allow: POST\r\n", b"", "");
    }
    let token = head.get("authorization").and_then(|a| a.split_once(' ')).filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer")).map(|(_, t)| t.trim());
    let root = head.get("x-ideae-root").and_then(decode_root);
    let (Some(token), Some(root)) = (token, root) else {
        return refuse(&mut stream, "401 Unauthorized", "a worktree and its token are wanted");
    };
    if !verify(&root, token) {
        return refuse(&mut stream, "401 Unauthorized", "not this worktree's token");
    }
    if head.get("transfer-encoding").is_some() || head.count("content-length") != 1 {
        return refuse(&mut stream, "411 Length Required", "a body of a given length is wanted");
    }
    let Some(length) = head.get("content-length").and_then(|l| l.parse::<usize>().ok()).filter(|l| *l <= MAX_BODY) else {
        return refuse(&mut stream, "413 Content Too Large", "too large");
    };
    let mut body = vec![0u8; length];
    if reader.read_exact(&mut body).is_err() {
        return refuse(&mut stream, "400 Bad Request", "the body ended early");
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        let body = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "not JSON" } });
        return respond(&mut stream, "400 Bad Request", "", body.to_string().as_bytes(), "application/json");
    };
    let flag = |name: &str| head.get(name).is_some_and(|v| !v.is_empty());
    let who = Who {
        root,
        token: token.to_string(),
        agent: head.get("x-ideae-agent").filter(|a| !a.is_empty()).map(str::to_string),
        crew: flag("x-ideae-crew"),
        ticket: flag("x-ideae-ticket"),
    };
    if let Some(id) = super::cancelled_call(&msg) {
        let calls = CALLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(gone) = calls.get(&(who.root.clone(), who.agent.clone(), id)) {
            gone.store(true, Ordering::Release);
        }
    }
    // A notification or a response: taken, nothing to say.
    if msg.get("id").is_none() || !msg.get("method").is_some_and(Value::is_string) {
        return respond(&mut stream, "202 Accepted", "", b"", "");
    }
    let streams = head.get("accept").is_some_and(|a| a.contains("text/event-stream"));
    if msg.get("method").and_then(Value::as_str) == Some("tools/call") && streams {
        return call_streamed(stream, msg, who, ask, beat);
    }
    let reply = super::reply(&msg, &who, &|request| ask(request, &|| true)).unwrap_or(Value::Null);
    respond(&mut stream, "200 OK", "", reply.to_string().as_bytes(), "application/json")
}

/// A tool's call: its answer as an event stream, with a beat while it runs.
fn call_streamed(mut stream: TcpStream, msg: Value, who: Who, ask: Arc<Ask>, beat: Duration) -> io::Result<()> {
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n")?;
    let progress = msg.pointer("/params/_meta/progressToken").cloned();
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    // A call goes on in the window when its agent has gone (cancelled, ended):
    // those still asking are counted, so that calls dropped do not pile up.
    static ASKING: AtomicUsize = AtomicUsize::new(0);
    if ASKING.fetch_add(1, Ordering::Relaxed) >= MAX_OPEN {
        ASKING.fetch_sub(1, Ordering::Relaxed);
        let busy = json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": "ideae's window has too many calls under way" } });
        stream.write_all(event(&busy).as_bytes())?;
        return stream.flush();
    }
    // Gone once its agent cancels it or its stream is cut: the window is told by its socket closing.
    let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let key = (who.root.clone(), who.agent.clone(), id.to_string());
    CALLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key.clone(), gone.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    let asked = gone.clone();
    let spawned = std::thread::Builder::new().name("mcp-http-ask".into()).spawn(move || {
        let _ = tx.send(super::reply(&msg, &who, &|request| ask(request, &|| !asked.load(Ordering::Acquire))));
        ASKING.fetch_sub(1, Ordering::Relaxed);
    });
    let answered = match spawned {
        Ok(_) => call_answered(stream, rx, &id, progress, beat),
        Err(e) => {
            ASKING.fetch_sub(1, Ordering::Relaxed);
            Err(e)
        }
    };
    gone.store(true, Ordering::Release);
    let mut calls = CALLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if calls.get(&key).is_some_and(|own| Arc::ptr_eq(own, &gone)) {
        calls.remove(&key);
    }
    answered
}

/// Its answer when it comes, a beat until then; an error where the agent's stream is cut.
fn call_answered(mut stream: TcpStream, rx: std::sync::mpsc::Receiver<Option<Value>>, id: &Value, progress: Option<Value>, beat: Duration) -> io::Result<()> {
    let mut beats = 0u64;
    let reply = loop {
        match rx.recv_timeout(beat) {
            Ok(reply) => break reply.unwrap_or(Value::Null),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                beats += 1;
                let beat = match &progress {
                    Some(token) => event(&json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": { "progressToken": token, "progress": beats } })),
                    None => ": still at it\n\n".to_string(),
                };
                // The agent is gone: its answer is no one's.
                stream.write_all(beat.as_bytes())?;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                break json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": "ideae's MCP server failed on this call" } });
            }
        }
    };
    stream.write_all(event(&reply).as_bytes())?;
    stream.flush()
}

fn event(message: &Value) -> String {
    format!("event: message\ndata: {message}\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_BEAT: Duration = Duration::from_millis(100);

    fn server(answer_after: Duration) -> u16 {
        let listener = bind().unwrap();
        let port = listener.local_addr().unwrap().port();
        let verify: Arc<Verify> = Arc::new(|root: &Path, token: &str| super::super::token_ok_with(b"key", root, token));
        let ask: Arc<Ask> = Arc::new(move |request: Request, _: &dyn Fn() -> bool| {
            std::thread::sleep(answer_after);
            Answer::ok(format!("{} of {} by {:?}", request.tool, request.root.display(), request.agent))
        });
        serve_beating(listener, verify, ask, TEST_BEAT).unwrap();
        port
    }

    fn post(port: u16, headers: &[(&str, String)], body: &Value) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let body = body.to_string();
        let mut request = format!("POST /mcp HTTP/1.1\r\nContent-Length: {}\r\nAccept: application/json, text/event-stream\r\n", body.len());
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        request.push_str(&body);
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let status = reply.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        (status, reply)
    }

    /// One endpoint for every agent of the machine: a worktree's token in
    /// each request, the loopback alone, no browser's page; tools listed,
    /// a call answered by the window, a long one kept alive.
    #[test]
    fn the_endpoint_answers_its_worktrees_agents_alone() {
        let port = server(Duration::ZERO);
        let root = Path::new("/w/задача ✓");
        let token = super::super::token_with(b"key", root);
        let host = ("Host", format!("127.0.0.1:{port}"));
        let ours = |extra: &[(&'static str, String)]| {
            let mut h = vec![host.clone(), ("Authorization", format!("Bearer {token}")), ("X-Ideae-Root", encode_root(root))];
            h.extend(extra.iter().cloned());
            h
        };
        let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });

        let (status, _) = post(port, &[host.clone()], &list);
        assert_eq!(status, 401, "no token");
        let (status, _) = post(port, &[host.clone(), ("Authorization", format!("Bearer {token}")), ("X-Ideae-Root", encode_root(Path::new("/w/other")))], &list);
        assert_eq!(status, 401, "another worktree's");
        let (status, _) = post(port, &ours(&[("Origin", "http://evil.example".into())]), &list);
        assert_eq!(status, 403, "a browser's page");
        let (status, _) = post(port, &[("Host", format!("evil.example:{port}")), ("Authorization", format!("Bearer {token}")), ("X-Ideae-Root", encode_root(root))], &list);
        assert_eq!(status, 403, "a name rebound to the loopback");

        let (status, reply) = post(port, &ours(&[]), &list);
        assert_eq!(status, 200, "{reply}");
        let json: Value = serde_json::from_str(reply.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        let names: Vec<&str> = json["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"definition") && !names.contains(&"ask_agent"), "{names:?}");
        let (_, reply) = post(port, &ours(&[("X-Ideae-Crew", "1".into())]), &list);
        assert!(reply.contains("\"ask_agent\""), "its crew's tools when allowed");

        let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "open_files", "arguments": {} } });
        let (status, reply) = post(port, &ours(&[("X-Ideae-Agent", "q-1".into())]), &call);
        assert_eq!(status, 200);
        assert!(reply.contains("text/event-stream") && reply.contains("open_files of /w/задача ✓ by Some(\\\"q-1\\\")"), "{reply}");
        let (status, _) = post(port, &ours(&[]), &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        assert_eq!(status, 202);
    }

    #[test]
    fn a_long_call_beats_while_it_runs() {
        let port = server(TEST_BEAT * 3);
        let root = Path::new("/w/a");
        let headers = [("Host", format!("localhost:{port}")), ("Authorization", format!("Bearer {}", super::super::token_with(b"key", root))), ("X-Ideae-Root", encode_root(root))];
        let call = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "wait_for", "arguments": { "id": 1 }, "_meta": { "progressToken": "p" } } });
        let (_, reply) = post(port, &headers, &call);
        let progress = reply.find("notifications/progress").expect("progress while it waits");
        assert!(reply.find("wait_for of /w/a").is_some_and(|answer| answer > progress), "{reply}");
    }

    /// A call its agent cancels, or whose stream it cuts, is given up on in the window too: the user is not left asked
    /// what nobody waits for (a query to run).
    #[test]
    fn a_call_given_up_on_is_given_up_in_the_window() {
        let listener = bind().unwrap();
        let port = listener.local_addr().unwrap().port();
        let verify: Arc<Verify> = Arc::new(|root: &Path, token: &str| super::super::token_ok_with(b"key", root, token));
        let (tx, given_up) = std::sync::mpsc::channel::<String>();
        let tx = std::sync::Mutex::new(tx);
        let ask: Arc<Ask> = Arc::new(move |request: Request, waits: &dyn Fn() -> bool| {
            while waits() {
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = tx.lock().unwrap().send(request.tool.clone());
            Answer::error("given up")
        });
        serve_beating(listener, verify, ask, TEST_BEAT).unwrap();
        let root = Path::new("/w/a");
        let headers = [("Host", format!("localhost:{port}")), ("Authorization", format!("Bearer {}", super::super::token_with(b"key", root))), ("X-Ideae-Root", encode_root(root)), ("X-Ideae-Agent", "q-1".to_string())];
        let call = |id: u32, tool: &str| json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": tool, "arguments": {} } });

        // Cancelled: the window's question ends, the call's stream gets its answer.
        let (h, c) = (headers.clone(), call(3, "run_sql"));
        let waiting = std::thread::spawn(move || post(port, &h, &c));
        std::thread::sleep(TEST_BEAT);
        let another = [("Host", format!("localhost:{port}")), headers[1].clone(), headers[2].clone(), ("X-Ideae-Agent", "q-2".to_string())];
        assert_eq!(post(port, &another, &json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 3 } })).0, 202);
        assert!(given_up.recv_timeout(TEST_BEAT * 3).is_err(), "another agent's call of that id is not this one");
        assert_eq!(post(port, &headers, &json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 3 } })).0, 202);
        assert_eq!(given_up.recv_timeout(Duration::from_secs(5)).as_deref(), Ok("run_sql"));
        assert!(waiting.join().unwrap().1.contains("given up"));

        // Its stream cut: found at the next beat.
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let body = call(4, "run_sql").to_string();
        let mut request = format!("POST /mcp HTTP/1.1\r\nContent-Length: {}\r\nAccept: text/event-stream\r\n", body.len());
        for (name, value) in &headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        stream.write_all(format!("{request}\r\n{body}").as_bytes()).unwrap();
        std::thread::sleep(TEST_BEAT / 2);
        drop(stream);
        assert_eq!(given_up.recv_timeout(Duration::from_secs(5)).as_deref(), Ok("run_sql"));
    }

    #[test]
    fn a_root_goes_through_a_header_whole() {
        for root in ["/home/me/wt", "/home/я/рабочее дерево", "C:\\Users\\me\\wt 1", "/w/🦀%2F/a+b"] {
            let encoded = encode_root(Path::new(root));
            assert!(encoded.bytes().all(|b| b.is_ascii_graphic()), "{encoded}");
            assert_eq!(decode_root(&encoded).as_deref(), Some(Path::new(root)));
        }
        assert_eq!(decode_root("%E2%8"), None, "cut short");
        assert_eq!(decode_root("%FF"), None, "not UTF-8");
    }
}
