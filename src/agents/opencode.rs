//! OpenCode, from its source (github.com/anomalyco/opencode, v1.19.6,
//! packages/), not tried live:
//! - Plugins see the server's events (opencode/src/plugin/index.ts):
//!   `session.status` busy/idle, `permission.asked`, `question.asked`, each
//!   with `properties.sessionID`; `todo.updated` (session/todo.ts) its whole
//!   todo list (`todos`: content, status, priority) as it changes, a
//!   subagent's under its own session, which `session.created` gave with
//!   `info.parentID`. A plugin of the app's is added for the
//!   session with `OPENCODE_CONFIG_CONTENT='{"plugin":["file://…"]}'`, which
//!   merges with the user's config (config/config.ts); their files stay as
//!   they are. A profile that sets that variable itself keeps it, and then
//!   reports nothing.
//! - Session ids (`ses_…`) cannot be chosen; `--session <id>` resumes one,
//!   `--continue` the latest (cli/cmd/tui.ts).
//! - `--auto` answers its permission questions (cli/cmd/run.ts, tui).
//! - Sessions are kept in SQLite (opencode.db): what they used is not read.
//! - `opencode run` prints the answer's text on stdout; questions of
//!   permission are refused there.

use super::*;

pub struct OpenCode;

const CONTENT_ENV: &str = "OPENCODE_CONFIG_CONTENT";

/// The plugin: each event of the session in this folder runs `ideae --hook`
/// with what Claude Code's hooks would say. A session another started
/// (`info.parentID`, its `task` tool) is a subagent's: its events are told
/// as a subagent's of the session at the top, and what it says and does is
/// written to `opencode-children/opencode-<session>.jsonl` beside the
/// plugin's file (core/src/children/opencode.rs reads it).
pub fn plugin_source(exe: &Path) -> String {
    let exe = serde_json::to_string(&exe.display().to_string()).unwrap_or_default();
    format!(
        r#"// Written by ideae: tells the app what the OpenCode of a task does.
import {{ spawn }} from "node:child_process";
import {{ appendFileSync, mkdirSync }} from "node:fs";
import {{ dirname, join }} from "node:path";
import {{ fileURLToPath }} from "node:url";
const exe = {exe};
const dir = join(dirname(fileURLToPath(import.meta.url)), "opencode-children");
function tell(event, payload) {{
  if (!process.env.IDEAE_SOCK || !process.env.IDEAE_TASK) return;
  try {{
    const child = spawn(exe, ["--hook", event], {{ stdio: ["pipe", "ignore", "ignore"] }});
    child.on("error", () => {{}});
    child.stdin.on("error", () => {{}});
    child.stdin.end(JSON.stringify(payload));
  }} catch {{}}
}}
// OpenCode's tools as Claude Code's, whose words ideae knows.
const tools = {{ bash: "Bash", read: "Read", edit: "Edit", write: "Write", grep: "Grep", glob: "Glob", webfetch: "WebFetch", todowrite: "TodoWrite" }};
function toolInput(input) {{
  const i = input || {{}};
  return {{ ...i, file_path: i.filePath, old_string: i.oldString, new_string: i.newString }};
}}
export const IdeaePlugin = async ({{ client }}) => {{
  const parents = new Map();
  const titles = new Map();
  const roles = new Map();
  const running = new Set();
  const last = new Map();
  async function parentOf(id) {{
    if (!id) return null;
    if (parents.has(id)) return parents.get(id);
    let parent = null;
    try {{
      const r = await client.session.get({{ path: {{ id }} }});
      const info = (r && r.data) || r || {{}};
      parent = info.parentID || null;
      if (info.title) titles.set(id, info.title);
    }} catch {{}}
    parents.set(id, parent);
    return parent;
  }}
  async function rootOf(id) {{
    let at = id;
    for (let i = 0; i < 8; i++) {{
      const up = await parentOf(at);
      if (!up) return at;
      at = up;
    }}
    return at;
  }}
  const file = (id) => join(dir, "opencode-" + id + ".jsonl");
  function write(id, line) {{
    try {{
      mkdirSync(dir, {{ recursive: true }});
      appendFileSync(file(id), JSON.stringify(line) + "\n");
    }} catch {{}}
  }}
  async function child(id) {{
    const parent = await parentOf(id);
    if (!parent) return null;
    const root = await rootOf(parent);
    return {{ session_id: root, agent_id: id, agent_type: "subagent", parent_agent_id: parent !== root ? parent : undefined, agent_transcript_path: file(id), description: titles.get(id) }};
  }}
  return {{
    event: async ({{ event }}) => {{
      const p = (event && event.properties) || {{}};
      const session_id = p.sessionID;
      switch (event && event.type) {{
        case "session.created": {{
          const info = p.info || {{}};
          if (!info.id) break;
          parents.set(info.id, info.parentID || null);
          if (info.title) titles.set(info.id, info.title);
          const c = info.parentID && (await child(info.id));
          if (c) tell("SubagentStart", c);
          break;
        }}
        // The plan it keeps: the session's at the top alone, a subagent's list is its own errand.
        case "todo.updated":
          if (Array.isArray(p.todos) && !(await parentOf(session_id))) tell("Plan", {{ session_id, tool_name: "todowrite", tool_input: {{ todos: p.todos }} }});
          break;
        case "session.status": {{
          const busy = p.status && p.status.type === "busy";
          const idle = p.status && p.status.type === "idle";
          if (!busy && !idle) break;
          const c = await child(session_id);
          if (c) {{
            write(session_id, {{ type: "status", busy }});
            tell(busy ? "SubagentStart" : "SubagentStop", {{ ...c, last_assistant_message: idle ? last.get(session_id) : undefined }});
          }} else tell(busy ? "UserPromptSubmit" : "Stop", {{ session_id }});
          break;
        }}
        case "message.updated": {{
          const info = p.info || {{}};
          if (info.id) roles.set(info.id, info.role);
          if (info.role === "assistant" && info.time && info.time.completed && (await parentOf(info.sessionID || session_id))) write(info.sessionID || session_id, {{ type: "message", info }});
          break;
        }}
        case "message.part.updated": {{
          const part = p.part || {{}};
          const id = part.sessionID || session_id;
          if (!(await parentOf(id))) break;
          const role = roles.get(part.messageID) || "assistant";
          if (part.type === "tool") {{
            const st = part.state || {{}};
            const c = await child(id);
            const tool_name = tools[part.tool] || part.tool;
            if (st.status === "running" && !running.has(part.id)) {{
              running.add(part.id);
              write(id, {{ type: "part", role, part }});
              if (c) tell("PreToolUse", {{ ...c, tool_name, tool_input: toolInput(st.input) }});
            }} else if (st.status === "completed" || st.status === "error") {{
              running.delete(part.id);
              write(id, {{ type: "part", role, part }});
              if (c) tell("PostToolUse", {{ ...c, tool_name, tool_input: toolInput(st.input) }});
            }}
          }} else if ((part.type === "text" || part.type === "reasoning") && (role === "user" || (part.time && part.time.end))) {{
            write(id, {{ type: "part", role, part }});
            if (role === "assistant" && part.type === "text" && part.text) last.set(id, part.text);
          }}
          break;
        }}
        case "permission.asked":
          tell("Notification", {{ session_id: await rootOf(session_id), notification_type: "permission_prompt", message: "OpenCode needs your permission" + (p.permission ? ": " + p.permission : "") }});
          break;
        case "question.asked":
          tell("Notification", {{ session_id: await rootOf(session_id), notification_type: "question", message: "OpenCode has a question for you" }});
          break;
      }}
    }},
  }};
}};
"#
    )
}

/// What the plugin wrote of child sessions, beside its file: those not
/// written to for a fortnight go.
pub fn clean_children(plugin: &Path) {
    let Some(dir) = plugin.parent().map(|d| d.join("opencode-children")) else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(14 * 86_400);
    for e in entries.flatten() {
        if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < old) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

impl Adapter for OpenCode {
    fn tried_live(&self) -> bool {
        false
    }

    /// Its sessions stay in its own database, which an archive leaves be.
    fn resumes(&self) -> bool {
        true
    }

    fn command(&self, profile: &Profile, start: &Start, unasked: bool, _: Option<&Hooks>) -> String {
        let cmd = profile.command.trim();
        let mut line = if cmd.is_empty() { "opencode" } else { cmd }.to_string();
        if unasked && !has_flag(&line, &["--auto", "--yolo", "--dangerously-skip-permissions"]) {
            line.push_str(" --auto");
        }
        if has_flag(&line, &["-s", "--session", "-c", "--continue", "--fork"]) {
            return line;
        }
        match start {
            Start::Resume(id) => format!("{line} --session {id}"),
            Start::Last => format!("{line} --continue"),
            Start::New(_) => line,
            Start::Fork { from, .. } => format!("{line} --session {from} --fork"),
        }
    }

    fn forks(&self) -> bool {
        true
    }

    fn env(&self, profile: &Profile, hooks: Option<&Hooks>) -> Vec<(String, String)> {
        if Self::keeps_users_config(profile) {
            return Vec::new();
        }
        let Some(file) = hooks.and_then(|h| h.opencode_plugin.as_ref()) else { return Vec::new() };
        let path = if cfg!(windows) { format!("/{}", file.display().to_string().replace('\\', "/")) } else { file.display().to_string() };
        // A URL: a space of the path ("Application Support") is not one as it is.
        let mut url = String::from("file://");
        for byte in path.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => url.push(byte as char),
                _ => url.push_str(&format!("%{byte:02X}")),
            }
        }
        vec![(CONTENT_ENV.into(), serde_json::json!({ "plugin": [url] }).to_string())]
    }

    fn events(&self) -> Events {
        Events::All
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
        let program = program(&profile.command);
        let program = if program.is_empty() { "opencode" } else { program }.to_string();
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
        Some(OneShot { program, args, env: profile.env_vars(), answer: Answer::Printed })
    }
}

impl OpenCode {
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
    }

    #[test]
    fn the_plugin_is_added_not_written_into_the_users_config() {
        let hooks = Hooks { opencode_plugin: Some(PathBuf::from("/run/ideae/opencode-plugin.js")), ..Default::default() };
        let env = OpenCode.env(&profile("opencode"), Some(&hooks));
        if cfg!(unix) {
            assert_eq!(env, [(CONTENT_ENV.to_string(), r#"{"plugin":["file:///run/ideae/opencode-plugin.js"]}"#.to_string())]);
        }
        let spaced = Hooks { opencode_plugin: Some(PathBuf::from("/data/App Support/é.js")), ..Default::default() };
        if cfg!(unix) {
            assert_eq!(OpenCode.env(&profile("opencode"), Some(&spaced))[0].1, r#"{"plugin":["file:///data/App%20Support/%C3%A9.js"]}"#);
        }
        let source = plugin_source(Path::new("/opt/ide \"ae\""));
        assert!(source.contains(r#"const exe = "/opt/ide \"ae\"";"#), "{source}");
        assert!(source.contains("\"session.status\"") && source.contains("\"todo.updated\""));
    }

    /// The plugin in a real node, a stand-in OpenCode: a child session is
    /// told as a subagent of the session at the top, its transcript written
    /// and read; the session's own events stay its own. No node: skipped.
    #[cfg(unix)]
    #[test]
    fn the_plugin_tells_a_child_session_as_a_subagent() {
        use std::os::unix::fs::PermissionsExt as _;
        if std::process::Command::new("node").arg("--version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("ideae-oc-plugin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // node names the plugin by its real path (macOS: /private/var for /var), and so the paths it reports.
        let dir = dir.canonicalize().unwrap();
        let told = dir.join("told");
        let hook = dir.join("hook");
        // One write a line: each event is a process of its own, at once.
        std::fs::write(&hook, format!("#!/bin/sh\nd=$(cat)\nprintf '%s %s\\n' \"$2\" \"$d\" >> '{}'\n", told.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plugin = dir.join("plugin.mjs");
        std::fs::write(&plugin, plugin_source(&hook)).unwrap();
        let driver = r#"
const { IdeaePlugin } = await import(process.argv[2]);
const client = { session: { get: async ({ path: { id } }) => ({ data: { id, parentID: id === "ses_child" ? "ses_main" : undefined } }) } };
const p = await IdeaePlugin({ client });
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
await e("session.status", { sessionID: "ses_main", status: { type: "idle" } });
await new Promise((r) => setTimeout(r, 700));
"#;
        let script = dir.join("driver.mjs");
        std::fs::write(&script, driver).unwrap();
        let out = std::process::Command::new("node").arg(&script).arg(&plugin).env("IDEAE_SOCK", "/nowhere").env("IDEAE_TASK", "/w").output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let told = std::fs::read_to_string(&told).unwrap();
        let mut events: Vec<(String, serde_json::Value)> = told.lines().filter_map(|l| l.split_once(' ')).map(|(e, j)| (e.to_string(), serde_json::from_str(j).unwrap())).collect();
        // Each its own process: in the order they ran, not as they were started.
        events.sort_by_key(|(e, j)| (j["agent_id"].is_string(), e != "UserPromptSubmit", e.clone()));
        let names: Vec<&str> = events.iter().map(|(e, _)| e.as_str()).collect();
        assert_eq!(names, ["UserPromptSubmit", "Plan", "Stop", "PostToolUse", "PreToolUse", "SubagentStart", "SubagentStart", "SubagentStop"], "{told}");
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
        assert_eq!(transcript, dir.join("opencode-children/opencode-ses_child.jsonl"));
        let mut reader = ideae_core::children::Reader::of(&transcript);
        let mut thread = ideae_core::acp::thread::Thread::default();
        for op in reader.read(&transcript).unwrap() {
            thread.apply(op);
        }
        use ideae_core::acp::thread::Entry;
        assert!(matches!(thread.entries.as_slice(), [Entry::User { .. }, Entry::Tool(t), Entry::Agent { .. }] if t.status == "completed" && t.title == "Reading form.ts"), "{:?}", thread.entries);
        assert_eq!((reader.over, (reader.usd * 100.).round()), (Some(true), 2.));
        clean_children(&plugin);
        assert!(transcript.exists(), "a new one stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_question() {
        let shot = OpenCode.one_shot(&profile("opencode"), &Ask::Quick).unwrap();
        assert_eq!(shot.program, "opencode");
        assert_eq!(shot.args[0], "run");
        assert_eq!(shot.answer, Answer::Printed);
    }
}
