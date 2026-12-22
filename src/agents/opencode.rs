//! OpenCode, 1.x and 2.x, from its source (github.com/anomalyco/opencode,
//! v1.19.6 and v2.6.6) and tried live, both. A task's command is written
//! here as 1.x takes it and started through `ideae --opencode`
//! (core/src/opencode.rs), which asks the program its version where it
//! runs and puts the command as 2.x does: a server of the task's own
//! (`--standalone`), the model in its config, a fork by its API.
//! - Plugins see the server's events. The app's (opencode_plugin.js, a
//!   folder: 2.x takes no file) is added for the session with
//!   `OPENCODE_CONFIG_CONTENT='{"plugin":["file://…"]}'`, which merges with
//!   the user's config; their files stay as they are, and 2.x reads the key
//!   of 1.x too. A profile that sets that variable itself keeps it, and
//!   then reports nothing.
//!   1.x (opencode/src/plugin/index.ts) calls its `server()`:
//!   `session.status` busy/idle, `permission.asked`, `question.asked`,
//!   `todo.updated` (the whole list), `session.created` with
//!   `info.parentID` for a subagent's.
//!   2.x (packages/schema/src/session-event.ts, form.ts, permission.ts)
//!   calls its `setup(ctx)`: `session.execution.started` and `.succeeded`,
//!   `.failed`, `.interrupted`; `permission.asked`, `form.created` (its
//!   questions are forms); the todo list in what `todowrite` gives back. Its
//!   subagents always work in the background: the turn that started them
//!   ends, and what they report begins another.
//! - Session ids (`ses_…`): `--session <id>` resumes one, `--continue` the
//!   latest. 2.x makes a session of an id it does not know, 1.x refuses it;
//!   which one runs is not known here, and a fork's id is OpenCode's to
//!   give, so none is chosen: the plugin tells it at the first prompt.
//! - `--auto` answers its permission questions.
//! - Sessions are kept in SQLite (opencode.db): what they used is not read.
//! - `opencode run` prints the answer's text on stdout; questions of
//!   permission are refused there.

use super::*;

pub struct OpenCode;

const CONTENT_ENV: &str = "OPENCODE_CONFIG_CONTENT";

/// The plugin: each event of the session in this folder runs `ideae --hook`
/// with what Claude Code's hooks would say. A session another started
/// (`parentID`: its `task` tool, 2.x's `subagent`) is a subagent's: its
/// events are told as a subagent's of the session at the top, and what it
/// says and does is written to `opencode-children/opencode-<session>.jsonl`
/// beside the plugin's folder (core/src/children/opencode.rs reads it).
/// `folder` is where [`write_plugin`] or its like puts it, as [`INDEX`].
pub fn plugin_source(exe: &Path, folder: &Path) -> String {
    let word = |path: &Path| serde_json::to_string(&path.display().to_string()).unwrap_or_default();
    include_str!("opencode_plugin.js").replace("\"__EXE__\"", &word(exe)).replace("\"__CHILDREN__\"", &word(&children_dir(folder).unwrap_or_default()))
}

/// The plugin's file in its folder: 2.x takes no plugin that is a file.
pub const INDEX: &str = "index.js";

/// Writes the plugin, unless it is there as it is: 2.x watches its folder,
/// and an agent at work would load it again at each start of the app.
pub fn write_plugin(exe: &Path, folder: &Path) -> std::io::Result<()> {
    let (file, source) = (folder.join(INDEX), plugin_source(exe, folder));
    if std::fs::read_to_string(&file).is_ok_and(|now| now == source) {
        return Ok(());
    }
    std::fs::create_dir_all(folder)?;
    ideae_core::fsx::write_atomic(&file, source.as_bytes())
}

/// A shell line parted at its last command: what is before it, and it.
/// None of a line whose end cannot be told so (a group, a loop, a quote
/// left open): it is left as it is.
fn last_command(line: &str) -> Option<(&str, &str)> {
    let (mut quote, mut from, mut depth, mut before) = (None, 0, 0usize, ' ');
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match (quote, c) {
            (Some(q), c) if q == c => quote = None,
            // A Windows path has backslashes; its shell escapes otherwise.
            (None | Some('"'), '\\') if !cfg!(windows) => {
                chars.next();
            }
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.checked_sub(1)?,
            // `2>&1`, `&>file`, `>|file`: where it writes, no other command.
            (None, '&' | '|') if before == '>' => {}
            (None, '&') if chars.peek().is_some_and(|(_, next)| *next == '>') => {}
            (None, ';' | '|' | '&' | '\n') if depth == 0 => from = at + 1,
            _ => {}
        }
        before = c;
    }
    if quote.is_some() || depth > 0 {
        return None;
    }
    let mut last = line.split_at(from).1.trim_start();
    // The shell's own words before a command stay the shell's.
    while let Some((_, rest)) = last.split_once(char::is_whitespace).filter(|(w, _)| !cfg!(windows) && matches!(*w, "exec" | "command" | "time" | "noglob" | "nocorrect")) {
        last = rest.trim_start();
        if last.starts_with('-') {
            return None;
        }
    }
    let groups = matches!(last.split_whitespace().next()?, "{" | "}" | "[[" | "if" | "then" | "else" | "fi" | "for" | "while" | "until" | "do" | "done" | "case" | "esac" | "eval" | "source" | "." | "builtin");
    (!groups && !last.starts_with(['(', ')', '#'])).then(|| line.split_at(line.len() - last.len()))
}

/// The words of a command, as this system's shell reads them.
fn words(command: &str) -> Option<Vec<String>> {
    if cfg!(windows) { windows_words(command) } else { ideae_core::shell::words(command) }
}

/// PowerShell's: a backslash is a path's.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn windows_words(command: &str) -> Option<Vec<String>> {
    let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for c in command.chars() {
        match (quote, c) {
            (None | Some('"'), '$' | '`') => return None,
            (Some(q), c) if q == c => quote = None,
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, c) if c.is_whitespace() => words.extend(word.take()),
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Some(words)
}

/// ideae's MCP server as OpenCode's config names one, 1.x's way, which 2.x
/// takes too: over HTTP where the daemon serves it, its address and token
/// from the terminal's variables. `timeout` is one for everything: a
/// check or a wait for another agent takes minutes. What only 2.x knows is
/// added where its version is (core/src/opencode.rs).
fn mcp_server(hooks: &Hooks) -> Option<serde_json::Value> {
    let given = hooks.claude_mcp.as_ref()?;
    let mut server = if hooks.claude_mcp_http.as_ref() == Some(given) {
        let http = &ideae_core::mcp::http::claude_config()["mcpServers"]["ideae"];
        // Claude Code's `${NAME}` and `${NAME:-}`, here `{env:NAME}`.
        let named = |v: &serde_json::Value| v.as_str().unwrap_or_default().replace(":-}", "}").replace("${", "{env:");
        let headers: serde_json::Map<_, _> = http["headers"].as_object()?.iter().map(|(k, v)| (k.clone(), named(v).into())).collect();
        serde_json::json!({ "type": "remote", "url": named(&http["url"]), "headers": headers, "oauth": false })
    } else {
        serde_json::json!({ "type": "local", "command": [hooks.exe.as_ref()?, "--mcp"] })
    };
    server["timeout"] = 660_000.into();
    Some(server)
}

/// What the answers in the plugin's file used. An answer is counted once,
/// however often written; the session's own totals (2.x) stand over their
/// sum, the file being younger than the session at times.
fn usage_of(text: &str, now: u64) -> Option<crate::usage::Usage> {
    let mut usage = crate::usage::Usage::default();
    let mut answers = std::collections::BTreeMap::new();
    let n = |v: &serde_json::Value| v.as_u64().unwrap_or(0);
    let of = |t: &serde_json::Value| (n(&t["input"]) + n(&t["cache"]["write"]), n(&t["cache"]["read"]), n(&t["output"]) + n(&t["reasoning"]));
    let (mut total, mut cost) = (None, 0.);
    for line in text.lines().filter(|l| l.starts_with(r#"{"type":"message""#)) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let info = &v["info"];
        let used = of(&info["tokens"]);
        // One that failed tells of none.
        if used == (0, 0, 0) {
            continue;
        }
        let at = info["at"].as_u64().or(info["time"]["completed"].as_u64().map(|ms| ms / 1000)).unwrap_or(0);
        let each = info["cost"].as_f64().unwrap_or(0.);
        answers.insert(info["id"].as_str().unwrap_or_default().to_string(), (used, at, each));
        usage.model = info["modelID"].as_str().unwrap_or_default().to_string();
        usage.context = used.0 + used.1 + used.2;
        usage.window = n(&info["window"]);
        total = info["total"]["tokens"].is_object().then(|| (of(&info["total"]["tokens"]), info["total"]["cost"].as_f64()));
    }
    if answers.is_empty() {
        return None;
    }
    usage.answers = answers.len() as u32;
    let day_ago = now.saturating_sub(86_400);
    for ((input, read, output), at, each) in answers.into_values() {
        usage.input += input;
        usage.cache_read += read;
        usage.output += output;
        cost += each;
        if at >= day_ago {
            usage.recent += input + output;
            usage.recent_ages = if usage.recent_ages == 0 { at + 86_401 } else { usage.recent_ages.min(at + 86_401) };
        }
    }
    if let Some(((input, read, output), all)) = total {
        (usage.input, usage.cache_read, usage.output) = (input, read, output);
        cost = all.unwrap_or(cost);
    }
    // None of a model it has no price for: not "$0.00".
    usage.cost = Some(cost).filter(|c| *c > 0.);
    Some(usage)
}

fn children_dir(folder: &Path) -> Option<PathBuf> {
    folder.parent().map(|d| d.join("opencode-children"))
}

/// What the plugin wrote of child sessions, beside its file: those not
/// written to for a fortnight go.
pub fn clean_children(plugin: &Path) {
    let Some(dir) = children_dir(plugin) else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(14 * 86_400);
    for e in entries.flatten() {
        if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < old) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

impl Adapter for OpenCode {
    /// Its sessions stay in its own database, which an archive leaves be.
    fn resumes(&self) -> bool {
        true
    }

    fn command(&self, profile: &Profile, start: &Start, unasked: bool, hooks: Option<&Hooks>) -> String {
        let cmd = profile.command.trim();
        let mut line = if cmd.is_empty() { "opencode" } else { cmd }.to_string();
        if unasked && !has_flag(&line, &["--auto", "--yolo", "--dangerously-skip-permissions"]) {
            line.push_str(" --auto");
        }
        if has_flag(&line, &["-s", "--session", "-c", "--continue", "--fork"]) {
            return Self::started(&line, hooks);
        }
        let line = match start {
            Start::Resume(id) => format!("{line} --session {id}"),
            Start::Last => format!("{line} --continue"),
            Start::New(_) => line,
            Start::Fork { from, .. } => format!("{line} --session {from} --fork"),
        };
        Self::started(&line, hooks)
    }

    fn forks(&self) -> bool {
        true
    }

    fn env(&self, profile: &Profile, hooks: Option<&Hooks>) -> Vec<(String, String)> {
        if Self::keeps_users_config(profile) {
            return Vec::new();
        }
        let Some(folder) = hooks.and_then(|h| h.opencode_plugin.as_ref()) else { return Vec::new() };
        let path = if cfg!(windows) { format!("/{}", folder.display().to_string().replace('\\', "/")) } else { folder.display().to_string() };
        // A URL: a space of the path ("Application Support") is not one as it is.
        let mut url = String::from("file://");
        for byte in path.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => url.push(byte as char),
                _ => url.push_str(&format!("%{byte:02X}")),
            }
        }
        let mut config = serde_json::json!({ "plugin": [url] });
        if let Some(server) = hooks.and_then(mcp_server) {
            config["mcp"] = serde_json::json!({ "ideae": server });
        }
        vec![(CONTENT_ENV.into(), config.to_string())]
    }

    fn events(&self) -> Events {
        Events::All
    }

    fn takes_mcp(&self, hooks: Option<&Hooks>) -> bool {
        hooks.is_some_and(|h| h.claude_mcp.is_some())
    }

    fn tells_usage(&self) -> bool {
        true
    }

    /// What the plugin wrote of the session: what was said, and what each
    /// answer used. Its own database is not read.
    fn transcript(&self, _: &Profile, _: &Path, session: Option<&str>) -> Option<PathBuf> {
        let id = session.filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))?;
        let file = children_dir(&crate::agents::hooks()?.opencode_plugin?)?.join(format!("opencode-{id}.jsonl"));
        file.is_file().then_some(file)
    }

    fn usage(&self, transcript: &Path) -> Option<crate::usage::Usage> {
        usage_of(&std::fs::read_to_string(transcript).ok()?, crate::state::now())
    }

    fn last_answer(&self, transcript: &Path) -> Option<String> {
        let text = std::fs::read_to_string(transcript).ok()?;
        text.lines().rev().filter(|l| l.contains(r#""role":"assistant""#)).find_map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).ok()?;
            (v["part"]["type"] == "text").then(|| v["part"]["text"].as_str().map(|t| t.trim().to_string()))?.filter(|t| !t.is_empty())
        })
    }

    /// Asks before it changes a file or runs a command.
    fn aside_env(&self, profile: &Profile, hooks: Option<&Hooks>) -> Vec<(String, String)> {
        let mut env = self.env(profile, hooks);
        for (_, value) in env.iter_mut().filter(|(key, _)| key == CONTENT_ENV) {
            if let Ok(mut config) = serde_json::from_str::<serde_json::Value>(value) {
                config["permission"] = serde_json::json!({ "edit": "ask", "bash": "ask" });
                *value = config.to_string();
            }
        }
        env
    }

    fn one_shot(&self, profile: &Profile, ask: &Ask) -> Option<OneShot> {
        Self::asked_once(profile, ask, crate::agents::hooks().and_then(|h| h.exe))
    }
}

impl OpenCode {
    /// `exe`: ideae, which puts the command as its version takes it.
    fn asked_once(profile: &Profile, ask: &Ask, exe: Option<PathBuf>) -> Option<OneShot> {
        let mut words = last_command(&profile.command).and_then(|(_, last)| words(last)).unwrap_or_else(|| vec![program(&profile.command).to_string()]);
        // `A=1 opencode`: the launcher sets them; `env … opencode`: all of it is the program.
        let vars = words.iter().take_while(|w| w.split_once('=').is_some_and(|(name, _)| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))).count();
        if exe.is_none() {
            words.drain(..vars);
        }
        let vars = if exe.is_none() { 0 } else { vars };
        words.truncate(vars + ideae_core::opencode::program_len(&words[vars..]));
        if words.len() == vars {
            words.push("opencode".into());
        }
        let mut args: Vec<String> = vec!["run".into()];
        if let Some(model) = flag_value(&profile.command, &["-m", "--model"]) {
            args.extend(["--model".to_string(), model.to_string()]);
        }
        if let Ask::Read(folders) = ask {
            if let Some(first) = folders.first() {
                args.extend(["--dir".to_string(), first.to_string_lossy().into_owned()]);
            }
        }
        args.push("Answer the request given on standard input.".into());
        // It answers, and changes nothing; what it reads may be outside its folder.
        let mut env = profile.env_vars();
        if !Self::keeps_users_config(profile) {
            env.push((CONTENT_ENV.into(), serde_json::json!({ "permission": { "edit": "deny", "bash": "deny", "external_directory": "allow" } }).to_string()));
        }
        // As its version takes it, as a task's.
        let program = match exe {
            Some(exe) => {
                words.insert(0, "--opencode".into());
                exe.display().to_string()
            }
            None => words.remove(0),
        };
        args.splice(0..0, words);
        Some(OneShot { program, args, env, first: String::new(), answer: Answer::Printed })
    }

    /// The line that starts it as its version takes it (core/src/opencode.rs).
    /// Windows has no program become another: there it prints that line for
    /// the shell to run.
    fn started(line: &str, hooks: Option<&Hooks>) -> String {
        // `cd x && opencode`: what the app adds goes to the last command, so that one is OpenCode.
        let (Some(exe), Some((before, line))) = (hooks.and_then(|h| h.exe.as_ref()), last_command(line)) else { return line.to_string() };
        let exe = quote(&exe.display().to_string());
        if cfg!(windows) { format!("{before}Invoke-Expression (& {exe} --opencode {line} | Out-String)") } else { format!("{before}{exe} --opencode {line}") }
    }

    /// The profile's own setting of the variable wins over the plugin.
    pub fn keeps_users_config(profile: &Profile) -> bool {
        profile.env.contains_key(CONTENT_ENV) || std::env::var_os(CONTENT_ENV).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(command: &str) -> Profile {
        Profile { id: "oc".into(), name: "OpenCode".into(), kind: Kind::OpenCode, command: command.into(), env: Default::default(), ..Default::default() }
    }

    #[test]
    fn starts_and_resumes() {
        let p = profile("opencode -m anthropic/claude-sonnet-4");
        assert_eq!(OpenCode.command(&p, &Start::New(None), false, None), "opencode -m anthropic/claude-sonnet-4");
        assert_eq!(OpenCode.command(&p, &Start::Resume("ses_1".into()), true, None), "opencode -m anthropic/claude-sonnet-4 --auto --session ses_1");
        assert_eq!(OpenCode.command(&p, &Start::Last, false, None), "opencode -m anthropic/claude-sonnet-4 --continue");
        assert_eq!(OpenCode.command(&profile("opencode -s ses_9"), &Start::Resume("ses_1".into()), false, None), "opencode -s ses_9");
        assert_eq!(OpenCode.command(&profile(""), &Start::Fork { from: "ses_1".into(), id: None }, false, None), "opencode --session ses_1 --fork");
        if cfg!(unix) {
            let started = |line: &str| OpenCode::started(line, Some(&Hooks { exe: Some(PathBuf::from("/ideae")), ..Default::default() }));
            assert_eq!(started("cd 'é;x' && A=1 opencode"), "cd 'é;x' && '/ideae' --opencode A=1 opencode", "the last command is OpenCode");
            assert_eq!(started("opencode -m 'a|b'"), "'/ideae' --opencode opencode -m 'a|b'");
            assert_eq!(started("opencode -m $(cat m | head -1) 2>&1"), "'/ideae' --opencode opencode -m $(cat m | head -1) 2>&1");
            assert_eq!(started("cd it\\'s && exec opencode"), "cd it\\'s && exec '/ideae' --opencode opencode");
            for other in ["(cd x; opencode)", "if true; then opencode; fi", "opencode -m 'a", "opencode;", "exec -a x opencode"] {
                assert_eq!(started(other), other, "not told apart: as it is");
            }
        }
        // In the app, by way of what knows its version.
        let hooks = Hooks { exe: Some(PathBuf::from("/opt/my apps/ideae")), ..Default::default() };
        if cfg!(unix) {
            assert_eq!(OpenCode.command(&p, &Start::Resume("ses_1".into()), false, Some(&hooks)), "'/opt/my apps/ideae' --opencode opencode -m anthropic/claude-sonnet-4 --session ses_1");
        }
    }

    #[test]
    fn the_plugin_is_added_not_written_into_the_users_config() {
        let hooks = Hooks { opencode_plugin: Some(PathBuf::from("/run/ideae/hooks.opencode")), ..Default::default() };
        let env = OpenCode.env(&profile("opencode"), Some(&hooks));
        if cfg!(unix) {
            assert_eq!(env, [(CONTENT_ENV.to_string(), r#"{"plugin":["file:///run/ideae/hooks.opencode"]}"#.to_string())]);
        }
        let spaced = Hooks { opencode_plugin: Some(PathBuf::from("/data/App Support/é")), ..Default::default() };
        if cfg!(unix) {
            assert_eq!(OpenCode.env(&profile("opencode"), Some(&spaced))[0].1, r#"{"plugin":["file:///data/App%20Support/%C3%A9"]}"#);
        }
        let source = plugin_source(Path::new("/opt/ide \"ae\""), Path::new("/run/ideae/hooks.opencode"));
        assert!(source.contains(r#"const exe = "/opt/ide \"ae\"";"#), "{source}");
        assert!(source.contains(r#"const dir = "/run/ideae/opencode-children";"#) || cfg!(windows), "beside its folder, not in it");
        assert!(source.contains("\"session.status\"") && source.contains("\"session.execution.started\""));
    }

    #[test]
    fn a_windows_command_s_words() {
        assert_eq!(windows_words(r#"C:\tools\opencode.exe -m 'a b' "C:\é x\y""#).unwrap(), [r"C:\tools\opencode.exe", "-m", "a b", r"C:\é x\y"]);
        assert_eq!(windows_words("$env:OC -c"), None);
    }

    #[test]
    fn it_is_given_ideae_s_mcp_server() {
        let hooks = Hooks { opencode_plugin: Some(PathBuf::from("/run/p")), exe: Some(PathBuf::from("/ideae")), claude_mcp: Some(PathBuf::from("/run/h.mcp.json")), claude_mcp_http: None, claude_settings: None };
        let given = |hooks: &Hooks| serde_json::from_str::<serde_json::Value>(&OpenCode.env(&profile("opencode"), Some(hooks))[0].1).unwrap()["mcp"]["ideae"].clone();
        let local = given(&hooks);
        assert_eq!((local["type"].as_str(), &local["command"], local.get("codemode")), (Some("local"), &serde_json::json!(["/ideae", "--mcp"]), None));
        // The daemon's, over HTTP: its token by the variable's name, not in the config.
        let http = given(&Hooks { claude_mcp_http: hooks.claude_mcp.clone(), ..hooks.clone() });
        assert_eq!((http["type"].as_str(), http["url"].as_str()), (Some("remote"), Some("http://127.0.0.1:{env:IDEAE_MCP_PORT}/mcp")));
        assert_eq!((http["headers"]["Authorization"].as_str(), http["headers"]["X-Ideae-Agent"].as_str()), (Some("Bearer {env:IDEAE_MCP_TOKEN}"), Some("{env:IDEAE_AGENT}")));
        assert!(OpenCode.takes_mcp(Some(&hooks)) && !OpenCode.takes_mcp(Some(&Hooks::default())));
    }

    #[test]
    fn what_a_session_used() {
        let tokens = |input: u64, read: u64, output: u64| serde_json::json!({ "input": input, "output": output, "reasoning": 1, "cache": { "read": read, "write": 5 } });
        let line = |info: serde_json::Value| format!(r#"{{"type":"message","info":{info}}}"#);
        let old = line(serde_json::json!({ "id": "a", "modelID": "glm-5", "cost": 0.01, "tokens": tokens(100, 0, 9), "at": 1000 }));
        let new = line(serde_json::json!({ "id": "b", "modelID": "glm-5", "cost": 0.02, "tokens": tokens(200, 50, 19), "at": 200_000, "window": 4000 }));
        let u = usage_of(&[old.clone(), new.clone(), new.clone()].join("\n"), 200_100).unwrap();
        assert_eq!((u.answers, u.input, u.cache_read, u.output), (2, 310, 50, 30), "an answer written twice is one");
        assert_eq!((u.context, u.window(), u.recent, u.recent_ages), (275, 4000, 225, 286_401));
        assert_eq!(u.cost.map(|c| (c * 100.).round()), Some(3.));
        // The session's own totals: answers of before this file are in them.
        let all = line(serde_json::json!({ "id": "c", "modelID": "glm-5", "cost": 0, "tokens": tokens(1, 0, 1), "at": 200_050, "total": { "cost": 0, "tokens": tokens(9000, 700, 99) } }));
        let u = usage_of(&[new, all].join("\n"), 200_100).unwrap();
        assert_eq!((u.input, u.cache_read, u.output, u.cost), (9005, 700, 100, None), "no price is not a price of nothing");
        assert_eq!(usage_of("", 5), None);
    }

    /// The real OpenCode, asked once with the plugin and ideae's MCP server
    /// in its config: it takes both, and what it said and used is written.
    /// `IDEAE_LIVE_OPENCODE="opencode -m provider/model" cargo test -- --ignored a_real_opencode`
    #[cfg(unix)]
    #[test]
    #[ignore]
    fn a_real_opencode() {
        let Ok(command) = std::env::var("IDEAE_LIVE_OPENCODE") else { return eprintln!("IDEAE_LIVE_OPENCODE is not set") };
        let dir = crate::testing::fresh("opencode-live");
        let app = crate::testing::app_binary();
        let hooks = Hooks { opencode_plugin: Some(dir.join("p.opencode")), exe: Some(app.clone()), claude_mcp: Some(dir.join("mcp.json")), ..Default::default() };
        write_plugin(&app, &dir.join("p.opencode")).unwrap();
        let line = format!("{} run 'Reply with the one word: pong'", OpenCode::started(&command, Some(&hooks)));
        let out = std::process::Command::new("sh").args(["-c", &line]).current_dir(&dir).stdin(std::process::Stdio::null()).envs(OpenCode.env(&profile(&command), Some(&hooks))).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let told: Vec<PathBuf> = std::fs::read_dir(dir.join("opencode-children")).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(told.len(), 1, "{told:?}");
        let used = OpenCode.usage(&told[0]).unwrap();
        assert!(used.answers == 1 && used.context > 0 && !used.model.is_empty(), "{used:?}");
        if ideae_core::opencode::is_v2(&ideae_core::shell::words(&command).unwrap()[..1]) {
            assert!(OpenCode.last_answer(&told[0]).unwrap().to_lowercase().contains("pong"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The plugin in a real node, `driver` (its `plugin`) in OpenCode's place:
    /// what it told, in order. None: no node here.
    #[cfg(unix)]
    fn told_by(dir: &Path, driver: &str) -> Option<Vec<(String, serde_json::Value)>> {
        use std::os::unix::fs::PermissionsExt as _;
        if std::process::Command::new("node").arg("--version").output().is_err() {
            return None;
        }
        let (told, hook, folder) = (dir.join("told"), dir.join("hook"), dir.join("plugin"));
        std::fs::write(&hook, format!("#!/bin/sh\nd=$(cat)\nprintf '%s %s\\n' \"$2\" \"$d\" >> '{}'\n", told.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        write_plugin(&hook, &folder).unwrap();
        // Node goes by the name: OpenCode reads a module in either.
        std::fs::copy(folder.join(INDEX), folder.join("index.mjs")).unwrap();
        let script = dir.join("driver.mjs");
        std::fs::write(&script, format!("const plugin = (await import(process.argv[2])).default;\n{driver}")).unwrap();
        let out = std::process::Command::new("node").arg(&script).arg(folder.join("index.mjs")).env("IDEAE_SOCK", "/nowhere").env("IDEAE_TASK", "/w").output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let told = std::fs::read_to_string(&told).unwrap();
        Some(told.lines().filter_map(|l| l.split_once(' ')).map(|(e, j)| (e.to_string(), serde_json::from_str(j).unwrap())).collect())
    }

    /// 1.x: a child session is told as a subagent of the session at the
    /// top, its transcript written and read; the session's own events stay
    /// its own. No node: skipped.
    #[cfg(unix)]
    #[test]
    fn the_plugin_tells_a_child_session_as_a_subagent() {
        let dir = crate::testing::fresh("oc-plugin");
        let driver = r#"
const client = { session: { get: async ({ path: { id } }) => ({ data: { id, parentID: id === "ses_child" ? "ses_main" : undefined } }) } };
const p = await plugin.server({ client });
const e = (type, properties) => p.event({ event: { type, properties } });
await e("session.status", { sessionID: "ses_main", status: { type: "busy" } });
await e("session.created", { sessionID: "ses_child", info: { id: "ses_child", parentID: "ses_main", title: "Find the form" } });
await e("session.status", { sessionID: "ses_child", status: { type: "busy" } });
await e("todo.updated", { sessionID: "ses_child", todos: [{ content: "Its own part", status: "in_progress" }] });
await e("todo.updated", { sessionID: "ses_main", todos: [{ content: "The task's step", status: "in_progress" }] });
await e("message.updated", { sessionID: "ses_child", info: { id: "m0", sessionID: "ses_child", role: "user" } });
await e("message.part.updated", { sessionID: "ses_child", part: { id: "p0", sessionID: "ses_child", messageID: "m0", type: "text", text: "Find the form" } });
await e("message.updated", { sessionID: "ses_child", info: { id: "m1", sessionID: "ses_child", role: "assistant" } });
const tool = (status) => ({ id: "p1", sessionID: "ses_child", messageID: "m1", type: "tool", callID: "c1", tool: "read", state: { status, input: { filePath: "/w/form.ts" }, output: status === "completed" ? "ok" : undefined } });
await e("message.part.updated", { sessionID: "ses_child", part: tool("running") });
await e("message.part.updated", { sessionID: "ses_child", part: tool("running") });
await e("message.part.updated", { sessionID: "ses_child", part: tool("completed") });
await e("message.part.updated", { sessionID: "ses_child", part: { id: "p2", sessionID: "ses_child", messageID: "m1", type: "text", text: "In form.ts", time: { start: 1, end: 2 } } });
await e("message.updated", { sessionID: "ses_child", info: { id: "m1", sessionID: "ses_child", role: "assistant", modelID: "glm-5", cost: 0.02, tokens: { input: 10, output: 5, cache: { read: 0, write: 0 } }, time: { completed: 3 } } });
await e("session.status", { sessionID: "ses_child", status: { type: "idle" } });
await e("session.status", { sessionID: "ses_main", status: { type: "busy" } });
await e("permission.asked", { id: "per_1", sessionID: "ses_main", permission: "bash" });
await e("permission.replied", { requestID: "per_1", sessionID: "ses_main", reply: "once" });
await e("permission.asked", { id: "per_2", sessionID: "ses_main", permission: "edit" });
await new Promise((r) => setTimeout(r, 600));
await e("permission.replied", { requestID: "per_2", sessionID: "ses_main", reply: "once" });
await e("session.status", { sessionID: "ses_main", status: { type: "idle" } });
"#;
        let Some(events) = told_by(&dir, driver) else { return };
        let names: Vec<&str> = events.iter().map(|(e, _)| e.as_str()).collect();
        assert_eq!(names, ["UserPromptSubmit", "SubagentStart", "SubagentStart", "Plan", "PreToolUse", "PostToolUse", "SubagentStop", "Notification", "PostToolUse", "Stop"], "a turn begins once, and --auto's answer is no question: {events:?}");
        for (event, json) in &events {
            assert_eq!(json["session_id"], "ses_main", "{event}: of the session at the top");
        }
        let plan = &events.iter().find(|(e, _)| e == "Plan").unwrap().1;
        assert_eq!(plan["tool_input"]["todos"][0]["content"], "The task's step", "the session's own list, not its subagent's");
        let start = &events.iter().find(|(e, _)| e == "SubagentStart").unwrap().1;
        assert_eq!((start["agent_id"].as_str(), start["description"].as_str()), (Some("ses_child"), Some("Find the form")));
        let pre = &events.iter().find(|(e, _)| e == "PreToolUse").unwrap().1;
        assert_eq!((pre["tool_name"].as_str(), pre["tool_input"]["file_path"].as_str()), (Some("Read"), Some("/w/form.ts")));
        let stop = &events.iter().find(|(e, _)| e == "SubagentStop").unwrap().1;
        assert_eq!(stop["last_assistant_message"], "In form.ts");
        let transcript = std::path::PathBuf::from(stop["agent_transcript_path"].as_str().unwrap());
        // As node names it: macOS's /var is /private/var.
        assert_eq!(transcript.canonicalize().unwrap(), dir.join("opencode-children/opencode-ses_child.jsonl").canonicalize().unwrap());
        let mut reader = ideae_core::children::Reader::of(&transcript);
        let mut thread = ideae_core::acp::thread::Thread::default();
        for op in reader.read(&transcript).unwrap() {
            thread.apply(op);
        }
        use ideae_core::acp::thread::Entry;
        assert!(matches!(thread.entries.as_slice(), [Entry::User { .. }, Entry::Tool(t), Entry::Agent { .. }] if t.status == "completed" && t.title == "Reading form.ts"), "{:?}", thread.entries);
        assert_eq!((reader.over, (reader.usd * 100.).round()), (Some(true), 2.));
        clean_children(&dir.join("plugin"));
        assert!(transcript.exists(), "a new one stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 2.x, its events as v2.6.6 sends them: a turn that ends with a
    /// subagent at work says so, and what it reports begins one that is not
    /// the user's; a permission --auto answers is told nobody, one the user
    /// does is, and that it is answered; what comes to two folders' plugins
    /// is told once. No node: skipped.
    #[cfg(unix)]
    #[test]
    fn the_plugin_tells_what_opencode_2_does() {
        let dir = crate::testing::fresh("oc-plugin-2");
        let driver = r#"
let queues = [], n = 0;
const ctx = () => ({
  location: { directory: "/w" },
  model: { list: async () => ({ data: [{ id: "glm-5", providerID: "z", limit: { context: 9000 } }] }) },
  session: { get: async ({ sessionID }) => ({ id: sessionID, title: "Main", cost: 0.5, tokens: { input: 700, output: 30, reasoning: 0, cache: { read: 0, write: 0 } } }) },
  event: { subscribe: () => { const q = { items: [] }; queues.push(q); return (async function* () { while (true) { if (q.items.length) yield q.items.shift(); else if (q.over) return; else await new Promise((r) => (q.wake = r)); } })(); } },
});
await plugin.setup(ctx());
await plugin.setup(ctx());
const e = (type, data) => { const event = { id: "evt_" + ++n, type, data }; for (const q of queues) { q.items.push(event); q.wake?.(); } };
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const main = { sessionID: "ses_main" }, child = { sessionID: "ses_child" };
e("session.inbox.enqueued", { ...main, inboxID: "msg_0", item: { type: "user", payload: { text: "Fix the form" } } });
e("session.execution.started", main);
e("session.tool.input.started", { ...main, assistantMessageID: "m1", id: "c0", name: "todowrite" });
e("session.tool.called", { ...main, assistantMessageID: "m1", id: "c0", input: { todos: [] } });
e("session.tool.success", { ...main, assistantMessageID: "m1", id: "c0", content: [], metadata: { todos: [{ content: "Find it", status: "in_progress" }] } });
e("session.created", { ...child, parentID: "ses_main", title: "Find the form", agent: "explore" });
e("session.inbox.enqueued", { ...child, inboxID: "msg_1", item: { type: "user", payload: { text: "You are a subagent spawned by another session.\nFind the form" } } });
e("session.execution.started", child);
e("session.text.ended", { ...main, assistantMessageID: "m2", ordinal: 0, text: "Started it." });
e("session.execution.succeeded", main);
e("session.step.started", { ...child, assistantMessageID: "m3", model: { id: "glm-5", providerID: "z" } });
e("session.tool.input.started", { ...child, assistantMessageID: "m3", id: "c1", name: "shell" });
e("session.tool.called", { ...child, assistantMessageID: "m3", id: "c1", input: { command: "ls" } });
e("permission.asked", { id: "per_1", ...child, action: "shell", resources: ["ls"] });
e("permission.replied", { ...child, requestID: "per_1", reply: "once" });
e("session.tool.success", { ...child, assistantMessageID: "m3", id: "c1", content: [{ type: "text", text: "form.ts" }], metadata: { exit: 0 } });
e("session.tool.input.started", { ...child, assistantMessageID: "m3", id: "c2", name: "edit" });
e("session.tool.called", { ...child, assistantMessageID: "m3", id: "c2", input: { path: "/w/form.ts", oldString: "a", newString: "b" } });
e("permission.asked", { id: "per_2", ...child, action: "edit", resources: ["form.ts"] });
await pause(600);
e("permission.replied", { ...child, requestID: "per_2", reply: "once" });
e("session.tool.success", { ...child, assistantMessageID: "m3", id: "c2", content: [{ type: "text", text: "ok" }] });
e("session.step.ended", { ...child, assistantMessageID: "m3", cost: 0.02, tokens: { input: 10, output: 5, reasoning: 0, cache: { read: 0, write: 0 } } });
e("session.text.ended", { ...child, assistantMessageID: "m4", ordinal: 0, text: "In form.ts" });
e("session.execution.succeeded", child);
e("session.inbox.enqueued", { ...main, inboxID: "msg_2", item: { type: "synthetic", payload: { text: "<background-result kind=\"subagent\">\nIn form.ts\n</background-result>" } } });
e("session.execution.started", main);
e("form.created", { form: { id: "frm_1", ...main, title: "Questions", metadata: { kind: "question" }, fields: [{ key: "q0", title: "Which", description: "Which form?" }] } });
await pause(600);
e("form.replied", { id: "frm_1", ...main, answer: {} });
e("session.tool.input.started", { ...main, assistantMessageID: "m5", id: "c3", name: "patch" });
e("session.tool.called", { ...main, assistantMessageID: "m5", id: "c3", input: { patchText: "*** Begin Patch\n*** Update File: src/form.ts\n@@\n*** End Patch" } });
e("session.tool.success", { ...main, assistantMessageID: "m5", id: "c3", content: [] });
e("session.step.started", { ...main, assistantMessageID: "m5", model: { id: "glm-5", providerID: "z" } });
e("session.step.ended", { ...main, assistantMessageID: "m5", cost: 0.01, tokens: { input: 7, output: 3, reasoning: 0, cache: { read: 0, write: 0 } } });
e("session.retry.scheduled", { ...main, assistantMessageID: "m6", attempt: 1, error: { type: "x", message: "Rate limited" } });
e("session.execution.interrupted", { ...main, reason: "user" });
e("session.execution.started", main);
e("session.execution.failed", { ...main, error: { type: "x", message: "No credit left\nat provider" } });
await pause(50);
for (const q of queues) { q.over = true; q.wake?.(); }
"#;
        let Some(mut events) = told_by(&dir, driver) else { return };
        assert_eq!(events.remove(0).0, "SessionStart", "up, said once");
        let names: Vec<&str> = events.iter().map(|(e, _)| e.as_str()).collect();
        let expected = [
            "UserPromptSubmit", "Plan", "SubagentStart", "Stop", "PreToolUse", "PostToolUse", "PreToolUse",
            // Asked and answered with the agent's own turn over: it waits for its subagent again.
            "Notification", "PostToolUse", "Stop", "PostToolUse", "SubagentStop",
            "UserPromptSubmit", "Notification", "PostToolUse", "PreToolUse", "PostToolUse", "PreToolUse", "Stop",
            "UserPromptSubmit", "Notification",
        ];
        assert_eq!(names, expected, "{events:?}");
        assert!(events.iter().all(|(_, json)| json["session_id"] == "ses_main"), "of the session at the top");
        let sub = |at: usize| ideae_core::hook::sub_of(&events[at].0, &events[at].1);
        assert!(!sub(0).automatic && sub(12).automatic, "whose prompt it is");
        assert_eq!(events[0].1["prompt"], "Fix the form");
        assert!(ideae_core::hook::plan_of("Plan", &events[1].1).unwrap().contains("Find it"));
        for at in [3, 9] {
            let waiting = &sub(at).waiting;
            assert_eq!((waiting.len(), waiting[0].id.as_str(), waiting[0].kind.as_deref(), waiting[0].about.as_deref()), (1, "ses_child", Some("explore"), Some("Find the form")));
        }
        assert_eq!(events[3].1["last_assistant_message"], "Started it.");
        assert_eq!((events[4].1["tool_name"].as_str(), events[6].1["tool_input"]["file_path"].as_str()), (Some("Bash"), Some("/w/form.ts")));
        assert_eq!((events[7].1["notification_type"].as_str(), events[7].1["message"].as_str()), (Some("permission_prompt"), Some("OpenCode needs your permission: edit form.ts")));
        assert_eq!((events[11].1["agent_id"].as_str(), events[11].1["last_assistant_message"].as_str()), (Some("ses_child"), Some("In form.ts")));
        assert_eq!((events[13].1["notification_type"].as_str(), events[13].1["message"].as_str()), (Some("question"), Some("Which form?")));
        assert!(sub(18).waiting.is_empty(), "over");
        // Its own tools, a patch by the file it says; its provider asked again; a turn that failed is not done.
        assert_eq!((events[15].1["tool_name"].as_str(), events[15].1["tool_input"]["file_path"].as_str()), (Some("Edit"), Some("/w/src/form.ts")));
        assert_eq!(ideae_core::hook::activity(&events[15].1).as_deref(), Some("Editing form.ts"));
        assert_eq!(ideae_core::hook::activity(&events[17].1).as_deref(), Some("Trying again: Rate limited"));
        assert_eq!((events[20].1["notification_type"].as_str(), events[20].1["message"].as_str()), (Some("error"), Some("Stopped by an error: No credit left")));
        // Its own file: what was said and used, for its context, cost and last answer.
        let own = dir.join("opencode-children/opencode-ses_main.jsonl");
        let used = OpenCode.usage(&own).unwrap();
        assert_eq!((used.model.as_str(), used.context, used.window(), used.input, used.cost), ("glm-5", 10, 9000, 700, Some(0.5)));
        assert_eq!(OpenCode.last_answer(&own).as_deref(), Some("Started it."));
        let transcript = PathBuf::from(events[10].1["agent_transcript_path"].as_str().unwrap());
        assert!(!transcript.starts_with(dir.join("plugin")), "not where OpenCode watches");
        let mut reader = ideae_core::children::Reader::of(&transcript);
        let mut thread = ideae_core::acp::thread::Thread::default();
        for op in reader.read(&transcript).unwrap() {
            thread.apply(op);
        }
        use ideae_core::acp::thread::Entry;
        assert!(
            matches!(thread.entries.as_slice(), [Entry::User { text }, Entry::Tool(ls), Entry::Tool(edit), Entry::Agent { .. }]
                if text == "Find the form" && ls.kind == "execute" && ls.output == "$ ls\nform.ts" && edit.status == "completed" && edit.diffs.len() == 1),
            "{:?}",
            thread.entries
        );
        assert_eq!((reader.over, reader.model.as_deref(), (reader.usd * 100.).round(), reader.files.as_slice()), (Some(true), Some("glm-5"), 2., ["/w/form.ts".to_string()].as_slice()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_question() {
        let shot = OpenCode::asked_once(&profile("opencode"), &Ask::Quick, None).unwrap();
        assert_eq!(shot.program, "opencode");
        assert_eq!(shot.args[0], "run");
        assert_eq!(shot.answer, Answer::Printed);
        assert!(shot.env.iter().any(|(k, v)| k == CONTENT_ENV && v.contains(r#""edit":"deny""#)), "it answers, and changes nothing");
        let shot = OpenCode::asked_once(&profile("env A=1 opencode -c"), &Ask::Quick, Some(PathBuf::from("/ideae"))).unwrap();
        assert_eq!((shot.program.as_str(), shot.args[..5].join(" ")), ("/ideae", "--opencode env A=1 opencode run".to_string()));
    }
}
