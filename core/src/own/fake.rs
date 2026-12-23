//! A model's API for the tests: a server of this machine that answers each
//! request as the test says, and keeps what it was asked. The app's tests
//! take it in by its path.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

#[derive(Clone)]
pub struct Asked {
    pub path: String,
    pub headers: String,
    pub body: Value,
}

#[derive(Default)]
pub struct Reply {
    pub status: u16,
    pub headers: String,
    /// Streamed, each an event; whole when `status` is an error or there is `json`.
    pub events: Vec<Value>,
    pub json: Option<Value>,
    /// Between the first event and the rest.
    pub pause: Duration,
    /// Cut off with no end told.
    pub broken: bool,
}

impl Reply {
    pub fn json(status: u16, json: Value) -> Reply {
        Reply { status, json: Some(json), ..Default::default() }
    }

    pub fn events(events: Vec<Value>) -> Reply {
        Reply { status: 200, events, ..Default::default() }
    }

    /// A chat's answer in words.
    pub fn says(text: &str) -> Reply {
        Reply::events(vec![json!({ "choices": [{ "delta": { "content": text } }] }), end("stop")])
    }

    /// A chat's answer with calls, their arguments in two pieces.
    pub fn calls(calls: &[(&str, Value)]) -> Reply {
        let mut events = Vec::new();
        for (n, (name, args)) in calls.iter().enumerate() {
            let args = args.to_string();
            let at = args.char_indices().nth(args.chars().count() / 2).map_or(0, |(at, _)| at);
            let id = format!("c{n}-{:x}", hash(&args));
            events.push(json!({ "choices": [{ "delta": { "tool_calls": [{ "index": n, "id": id, "type": "function", "function": { "name": name, "arguments": args[..at] } }] } }] }));
            events.push(json!({ "choices": [{ "delta": { "tool_calls": [{ "index": n, "function": { "arguments": args[at..] } }] } }] }));
        }
        events.push(end("tool_calls"));
        Reply::events(events)
    }

    pub fn after(mut self, pause: Duration) -> Reply {
        self.pause = pause;
        self
    }
}

fn hash(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

pub fn end(reason: &str) -> Value {
    json!({ "choices": [{ "delta": {}, "finish_reason": reason }], "usage": { "prompt_tokens": 100, "completion_tokens": 10, "prompt_tokens_details": { "cached_tokens": 60 } } })
}

pub struct Api {
    pub base: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Api {
    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    /// The bodies of what the model was asked, lists of models aside.
    pub fn bodies(&self) -> Vec<Value> {
        self.asked().into_iter().filter(|a| !a.body.is_null()).map(|a| a.body).collect()
    }
}

/// `answer` has the request and how many came before it.
pub fn start(answer: impl Fn(&Asked, usize) -> Reply + Send + Sync + 'static) -> Api {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let asked: Arc<Mutex<Vec<Asked>>> = Arc::default();
    let kept = asked.clone();
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (kept, answer) = (kept.clone(), answer.clone());
            std::thread::spawn(move || {
                let _ = serve(stream, &kept, &*answer);
            });
        }
    });
    Api { base, asked }
}

fn serve(mut stream: TcpStream, kept: &Mutex<Vec<Asked>>, answer: &(dyn Fn(&Asked, usize) -> Reply + Send + Sync)) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let path = first.split(' ').nth(1).unwrap_or_default().to_string();
    let (mut headers, mut length) = (String::new(), 0);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
            length = n.trim().parse().unwrap_or(0);
        }
        headers.push_str(&line);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let asked = Asked { path, headers, body: serde_json::from_slice(&body).unwrap_or(Value::Null) };
    let before = {
        let mut kept = kept.lock().unwrap();
        // Lists of models are asked in passing: not counted.
        let before = kept.iter().filter(|a| !a.body.is_null()).count();
        kept.push(asked.clone());
        before
    };
    let reply = answer(&asked, before);
    let kind = if reply.json.is_some() { "application/json" } else { "text/event-stream" };
    write!(stream, "HTTP/1.1 {} X\r\nContent-Type: {kind}\r\nConnection: close\r\n{}", reply.status, reply.headers)?;
    if let Some(json) = reply.json {
        let json = json.to_string();
        return write!(stream, "Content-Length: {}\r\n\r\n{json}", json.len());
    }
    write!(stream, "Transfer-Encoding: chunked\r\n\r\n")?;
    let mut chunk = |text: &str| write!(stream, "{:x}\r\n{text}\r\n", text.len()).and_then(|_| stream.flush());
    for (n, event) in reply.events.iter().enumerate() {
        chunk(&format!("data: {event}\n\n"))?;
        if n == 0 {
            std::thread::sleep(reply.pause);
        }
    }
    if !reply.broken {
        chunk("data: [DONE]\n\n")?;
        write!(stream, "0\r\n\r\n")?;
    }
    Ok(())
}
