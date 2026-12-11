//! OpenAI's Codex CLI, from its source (github.com/openai/codex, codex-rs/),
//! not tried live:
//! - `notify` (config_toml.rs, hooks/src/legacy_notify.rs) runs a program at
//!   the end of each turn with a JSON argument last: `{"type":
//!   "agent-turn-complete","thread-id","turn-id","cwd","last-assistant-message"}`.
//!   It is set for the session with `-c notify=[…]`; nothing of the user's
//!   config is touched. Its hooks need `--dangerously-bypass-hook-trust`, which
//!   would run the user's untrusted hooks too: not used.
//! - The TUI tells of approvals as terminal notifications; `tui.notification_method
//!   = "osc9"` and `tui.notification_condition = "always"` make them OSC 9.
//! - No session id can be chosen; `codex resume <id>` resumes one (cli/src/main.rs).
//! - Sessions: `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-…-<id>.jsonl`, with
//!   `event_msg` lines of `type: token_count` (protocol.rs TokenUsage).
//! - `codex exec -` reads the question from stdin and prints only the final
//!   message on stdout (exec/src/cli.rs).

use std::path::{Path, PathBuf};

use super::*;

pub struct Codex;

/// Where Codex keeps its sessions for this profile.
pub fn home(profile: &Profile) -> Option<PathBuf> {
    profile.var("CODEX_HOME").map(PathBuf::from).or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join(".codex")))
}

/// `-c notify=[…]` running `ideae --hook Codex` with the task and the socket
/// as arguments: the shell puts in their values, and the program Codex
/// runs need not inherit them (its TUI may hand turns to a shared server).
fn notify_override(exe: &Path) -> Option<String> {
    let exe = exe.display().to_string();
    let exe = if cfg!(windows) { exe.replace('\\', "/") } else { exe };
    // TOML literal strings: no escapes, no single quote inside.
    if exe.contains('\'') || exe.contains('"') || exe.contains('$') || exe.contains('`') {
        return None;
    }
    let var = |name: &str| if cfg!(windows) { format!("$env:{name}") } else { format!("${name}") };
    Some(format!(
        "-c \"notify=['{exe}','--hook','Codex','--task={}','--sock={}','--agent={}']\"",
        var(crate::agent::TASK_ENV),
        var(crate::agent::SOCK_ENV),
        var(crate::agent::AGENT_ENV)
    ))
}

impl Adapter for Codex {
    fn tried_live(&self) -> bool {
        false
    }

    fn command(&self, profile: &Profile, start: &Start, unasked: bool, hooks: Option<&Hooks>) -> String {
        let cmd = profile.command.trim();
        let cmd = if cmd.is_empty() { "codex" } else { cmd };
        let (program, rest) = cmd.split_once(char::is_whitespace).map_or((cmd, ""), |(p, r)| (p, r.trim()));
        let words: Vec<&str> = rest.split_whitespace().collect();
        // The user's own choice of session stands.
        let picks = matches!(words.first(), Some(&"resume") | Some(&"fork"));
        let mut line = program.to_string();
        if !picks {
            if let Start::Resume(id) = start {
                line.push_str(&format!(" resume {id}"));
            }
        }
        if !rest.is_empty() {
            line.push(' ');
            line.push_str(rest);
        }
        if unasked && !has_flag(cmd, &["-s", "--sandbox", "-a", "--ask-for-approval", "--yolo", "--dangerously-bypass-approvals-and-sandbox", "--approve-for-me", "--full-auto"]) {
            line.push_str(" --sandbox workspace-write --ask-for-approval never");
        }
        if let Some(notify) = hooks.and_then(|h| h.exe.as_deref()).and_then(notify_override) {
            line.push(' ');
            line.push_str(&notify);
            line.push_str(" -c tui.notification_method=\"osc9\" -c tui.notification_condition=\"always\"");
        }
        line
    }

    fn events(&self) -> Events {
        Events::TurnEnd
    }

    /// Its sandbox lets it read; it asks to do more.
    fn aside(&self, command: &str) -> String {
        let cmd = if command.trim().is_empty() { "codex" } else { command.trim() };
        if has_flag(cmd, &["-s", "--sandbox", "-a", "--ask-for-approval", "--yolo", "--dangerously-bypass-approvals-and-sandbox", "--full-auto"]) {
            return cmd.to_string();
        }
        format!("{cmd} --sandbox read-only --ask-for-approval on-request")
    }

    fn tells_usage(&self) -> bool {
        true
    }

    fn plan_in_transcript(&self) -> bool {
        true
    }

    fn transcript(&self, profile: &Profile, _root: &Path, session: Option<&str>) -> Option<PathBuf> {
        let id = session?;
        let sessions = home(profile)?.join("sessions");
        find_rollout(&sessions, id)
    }

    fn usage(&self, transcript: &Path) -> Option<crate::usage::Usage> {
        read_rollout(transcript)
    }

    fn resumes(&self) -> bool {
        true
    }

    /// Its sessions folder, wherever the session ran: rollouts are by day.
    fn session_base(&self, profile: &Profile, _root: &Path) -> Option<PathBuf> {
        Some(home(profile)?.join("sessions"))
    }

    fn session_files(&self, profile: &Profile, root: &Path, session: Option<&str>) -> Option<SessionFiles> {
        let base = self.session_base(profile, root)?;
        let rollout = self.transcript(profile, root, session)?;
        let rel = rollout.strip_prefix(&base).ok()?.to_path_buf();
        Some(SessionFiles { base, id: session.map(str::to_string), files: vec![rel] })
    }

    fn one_shot(&self, profile: &Profile, ask: &Ask) -> Option<OneShot> {
        let program = program(&profile.command);
        let program = if program.is_empty() { "codex" } else { program }.to_string();
        let mut args: Vec<String> = ["exec", "--skip-git-repo-check", "--sandbox", "read-only", "--color", "never"].map(String::from).to_vec();
        if let Some(model) = flag_value(&profile.command, &["-m", "--model"]) {
            args.extend(["--model".to_string(), model.to_string()]);
        }
        if let Ask::Read(folders) = ask {
            if let Some(first) = folders.first() {
                args.extend(["--cd".to_string(), first.to_string_lossy().into_owned()]);
            }
        }
        args.push("-".into());
        Some(OneShot { program, args, env: profile.env_vars(), answer: Answer::Printed })
    }
}

/// The rollout file of a session, by the id at the end of its name. The
/// folders are by day; once found it is remembered.
fn find_rollout(sessions: &Path, id: &str) -> Option<PathBuf> {
    use std::{collections::HashMap, sync::Mutex};
    static FOUND: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);
    static MISSED: Mutex<Option<HashMap<String, std::time::Instant>>> = Mutex::new(None);
    if let Some(path) = FOUND.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|found| found.get(id)).filter(|p| p.is_file()) {
        return Some(path.clone());
    }
    // Not there a moment ago: the whole tree is not walked again for a while.
    const AGAIN: std::time::Duration = std::time::Duration::from_secs(120);
    if MISSED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|missed| missed.get(id)).is_some_and(|at| at.elapsed() < AGAIN) {
        return None;
    }
    let suffix = format!("{id}.jsonl");
    let mut dirs = vec![sessions.to_path_buf()];
    let mut found = None;
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                dirs.push(path);
            } else if name.starts_with("rollout-") && name.ends_with(&suffix) {
                found = Some(path);
            }
        }
        if found.is_some() {
            break;
        }
    }
    let Some(found) = found else {
        let mut missed = MISSED.lock().unwrap_or_else(|e| e.into_inner());
        let missed = missed.get_or_insert_with(HashMap::new);
        if missed.len() > 256 {
            missed.clear();
        }
        missed.insert(id.to_string(), std::time::Instant::now());
        return None;
    };
    let mut known = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    if known.len() > 256 {
        known.clear();
    }
    known.insert(id.to_string(), found.clone());
    Some(found)
}

/// What a session used, from its `token_count` events: the totals of the
/// last, the context of the latest turn, and what the last day took. Kept
/// for each rollout with where it was read to: a long session's rollout is
/// many megabytes, and only what was written since is read.
#[derive(Default, Clone)]
struct Rollout {
    offset: u64,
    usage: crate::usage::Usage,
    seen: bool,
    /// What each count added, and when: for the last day's share.
    spent: Vec<(u64, u64)>,
    before: u64,
}

impl Rollout {
    fn take(&mut self, line: &[u8]) {
        let has = |word: &[u8]| line.windows(word.len()).any(|w| w == word);
        let plan = has(b"update_plan") || has(b"plan_update");
        if !has(b"token_count") && !has(b"turn_context") && !plan {
            return;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { return };
        let payload = &v["payload"];
        if plan {
            if let Some(steps) = plan_of_line(&v) {
                self.usage.plan = Some(steps);
            }
            return;
        }
        let usage = &mut self.usage;
        if v["type"] == "turn_context" {
            if let Some(model) = payload["model"].as_str() {
                usage.model = model.to_string();
            }
            return;
        }
        if v["type"] != "event_msg" || payload["type"] != "token_count" {
            return;
        }
        let at = v["timestamp"].as_str().and_then(crate::usage::epoch).unwrap_or(0);
        let limits = limits_of(&payload["rate_limits"], at);
        if !limits.is_empty() {
            usage.limits = limits;
            usage.limits_at = at;
        }
        if !payload["info"].is_object() {
            return;
        }
        self.seen = true;
        let info = &payload["info"];
        let n = |u: &serde_json::Value, key: &str| u[key].as_u64().unwrap_or(0);
        let total = &info["total_token_usage"];
        let cached = n(total, "cached_input_tokens");
        usage.input = n(total, "input_tokens").saturating_sub(cached);
        usage.cache_read = cached;
        usage.output = n(total, "output_tokens");
        let spent = usage.input + usage.output;
        self.spent.push((at, spent.saturating_sub(self.before)));
        self.before = spent;
        usage.answers += 1;
        usage.context = n(&info["last_token_usage"], "input_tokens");
        if let Some(window) = info["model_context_window"].as_u64() {
            usage.window = window;
        }
    }

    fn now(&mut self) -> Option<crate::usage::Usage> {
        let day_ago = crate::state::now().saturating_sub(86_400);
        // What is older than a day counts no more, and is not kept.
        self.spent.retain(|(at, _)| *at >= day_ago);
        let mut usage = self.usage.clone();
        usage.recent = self.spent.iter().map(|(_, n)| n).sum();
        // A second past the day: by then it is out of it (`retain` above keeps what is a day old to the second).
        usage.recent_ages = self.spent.iter().map(|(at, _)| at + 86_401).min().unwrap_or(0);
        (self.seen || usage.plan.is_some()).then_some(usage)
    }
}

/// A plan's limits as Codex records them with its counts (`primary`, the
/// five hours, and `secondary`, the week; each `used_percent`,
/// `window_minutes`, `resets_at`; before, `resets_in_seconds` from the
/// count, `at`), named by their window.
fn limits_of(v: &serde_json::Value, at: u64) -> Vec<crate::meter::Limit> {
    ["primary", "secondary"]
        .into_iter()
        .filter_map(|key| {
            let window = &v[key];
            let used = window["used_percent"].as_f64()? as f32;
            let name = match window["window_minutes"].as_u64() {
                Some(m) if m > 0 && m % 1440 == 0 => format!("{}d", m / 1440),
                Some(m) if m > 0 && m % 60 == 0 => format!("{}h", m / 60),
                Some(m) if m > 0 => format!("{m}m"),
                _ => key.to_string(),
            };
            let resets = window["resets_at"].as_f64().map(|t| t as u64).or_else(|| window["resets_in_seconds"].as_u64().filter(|_| at > 0).map(|s| at + s));
            Some(crate::meter::Limit { name, used, resets: resets.unwrap_or(0) })
        })
        .collect()
}

/// The plan of a rollout's line, when it gives one: the update_plan call
/// the model made (its arguments a JSON text: `plan`, each a `step` and its
/// `status`), or the event Codex records of it.
fn plan_of_line(v: &serde_json::Value) -> Option<Vec<(String, String)>> {
    let payload = &v["payload"];
    match (v["type"].as_str()?, payload["type"].as_str()?) {
        ("response_item", "function_call") if payload["name"] == "update_plan" => crate::task::steps::plan_of(payload["arguments"].as_str()?),
        ("event_msg", "plan_update") => crate::task::steps::plan_in(payload),
        _ => None,
    }
}

/// A whole rollout read at once: for tests.
#[cfg(test)]
pub fn rollout_usage(reader: impl std::io::BufRead) -> Option<crate::usage::Usage> {
    let mut rollout = Rollout::default();
    for line in reader.split(b'\n').map_while(Result::ok) {
        rollout.take(&line);
    }
    rollout.now()
}

/// The rollouts read lately, by path; the oldest make room.
static ROLLOUTS: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, Rollout>>> = std::sync::Mutex::new(None);
const ROLLOUTS_KEPT: usize = 48;

fn read_rollout(path: &Path) -> Option<crate::usage::Usage> {
    use std::io::{BufRead as _, Seek as _};
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut rollout = ROLLOUTS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).remove(path).unwrap_or_default();
    // Shorter than what was read: another file under the name.
    if length < rollout.offset {
        rollout = Rollout::default();
    }
    file.seek(std::io::SeekFrom::Start(rollout.offset)).ok()?;
    let mut reader = std::io::BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            // A line still being written is read again when it is whole.
            Ok(_) if line.last() != Some(&b'\n') => break,
            Ok(n) => {
                rollout.take(&line);
                rollout.offset += n as u64;
            }
        }
    }
    let usage = rollout.now();
    let mut kept = ROLLOUTS.lock().unwrap_or_else(|e| e.into_inner());
    let kept = kept.get_or_insert_with(Default::default);
    if kept.len() >= ROLLOUTS_KEPT {
        kept.clear();
    }
    kept.insert(path.to_path_buf(), rollout);
    usage
}

/// What `ideae --hook Codex <json>` hands on: a turn's end, as Claude
/// Code's Stop would say it.
#[cfg(test)]
use ideae_core::hook::codex_payload as notify_payload;

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(command: &str) -> Profile {
        Profile { id: "codex".into(), name: "Codex".into(), kind: Kind::Codex, command: command.into(), env: Default::default(), ..Default::default() }
    }

    #[test]
    fn starts_and_resumes() {
        let p = profile("codex -m o3");
        assert_eq!(Codex.command(&p, &Start::New(None), false, None), "codex -m o3");
        assert_eq!(Codex.command(&p, &Start::Resume("0199-a".into()), false, None), "codex resume 0199-a -m o3");
        assert_eq!(Codex.command(&p, &Start::Last, true, None), "codex -m o3 --sandbox workspace-write --ask-for-approval never");
        assert_eq!(Codex.command(&profile("codex resume --last"), &Start::Resume("x".into()), false, None), "codex resume --last");
        assert_eq!(Codex.command(&profile("codex --yolo"), &Start::New(None), true, None), "codex --yolo");
        let hooks = Hooks { exe: Some(PathBuf::from("/opt/ideae")), ..Default::default() };
        let with = Codex.command(&p, &Start::New(None), false, Some(&hooks));
        if cfg!(unix) {
            assert!(with.contains(r#"-c "notify=['/opt/ideae','--hook','Codex','--task=$IDEAE_TASK','--sock=$IDEAE_SOCK','--agent=$IDEAE_AGENT']""#), "{with}");
        }
        assert!(with.contains("tui.notification_method=\"osc9\""), "{with}");
    }

    #[test]
    fn one_question() {
        let shot = Codex.one_shot(&profile("codex -m o3 --yolo"), &Ask::Read(vec!["/tmp/j".into()])).unwrap();
        assert_eq!(shot.args, ["exec", "--skip-git-repo-check", "--sandbox", "read-only", "--color", "never", "--model", "o3", "--cd", "/tmp/j", "-"]);
        assert_eq!(shot.read_answer("  Keep A\n"), ("Keep A".to_string(), 0));
    }

    #[test]
    fn notify_is_a_turns_end() {
        let json = r#"{"type":"agent-turn-complete","thread-id":"0199a","turn-id":"1","cwd":"/w","input-messages":["hi"],"last-assistant-message":"Done: fixed it."}"#;
        let v = notify_payload(json).unwrap();
        assert_eq!((v["session_id"].as_str(), v["last_assistant_message"].as_str()), (Some("0199a"), Some("Done: fixed it.")));
        assert!(notify_payload(r#"{"type":"other"}"#).is_none());
    }

    #[test]
    fn usage_of_a_rollout() {
        let now = crate::usage::stamp(crate::state::now());
        let old = crate::usage::stamp(crate::state::now() - 3 * 86_400);
        let count = |at: &str, input: u64, cached: u64, output: u64, last: u64| {
            format!(r#"{{"timestamp":"{at}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{input},"cached_input_tokens":{cached},"output_tokens":{output},"reasoning_output_tokens":0,"total_tokens":0}},"last_token_usage":{{"input_tokens":{last},"cached_input_tokens":0,"output_tokens":5,"reasoning_output_tokens":0,"total_tokens":0}},"model_context_window":272000}},"rate_limits":null}}}}"#)
        };
        let text = [
            r#"{"timestamp":"x","type":"session_meta","payload":{"id":"0199a","cwd":"/w"}}"#.to_string(),
            r#"{"timestamp":"x","type":"turn_context","payload":{"model":"gpt-5-codex"}}"#.to_string(),
            count(&old, 1000, 0, 100, 1000),
            r#"{"timestamp":"x","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":12.5,"window_minutes":300,"resets_at":1800000000},"secondary":{"used_percent":40.0,"window_minutes":10080,"resets_at":1800500000}}}}"#.to_string(),
            count(&now, 5000, 3000, 300, 4000),
        ]
        .join("\n");
        let u = rollout_usage(text.as_bytes()).unwrap();
        assert_eq!((u.input, u.cache_read, u.output, u.context, u.window, u.answers), (2000, 3000, 300, 4000, 272_000, 2));
        assert_eq!(u.recent, 2300 - 1100, "the day's share");
        assert_eq!(u.model, "gpt-5-codex");
        let limits: Vec<(&str, f32, u64)> = u.limits.iter().map(|l| (l.name.as_str(), l.used, l.resets)).collect();
        assert_eq!(limits, [("5h", 12.5, 1_800_000_000), ("7d", 40., 1_800_500_000)], "a later count with none keeps them");
        assert!((u.fill() - 4000. / 272_000.).abs() < 1e-6);
        assert!(rollout_usage(&b"{}"[..]).is_none());

        // Read as it grows: only what was written since, the same sums.
        let file = std::env::temp_dir().join(format!("ideae-rollout-{}.jsonl", std::process::id()));
        let lines: Vec<&str> = text.lines().collect();
        std::fs::write(&file, format!("{}\n", lines[..3].join("\n"))).unwrap();
        assert_eq!(read_rollout(&file).map(|u| u.answers), Some(1));
        let half = format!("{}\n{}", lines[..4].join("\n"), &lines[4][..20]);
        std::fs::write(&file, &half).unwrap();
        assert_eq!(read_rollout(&file).map(|u| u.answers), Some(1), "a line half written waits");
        std::fs::write(&file, format!("{}\n", text)).unwrap();
        let grown = read_rollout(&file).unwrap();
        assert_eq!((grown.input, grown.output, grown.answers, grown.recent), (u.input, u.output, u.answers, u.recent));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_plan_is_read_from_its_rollout() {
        assert!(Codex.plan_in_transcript(), "read often while it works");
        let text = concat!(
            r#"{"timestamp":"2026-11-17T10:00:00.000Z","type":"response_item","payload":{"type":"function_call","name":"update_plan","arguments":"{\"explanation\":\"x\",\"plan\":[{\"step\":\"Read the schema\",\"status\":\"completed\"},{\"step\":\"Add the migration\",\"status\":\"in_progress\"}]}","call_id":"c1"}}"#,
            "\n",
            r#"{"timestamp":"2026-11-17T10:00:01.000Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"ls\"]}","call_id":"c2"}}"#,
            "\n",
        );
        let plan = rollout_usage(text.as_bytes()).and_then(|u| u.plan).unwrap();
        assert_eq!(plan, vec![("Read the schema".into(), "completed".into()), ("Add the migration".into(), "in_progress".into())]);
        let event = r#"{"timestamp":"2026-11-17T10:00:02.000Z","type":"event_msg","payload":{"type":"plan_update","explanation":null,"plan":[{"step":"Ship it","status":"pending"}]}}"#;
        assert_eq!(rollout_usage(event.as_bytes()).and_then(|u| u.plan), Some(vec![("Ship it".into(), "pending".into())]));
    }

    #[test]
    fn rollouts_by_id() {
        let dir = std::env::temp_dir().join(format!("ideae-codex-{}", std::process::id()));
        let day = dir.join("sessions/2026/11/17");
        std::fs::create_dir_all(&day).unwrap();
        let file = day.join("rollout-2026-11-17T10-00-00-0199aaaa-bbbb.jsonl");
        std::fs::write(&file, "{}\n").unwrap();
        let mut p = profile("codex");
        p.env.insert("CODEX_HOME".into(), dir.display().to_string());
        assert_eq!(Codex.transcript(&p, Path::new("/w"), Some("0199aaaa-bbbb")), Some(file));
        assert_eq!(Codex.transcript(&p, Path::new("/w"), Some("nope")), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
