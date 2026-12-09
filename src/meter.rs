//! Claude Code's status line: what it tells its command after each answer
//! (the model's context window, its own estimate of the session's cost, a
//! subscription's limits), kept for the window by session. ideae's command
//! is in the `--settings` file with the hooks (agent.rs), which puts it over
//! the user's own status line: that one is run in its place, with the same
//! input, and what it prints is printed.

use std::{
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A limit of the account: its window ("5h", "7d", "spend"), how much of it
/// is used (0 to 100, more once over), and when it starts again (seconds
/// since 1970, 0: not told).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limit {
    pub name: String,
    pub used: f32,
    pub resets: u64,
}

impl Limit {
    /// Whether it no longer holds at `now`, told at `at`: its reset passed,
    /// or with none told, its whole window gone by since.
    pub fn stale(&self, at: u64, now: u64) -> bool {
        if self.resets > 0 {
            return self.resets <= now;
        }
        let window = match self.name.as_str() {
            "5h" => 5 * 3600,
            "7d" => 7 * 86_400,
            _ => 86_400,
        };
        at + window <= now
    }
}

/// What a session's status line was last told.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meter {
    /// When it was told.
    pub at: u64,
    pub model: String,
    /// The context window of the model, as the account has it.
    pub window: u64,
    /// The session's cost in USD, as the agent estimates it.
    pub cost: Option<f64>,
    pub limits: Vec<Limit>,
}

/// Where the meters are: next to the hooks file, which outlives a run.
pub fn dir() -> PathBuf {
    let kept = if cfg!(target_os = "macos") { crate::state::state_dir() } else { crate::state::runtime_dir() };
    kept.join("meters")
}

/// A session id as a file name, or None when it is not one.
fn file_of(dir: &Path, session: &str) -> Option<PathBuf> {
    let fits = !session.is_empty() && session.len() <= 128 && session.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    fits.then(|| dir.join(format!("{session}.json")))
}

/// The meter of a Claude Code session, by its transcript (`<session>.jsonl`).
pub fn file(transcript: &Path) -> Option<PathBuf> {
    file_of(&dir(), &transcript.file_stem()?.to_string_lossy())
}

/// The meter and when it was written. Not for the UI thread.
pub fn read(file: &Path) -> Option<(Meter, SystemTime)> {
    let written = std::fs::metadata(file).and_then(|m| m.modified()).ok()?;
    let meter = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    Some((meter, written))
}

/// A session's usage with what its status line told, when it told: the
/// window is then the account's, not guessed.
pub fn apply(mut usage: crate::usage::Usage, transcript: &Path) -> crate::usage::Usage {
    let Some((meter, _)) = file(transcript).and_then(|file| read(&file)) else { return usage };
    if meter.window > 0 {
        usage.window = meter.window;
    }
    usage.cost = meter.cost;
    usage.limits = meter.limits;
    usage.limits_at = meter.at;
    usage
}

/// What the status line's input tells, as a meter, and the session's id.
pub fn of_status(v: &Value, now: u64) -> Option<(String, Meter)> {
    let session = v["session_id"].as_str()?.to_string();
    let limits = [("five_hour", "5h"), ("seven_day", "7d"), ("spend_limit", "spend")]
        .into_iter()
        .filter_map(|(key, name)| {
            let window = &v["rate_limits"][key];
            Some(Limit { name: name.into(), used: window["used_percentage"].as_f64()? as f32, resets: window["resets_at"].as_f64().map_or(0, |at| at as u64) })
        })
        .collect();
    let meter = Meter {
        at: now,
        model: v["model"]["id"].as_str().unwrap_or_default().to_string(),
        window: v["context_window"]["context_window_size"].as_u64().unwrap_or(0),
        cost: v["cost"]["total_cost_usd"].as_f64(),
        limits,
    };
    Some((session, meter))
}

/// Claude Code's own folder: `CLAUDE_CONFIG_DIR`, else `~/.claude`.
pub fn claude_config() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| home.map(|h| h.join(".claude")))
}

fn status_line_in(file: &Path) -> Option<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    v.get("statusLine").cloned()
}

/// Whether a status line is ideae's own: not to be run from itself.
fn is_ours(command: &str) -> bool {
    command.contains("--statusline --dir=") || command.contains("--statusline \"--dir=")
}

/// The user's own status line for a project, as Claude Code would take it
/// without ours: the project's local settings over its shared ones over the
/// user's.
pub fn users_line(project: Option<&Path>) -> Option<String> {
    let mut files: Vec<PathBuf> = project.map(|p| vec![p.join(".claude/settings.local.json"), p.join(".claude/settings.json")]).unwrap_or_default();
    files.extend(claude_config().map(|c| c.join("settings.json")));
    let read: Vec<Value> = files.iter().filter_map(|file| serde_json::from_slice(&std::fs::read(file).ok()?).ok()).collect();
    // Turned off with the hooks: Claude Code would run no line of these.
    if read.iter().any(|v| v["disableAllHooks"] == true) {
        return None;
    }
    let line = read.iter().find_map(|v| v.get("statusLine"))?;
    line["command"].as_str().filter(|c| !c.trim().is_empty() && !is_ours(c)).map(str::to_string)
}

/// The status line entry of the `--settings` file: ideae's command, with the
/// spacing and refresh of the user's own.
pub fn settings_entry(exe: &Path) -> Value {
    let dir = dir().display().to_string();
    let command = if cfg!(windows) {
        format!("\"{}\" --statusline \"--dir={}\"", exe.display().to_string().replace('\\', "/"), dir.replace('\\', "/"))
    } else {
        let quote = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        format!("{} --statusline --dir={}", quote(&exe.display().to_string()), quote(&dir))
    };
    let mut entry = json!({ "type": "command", "command": command });
    if let Some(users) = claude_config().and_then(|c| status_line_in(&c.join("settings.json"))) {
        for key in ["padding", "refreshInterval", "hideVimModeIndicator"] {
            if let Some(value) = users.get(key) {
                entry[key] = value.clone();
            }
        }
    }
    entry
}

/// Meters of sessions not told about for a week go.
pub fn clean() {
    let Ok(entries) = std::fs::read_dir(dir()) else { return };
    let week = std::time::Duration::from_secs(7 * 86_400);
    for entry in entries.flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > week);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `ideae --statusline --dir=<meters>`: run by Claude Code with the status
/// line's input on stdin. Keeps the meter, then prints what the user's own
/// status line prints, and exits as it does. Never fails the agent.
pub fn run(args: &[String]) -> i32 {
    let mut input = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut input);
    let v: Value = serde_json::from_slice(&input).unwrap_or_default();
    let dir = args.iter().find_map(|a| a.strip_prefix("--dir=")).filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(dir);
    if let Some((session, meter)) = of_status(&v, crate::state::now()) {
        if let Some(file) = file_of(&dir, &session) {
            let _ = std::fs::create_dir_all(&dir);
            let partial = file.with_extension(format!("json.{}", std::process::id()));
            if std::fs::write(&partial, serde_json::to_vec(&meter).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(&partial, &file);
            }
        }
    }
    let project = v["workspace"]["project_dir"].as_str().or_else(|| v["cwd"].as_str()).map(PathBuf::from);
    let Some(command) = users_line(project.as_deref()) else {
        // Claude Code keeps the line's row: with none of the user's, what ideae was told fills it.
        let line = default_line(&v);
        if !line.is_empty() {
            println!("\x1b[2m{line}\x1b[0m");
        }
        return 0;
    };
    let mut shell = shell(&command);
    if let Some(cwd) = v["cwd"].as_str().map(Path::new).filter(|p| p.is_dir()) {
        shell.current_dir(cwd);
    }
    let Ok(mut child) = shell.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn() else { return 0 };
    // Written from a thread: a line that prints before it reads all would otherwise wait on us.
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let Ok(out) = child.wait_with_output() else { return 0 };
    let _ = std::io::stdout().write_all(&out.stdout);
    let _ = std::io::stdout().flush();
    out.status.code().unwrap_or(0)
}

/// A shell for the user's line, as Claude Code runs it: sh, or on Windows
/// Git Bash when there is one, else PowerShell.
fn shell(command: &str) -> std::process::Command {
    if cfg!(windows) {
        if let Some(bash) = git_bash() {
            let mut c = crate::procs::command(bash);
            c.args(["-c", command]);
            c
        } else {
            let mut c = crate::procs::command("powershell");
            c.args(["-NoProfile", "-Command", command]);
            c
        }
    } else {
        let mut c = crate::procs::command("sh");
        c.args(["-c", command]);
        c
    }
}

/// The line shown when the user has none of their own: the model, how full
/// its context is, what the session cost, the plan's limits.
pub fn default_line(v: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(name) = v["model"]["display_name"].as_str().filter(|n| !n.is_empty()) {
        parts.push(name.to_string());
    }
    let window = v["context_window"]["context_window_size"].as_u64().unwrap_or(0);
    let now = &v["context_window"]["current_usage"];
    let n = |key: &str| now[key].as_u64().unwrap_or(0);
    let context = match n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens") {
        0 => v["context_window"]["total_input_tokens"].as_u64().unwrap_or(0),
        held => held,
    };
    if window > 0 && context > 0 {
        let size = if window % 1_000_000 == 0 { format!("{}M", window / 1_000_000) } else { format!("{}k", window / 1000) };
        parts.push(format!("context {}% of {size}", (context * 100 / window).min(100)));
    }
    if let Some(usd) = v["cost"]["total_cost_usd"].as_f64().filter(|c| *c > 0.) {
        parts.push(format!("${usd:.2}"));
    }
    if let Some((_, meter)) = of_status(v, 0) {
        parts.extend(meter.limits.iter().map(|l| format!("{} {:.0}%", l.name, l.used)));
    }
    parts.join(" · ")
}

/// Git Bash, as Claude Code finds it: `CLAUDE_CODE_GIT_BASH_PATH`, else the
/// bash beside git; never WSL's in System32.
fn git_bash() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(path);
    }
    let git = crate::procs::which("git")?;
    // `Git\cmd\git.exe` or `Git\bin\git.exe`: bash is in `Git\bin`.
    let root = git.parent()?.parent()?;
    Some(root.join("bin").join("bash.exe")).filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_status_line_tells() {
        let v = json!({
            "session_id": "s-1",
            "model": { "id": "claude-opus-5-5" },
            "cost": { "total_cost_usd": 1.5 },
            "context_window": { "context_window_size": 1_000_000, "total_input_tokens": 1200 },
            "rate_limits": { "five_hour": { "used_percentage": 23.5, "resets_at": 1_738_425_600 }, "seven_day": { "used_percentage": 41 } }
        });
        let (session, meter) = of_status(&v, 7).unwrap();
        assert_eq!(session, "s-1");
        assert_eq!((meter.at, meter.model.as_str(), meter.window, meter.cost), (7, "claude-opus-5-5", 1_000_000, Some(1.5)));
        assert_eq!(meter.limits, [Limit { name: "5h".into(), used: 23.5, resets: 1_738_425_600 }, Limit { name: "7d".into(), used: 41., resets: 0 }]);
        let (_, bare) = of_status(&json!({ "session_id": "s-2" }), 0).unwrap();
        assert_eq!((bare.window, bare.cost, bare.limits.len()), (0, None, 0), "an API key's session: no limits, nothing guessed");
        assert!(of_status(&json!({}), 0).is_none());
    }

    #[test]
    fn the_line_of_one_who_has_none() {
        let v = json!({
            "session_id": "s-1",
            "model": { "id": "claude-opus-5-5", "display_name": "Opus" },
            "cost": { "total_cost_usd": 7.4219 },
            "context_window": { "context_window_size": 1_000_000, "total_input_tokens": 1, "current_usage": { "input_tokens": 2000, "cache_creation_input_tokens": 8000, "cache_read_input_tokens": 260_000, "output_tokens": 50 } },
            "rate_limits": { "seven_day": { "used_percentage": 8, "resets_at": 1 } }
        });
        assert_eq!(default_line(&v), "Opus · context 27% of 1M · $7.42 · 7d 8%");
        let first = json!({ "session_id": "s", "model": { "display_name": "Sonnet" }, "context_window": { "context_window_size": 200_000, "current_usage": null } });
        assert_eq!(default_line(&first), "Sonnet", "before the first answer: nothing to count");
    }

    #[test]
    fn a_limit_holds_until_it_starts_again() {
        let limit = |name: &str, resets: u64| Limit { name: name.into(), used: 50., resets };
        assert!(!limit("5h", 100).stale(0, 99) && limit("5h", 100).stale(0, 100));
        assert!(!limit("5h", 0).stale(1000, 1000 + 5 * 3600 - 1), "none told: its window from when it was told");
        assert!(limit("5h", 0).stale(1000, 1000 + 5 * 3600));
        assert!(!limit("7d", 0).stale(0, 6 * 86_400));
    }

    #[test]
    fn a_session_id_is_a_file_name_or_nothing() {
        let dir = Path::new("/m");
        assert_eq!(file_of(dir, "1f0c-aa_b"), Some(dir.join("1f0c-aa_b.json")));
        assert_eq!(file_of(dir, "../x"), None);
        assert_eq!(file_of(dir, ""), None);
    }

    #[test]
    fn the_users_own_line_and_not_ours() {
        let root = std::env::temp_dir().join(format!("ideae-meter-{}", std::process::id()));
        let project = root.join("p");
        std::fs::create_dir_all(project.join(".claude")).unwrap();
        std::fs::write(project.join(".claude/settings.json"), r#"{"statusLine":{"type":"command","command":"echo shared"}}"#).unwrap();
        assert_eq!(users_line(Some(&project)).as_deref(), Some("echo shared"));
        std::fs::write(project.join(".claude/settings.local.json"), r#"{"statusLine":{"type":"command","command":"echo local"}}"#).unwrap();
        assert_eq!(users_line(Some(&project)).as_deref(), Some("echo local"), "the local settings over the shared");
        std::fs::write(project.join(".claude/settings.local.json"), r#"{"statusLine":{"type":"command","command":"'/x/ideae' --statusline --dir=/m"}}"#).unwrap();
        assert_eq!(users_line(Some(&project)), None, "ours is never run from itself");
        std::fs::write(project.join(".claude/settings.local.json"), r#"{"statusLine":{"type":"command","command":"ccline --statusline"}}"#).unwrap();
        assert_eq!(users_line(Some(&project)).as_deref(), Some("ccline --statusline"), "another's with a flag of the name");
        std::fs::write(project.join(".claude/settings.json"), r#"{"disableAllHooks":true,"statusLine":{"type":"command","command":"echo shared"}}"#).unwrap();
        assert_eq!(users_line(Some(&project)), None, "turned off with the hooks");
        let _ = std::fs::remove_dir_all(root);
    }
}
