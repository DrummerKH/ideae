//! A request to a model's API: its answer read as it streams, stopped from
//! another thread, and what a failure means.

use std::io::{BufRead as _, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;

/// Nothing for this long and the connection is taken for dead.
const STALL: Duration = Duration::from_secs(300);
/// A model of this machine reads a long prompt for minutes before its first word.
const STALL_LOCAL: Duration = Duration::from_secs(1800);
const CONNECT: Duration = Duration::from_secs(20);
/// A line of a stream, an answer read whole: more is not an answer.
const MOST: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The key is refused, or there is none.
    Key,
    /// The account has nothing left to pay with.
    Money,
    /// The conversation does not fit into the model.
    TooLong,
    /// Too many requests, an overload, a server's own failure: again later.
    Busy,
    /// Not reached, or cut off.
    Network,
    /// The request is not taken as it is.
    Bad,
    Stopped,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub kind: Kind,
    pub said: String,
    /// When the server says to come again.
    pub after: Option<Duration>,
}

impl Failure {
    pub fn new(kind: Kind, said: impl Into<String>) -> Failure {
        Failure { kind, said: said.into(), after: None }
    }

    pub fn passes(&self) -> bool {
        matches!(self.kind, Kind::Busy | Kind::Network)
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Stops what a turn waits for: the request under way, a pause before the next.
#[derive(Clone, Default)]
pub struct Stop(Arc<Stopping>);

#[derive(Default)]
struct Stopping {
    stopped: AtomicBool,
    under_way: Mutex<Option<ureq::Agent>>,
    wake: Condvar,
}

impl Stop {
    pub fn stop(&self) {
        let mut under_way = lock(&self.0.under_way);
        self.0.stopped.store(true, Ordering::Release);
        if let Some(agent) = under_way.take() {
            agent.shutdown();
        }
        self.0.wake.notify_all();
    }

    pub fn stopped(&self) -> bool {
        self.0.stopped.load(Ordering::Acquire)
    }

    /// False: stopped before it was over.
    pub fn pause(&self, how_long: Duration) -> bool {
        let under_way = lock(&self.0.under_way);
        let _ = self.0.wake.wait_timeout_while(under_way, how_long, |_| !self.stopped());
        !self.stopped()
    }

    fn holds(&self, agent: Option<ureq::Agent>) {
        let mut under_way = lock(&self.0.under_way);
        match agent {
            Some(agent) if self.stopped() => agent.shutdown(),
            agent => *under_way = agent,
        }
    }
}

/// The connection to one address, kept open between requests.
pub struct Client {
    agent: Mutex<Option<ureq::Agent>>,
    local: bool,
}

/// An address of this machine or its network by name: no proxy on the way,
/// and time to load a model.
pub fn is_local(base: &str) -> bool {
    let host = base.split_once("://").map_or(base, |(_, rest)| rest);
    let host = host.split(['/', '?']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = match host.strip_prefix('[') {
        Some(six) => six.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_unspecified(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Err(_) => host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || !host.contains('.'),
    }
}

impl Client {
    pub fn new(base: &str) -> Client {
        Client { agent: Mutex::new(None), local: is_local(base) }
    }

    fn agent(&self) -> ureq::Agent {
        lock(&self.agent)
            .get_or_insert_with(|| {
                #[allow(deprecated)]
                let provider = Arc::new(rustls::crypto::ring::default_provider());
                // A company's own gateway is signed by its own authority: the system's store knows it.
                let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(provider).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
                let stall = if self.local { STALL_LOCAL } else { STALL };
                let mut config = ureq::Agent::config_builder()
                    .timeout_connect(Some(CONNECT))
                    .timeout_per_read(Some(stall))
                    .timeout_per_write(Some(CONNECT * 3))
                    .http_status_as_error(false)
                    // A key in a header of its own would go along to another host.
                    .max_redirects(0)
                    .max_redirects_will_error(false)
                    .tls_config(tls)
                    .user_agent(concat!("ideae/", env!("CARGO_PKG_VERSION")));
                if self.local {
                    config = config.proxy(None);
                }
                config.build().into()
            })
            .clone()
    }

    fn sent(&self, url: &str, headers: &[(&str, String)], body: Option<&Value>, stop: &Stop) -> Result<ureq::http::Response<ureq::Body>, Failure> {
        if stop.stopped() {
            return Err(Failure::new(Kind::Stopped, "stopped"));
        }
        let agent = self.agent();
        stop.holds(Some(agent.clone()));
        let sent = match body {
            Some(body) => {
                let mut request = agent.post(url).header("Content-Type", "application/json");
                for (name, value) in headers {
                    request = request.header(*name, value);
                }
                request.send(body.to_string())
            }
            None => {
                let mut request = agent.get(url).header("Accept", "application/json");
                for (name, value) in headers {
                    request = request.header(*name, value);
                }
                request.call()
            }
        };
        sent.map_err(|e| self.lost(e.to_string(), url, stop))
    }

    /// A connection that broke, or was stopped: the next request opens another.
    fn lost(&self, why: String, url: &str, stop: &Stop) -> Failure {
        *lock(&self.agent) = None;
        if stop.stopped() {
            return Failure::new(Kind::Stopped, "stopped");
        }
        let host = url.split_once("://").map_or(url, |(_, rest)| rest).split('/').next().unwrap_or(url);
        Failure::new(Kind::Network, format!("{host}: {why}"))
    }

    /// An answer whole, as JSON.
    pub fn json(&self, url: &str, headers: &[(&str, String)], body: Option<&Value>, stop: &Stop) -> Result<Value, Failure> {
        let mut response = self.sent(url, headers, body, stop)?;
        let after = retry_after(&response);
        let status = response.status().as_u16();
        let text = response.body_mut().with_config().limit(MOST).read_to_string().map_err(|e| self.lost(e.to_string(), url, stop));
        stop.holds(None);
        let text = text?;
        if !(200..300).contains(&status) {
            return Err(refused(status, &text, after));
        }
        serde_json::from_str(&text).map_err(|_| Failure::new(Kind::Bad, format!("{url} did not answer with JSON: {}", short(&text))))
    }

    /// An answer as it streams: each event's data, until `on` has had enough (`false`).
    pub fn stream(&self, url: &str, headers: &[(&str, String)], body: &Value, stop: &Stop, on: &mut dyn FnMut(&Value) -> Result<bool, Failure>) -> Result<(), Failure> {
        let mut response = self.sent(url, headers, Some(body), stop)?;
        let after = retry_after(&response);
        let status = response.status().as_u16();
        let whole = !response.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|t| t.contains("event-stream") || t.contains("ndjson"));
        if !(200..300).contains(&status) || whole {
            let text = response.body_mut().with_config().limit(MOST).read_to_string().map_err(|e| self.lost(e.to_string(), url, stop))?;
            stop.holds(None);
            // An error told with a good status; a stream under a wrong name is read as one.
            if !(200..300).contains(&status) {
                return Err(refused(status, &text, after));
            }
            if !text.trim_start().starts_with("data:") && !text.trim_start().starts_with("event:") {
                // A server that does not stream: its answer whole.
                return match serde_json::from_str::<Value>(&text) {
                    Ok(answer) if answer.get("error").is_none_or(Value::is_null) && answer.is_object() && answer.get("choices").is_some() => on(&answer).map(|_| ()),
                    _ => Err(refused(status, &text, after)),
                };
            }
            return events(&mut text.as_bytes(), on).map_err(|e| e.unwrap_or_else(|| Failure::new(Kind::Network, "the answer broke off")));
        }
        let mut reader = BufReader::new(response.into_body().into_with_config().limit(u64::MAX).reader());
        let read = events(&mut reader, on);
        stop.holds(None);
        read.map_err(|e| match e {
            Some(failure) => failure,
            None => self.lost("the answer broke off".into(), url, stop),
        })
    }
}

/// `Err(None)`: the connection broke.
fn events(reader: &mut impl std::io::BufRead, on: &mut dyn FnMut(&Value) -> Result<bool, Failure>) -> Result<(), Option<Failure>> {
    let (mut line, mut data) = (Vec::new(), String::new());
    loop {
        line.clear();
        let n = std::io::Read::take(&mut *reader, MOST).read_until(b'\n', &mut line).map_err(|_| None)?;
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\r', '\n']);
        if let Some(more) = text.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(more.strip_prefix(' ').unwrap_or(more));
        }
        // An empty line ends an event; so does the stream's end.
        if (text.is_empty() || n == 0) && !data.is_empty() {
            if data.trim() == "[DONE]" {
                return Ok(());
            }
            if let Ok(value) = serde_json::from_str::<Value>(&data) {
                if !on(&value).map_err(Some)? {
                    return Ok(());
                }
            }
            data.clear();
        }
        if n == 0 {
            return Ok(());
        }
    }
}

fn retry_after(response: &ureq::http::Response<ureq::Body>) -> Option<Duration> {
    let secs: f64 = response.headers().get("retry-after")?.to_str().ok()?.trim().parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then(|| Duration::from_secs_f64(secs.min(3600.0)))
}

fn short(text: &str) -> String {
    crate::text::ellipsized(text.trim(), 300).into_owned()
}

/// The words and the code of an error, wherever this API puts them.
pub fn told(body: &Value) -> Option<(String, String)> {
    let error = body.get("error").filter(|e| !e.is_null()).or_else(|| body.get("message").is_some().then_some(body))?;
    let text = |v: Option<&Value>| match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let mut said = match error {
        Value::String(s) => s.clone(),
        _ => text(error.get("message")),
    };
    // OpenRouter wraps the answer of who it asked.
    if let Some(raw) = error.pointer("/metadata/raw").and_then(Value::as_str) {
        said = format!("{said}: {}", short(raw));
    }
    let code = format!("{} {}", text(error.get("code")), text(error.get("type")));
    Some((said, code.trim().to_string()))
}

/// What an error means, by its status, its code and its words.
pub fn refused(status: u16, body: &str, after: Option<Duration>) -> Failure {
    let parsed = serde_json::from_str::<Value>(body).ok();
    // Google answers a list of one.
    let parsed = match parsed {
        Some(Value::Array(mut list)) if list.len() == 1 => list.pop(),
        other => other,
    };
    let (said, code) = parsed.as_ref().and_then(told).unwrap_or_else(|| (short(body), String::new()));
    let words = format!("{said} {code}").to_lowercase();
    let has = |list: &[&str]| list.iter().any(|w| words.contains(w));
    // Zhipu's and Z.ai's own codes, told with a 429 as well.
    let number = code.split(' ').next().unwrap_or_default();
    // Tokens a minute are no sign of a conversation too long.
    let too_long = has(&["context length", "context_length", "context window", "prompt is too long", "maximum context", "too many tokens", "exceeds the context", "exceed_context_size", "token limit exceeded", "input is too long", "range of input length", "exceeded model token limit", "context limit", "input token count", "maximum prompt length", "context size", "maximum input length", "prompt tokens exceed"]);
    // Told with a good status, once the answer had begun: its code is the status.
    let status = match number.parse::<u16>() {
        Ok(n @ 400..=599) if (200..300).contains(&status) => n,
        _ => status,
    };
    let kind = match status {
        402 => Kind::Money,
        _ if number == "1113" || has(&["insufficient balance", "insufficient_quota", "insufficient quota", "credit balance is too low", "exceeded_current_quota", "arrearage", "insufficient credits"]) => Kind::Money,
        401 => Kind::Key,
        403 if has(&["key", "auth", "permission", "credential"]) => Kind::Key,
        400 if has(&["api key not valid", "invalid api key", "incorrect api key", "api_key_invalid"]) => Kind::Key,
        400 | 413 | 422 | 500 if too_long => Kind::TooLong,
        413 => Kind::TooLong,
        408 | 409 | 425 | 429 | 500..=599 => Kind::Busy,
        _ if has(&["overloaded", "rate limit", "rate_limit", "too many requests", "try again later", "server_error", "internal_error", "internal server error"]) => Kind::Busy,
        _ if too_long => Kind::TooLong,
        _ => Kind::Bad,
    };
    let said = if said.is_empty() { format!("HTTP {status}") } else if (200..300).contains(&status) { said } else { format!("{said} (HTTP {status})") };
    Failure { kind, said, after }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_error_means() {
        let kind = |status, body: &str| refused(status, body, None).kind;
        assert_eq!(kind(401, r#"{"error":{"message":"Authentication Fails"}}"#), Kind::Key);
        assert_eq!(kind(429, r#"{"error":{"code":"1113","message":"Insufficient balance or no resource package"}}"#), Kind::Money, "not asked again for ever");
        assert_eq!(kind(429, r#"{"error":{"message":"Rate limit reached: too many tokens per minute"}}"#), Kind::Busy);
        assert_eq!(kind(400, r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 1000001 tokens"}}"#), Kind::TooLong);
        assert_eq!(kind(400, r#"[{"error":{"code":400,"message":"API key not valid. Please pass a valid API key."}}]"#), Kind::Key);
        assert_eq!(kind(200, r#"{"error":{"message":"Provider returned error","code":502}}"#), Kind::Busy);
        assert_eq!(kind(529, "overloaded"), Kind::Busy);
        assert_eq!(refused(404, "", None).said, "HTTP 404");
    }

    #[test]
    fn events_come_whole() {
        let text = ": ping\n\nevent: a\ndata: {\"n\":1}\n\ndata: {\"n\":\ndata: 2}\r\n\r\ndata: [DONE]\n\ndata: {\"n\":3}\n\n";
        let mut got = Vec::new();
        events(&mut text.as_bytes(), &mut |v| {
            got.push(v["n"].as_i64().unwrap());
            Ok(true)
        })
        .unwrap();
        assert_eq!(got, [1, 2]);
    }

    #[test]
    fn this_machine_and_its_network_are_local() {
        assert!(["http://localhost:11434/v1", "http://127.0.0.1:1234", "http://[::1]:80/v1", "http://192.168.1.4/v1", "http://gpu:8000/v1", "http://gpu.local/v1"].iter().all(|b| is_local(b)));
        assert!(!["https://api.deepseek.com", "https://localhost.example.com/v1", "https://8.8.8.8"].iter().any(|b| is_local(b)));
    }
}
