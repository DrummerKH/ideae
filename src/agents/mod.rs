//! Which agent a task runs: profiles (a program, its flags and its
//! environment: two accounts of one agent are two profiles) and adapters,
//! what each kind of agent can do. Every capability is optional; the app
//! does without what an adapter cannot tell.
//!
//! Agents stay programs in a terminal: an adapter only says how to start
//! and resume them, how they report, where their sessions are kept and how
//! to ask them one question.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod find;
pub mod generic;
pub mod glm;
pub mod kimi;
pub mod opencode;
pub mod own_config;
pub mod registry;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Claude,
    Codex,
    OpenCode,
    /// Moonshot's Kimi Code CLI (`kimi`).
    Kimi,
    /// Google's Antigravity CLI (`agy`).
    Antigravity,
    /// Claude Code on Z.ai's GLM models: its Anthropic endpoint and a key
    /// of the GLM Coding Plan, set in the profile's variables.
    Glm,
    /// Any other program; also a kind written by a newer build.
    #[serde(other)]
    Generic,
}

/// The version of Claude Code's ACP adapter the app runs, and its command.
const CLAUDE_ACP_VERSION: &str = "0.117.0";
const CLAUDE_ACP: &str = "npx -y @agentclientprotocol/claude-agent-acp@0.117.0 --hide-claude-auth";

impl Kind {
    pub const ALL: [Kind; 7] = [Kind::Claude, Kind::Codex, Kind::OpenCode, Kind::Kimi, Kind::Antigravity, Kind::Glm, Kind::Generic];

    /// By the program a command starts: `claude`, a path to `codex`…
    pub fn detect(command: &str) -> Kind {
        let Some(program) = command.split_whitespace().next() else { return Kind::Generic };
        let name = Path::new(program).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        match name.trim_end_matches(".exe").trim_end_matches(".cmd").trim_end_matches(".ps1") {
            "claude" => Kind::Claude,
            "codex" => Kind::Codex,
            "opencode" => Kind::OpenCode,
            "kimi" => Kind::Kimi,
            "agy" => Kind::Antigravity,
            _ => Kind::Generic,
        }
    }

    pub fn adapter(self) -> &'static dyn Adapter {
        match self {
            Kind::Claude => &claude::Claude,
            Kind::Glm => &glm::Glm,
            Kind::Codex => &codex::Codex,
            Kind::OpenCode => &opencode::OpenCode,
            Kind::Kimi => &kimi::Kimi,
            Kind::Antigravity => &antigravity::Antigravity,
            Kind::Generic => &generic::Generic,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Claude => "Claude Code",
            Kind::Codex => "Codex",
            Kind::OpenCode => "OpenCode",
            Kind::Kimi => "Kimi Code",
            Kind::Antigravity => "Antigravity",
            Kind::Glm => "Z.ai GLM",
            Kind::Generic => "Any other program",
        }
    }

    /// The variables a new profile of it starts with: what points Claude
    /// Code at Z.ai. Shown in the profile editor, where they can be changed
    /// (open.bigmodel.cn's endpoint in China).
    pub fn preset_env(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Kind::Glm => &[("ANTHROPIC_BASE_URL", GLM_BASE_URL), ("API_TIMEOUT_MS", "3000000")],
            _ => &[],
        }
    }

    /// What starts its ACP server, for a chat profile. Claude Code's
    /// adapter never bills a claude.ai plan (`--hide-claude-auth`): a third
    /// party may not offer that login; it runs on an API key.
    pub fn acp_command(self) -> &'static str {
        match self {
            Kind::Claude => CLAUDE_ACP,
            // Claude Code's adapter, as Z.ai's endpoint speaks Anthropic's API.
            Kind::Glm => CLAUDE_ACP,
            Kind::Codex => "npx -y @agentclientprotocol/codex-acp",
            Kind::OpenCode => "opencode acp",
            Kind::Kimi => "kimi acp",
            Kind::Antigravity => "agy acp",
            Kind::Generic => "",
        }
    }

    /// A chat profile's command as it starts now: one made when an older
    /// version of Claude Code's adapter was the app's (it is kept in the
    /// profile) runs today's, which tells subagents apart.
    pub fn acp_command_now(self, command: &str) -> String {
        let old = ["0.108.0"].iter().any(|v| command.trim() == CLAUDE_ACP.replace(CLAUDE_ACP_VERSION, v));
        if old && matches!(self, Kind::Claude | Kind::Glm) { CLAUDE_ACP.to_string() } else { command.to_string() }
    }

    pub fn program(self) -> &'static str {
        match self {
            Kind::Claude => "claude",
            Kind::Glm => "claude",
            Kind::Codex => "codex",
            Kind::OpenCode => "opencode",
            Kind::Kimi => "kimi",
            Kind::Antigravity => "agy",
            Kind::Generic => "",
        }
    }
}

/// Z.ai's Anthropic-compatible endpoint, for Claude Code on GLM.
pub const GLM_BASE_URL: &str = "https://api.z.ai/api/anthropic";

/// An agent as the user set it up.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Profile {
    /// Stable: tasks and projects name their agent by it.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// The program and its flags, as typed in a shell: `claude --model opus`.
    pub command: String,
    /// Set for the agent only: `CLAUDE_CONFIG_DIR`, `CODEX_HOME` for a
    /// second account.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// It runs as a chat: the command starts its Agent Client Protocol
    /// server (`opencode acp`), which the app speaks with (src/acp).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub acp: bool,
    /// Variables whose values are kept sealed by the app ([`crate::secrets`]),
    /// not in the state: an API key.
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub secrets: std::collections::BTreeSet<String>,
    /// A chat agent's choices made last (model, effort, mode, by the
    /// agent's ids): a new session starts with them.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub choices: BTreeMap<String, String>,
    /// What it offered to choose from last time: for choosing before it
    /// runs (a variant's model).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub offered: Vec<crate::acp::thread::ConfigOption>,
    /// A chat agent's turn is stopped once its sessions cost this much
    /// today (USD, as the agent reports its cost).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_limit: Option<f64>,
    /// Its mark on the tasks, a letter or a few (W, Me): two of one agent
    /// told apart. Empty: the agent's own letter.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mark: String,
    /// The mark's color, one of the spaces' (counted from 1), drawn faint;
    /// 0: none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub color: u8,
}

/// What a secret's value shows as in the profile editor.
pub const MASK: &str = "••••••••";

pub const DEFAULT_ID: &str = "claude";

impl Profile {
    /// What a fresh install has, and what a Claude command of an older
    /// state becomes.
    pub fn claude_code() -> Self {
        Self { id: DEFAULT_ID.into(), name: "Claude Code".into(), kind: Kind::Claude, command: "claude".into(), env: BTreeMap::new(), ..Default::default() }
    }

    /// The single agent command of an older state, as a profile.
    pub fn from_command(command: &str) -> Self {
        let command = command.trim().to_string();
        let kind = Kind::detect(&command);
        if kind == Kind::Claude {
            return Self { command, ..Self::claude_code() };
        }
        let name = match kind {
            Kind::Generic => command.split_whitespace().next().map(|p| Path::new(p).file_name().map_or(p.to_string(), |n| n.to_string_lossy().into_owned())).unwrap_or_default(),
            kind => kind.label().to_string(),
        };
        Self { id: "agent".into(), name, kind, command, env: BTreeMap::new(), ..Default::default() }
    }

    pub fn adapter(&self) -> &'static dyn Adapter {
        self.kind.adapter()
    }

    /// The mark of the agent on a task: its own, else C, X, O, or the
    /// name's first letter.
    pub fn letter(&self) -> String {
        if let Some(mark) = Some(self.mark.trim()).filter(|m| !m.is_empty()) {
            return mark.chars().take(3).collect();
        }
        match self.kind {
            Kind::Claude if self.name.is_empty() || self.name.starts_with("Claude") => "C".into(),
            Kind::Codex if self.name.is_empty() || self.name.starts_with("Codex") => "X".into(),
            Kind::OpenCode if self.name.is_empty() || self.name.starts_with("OpenCode") => "O".into(),
            _ => self.name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into()),
        }
    }

    /// Its environment, `~/` made the home folder and the secrets read.
    /// A value made by a command (`$(op read …)`) is left as it is: it is
    /// run where the agent starts ([`run_made`], or by its shell).
    pub fn env_vars(&self) -> Vec<(String, String)> {
        let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
        let mut vars: Vec<(String, String)> = self
            .env
            .iter()
            .filter(|(key, _)| !key.trim().is_empty() && !self.secrets.contains(key.trim()))
            .map(|(key, value)| {
                let value = match value.strip_prefix("~/") {
                    Some(rest) if !home.is_empty() => format!("{home}/{rest}"),
                    _ => value.clone(),
                };
                (key.trim().to_string(), value)
            })
            .collect();
        for name in &self.secrets {
            if let Some(value) = crate::secrets::get(&self.secret_scope(name)) {
                vars.push((name.clone(), value));
            }
        }
        vars
    }

    pub fn secret_scope(&self, name: &str) -> String {
        format!("{}/{name}", self.id)
    }

    /// Values in the state that are secrets by their name go to the
    /// sealed store. Whether any did.
    pub fn seal_secrets(&mut self) -> bool {
        let found: Vec<(String, String)> = self
            .env
            .iter()
            .filter(|(k, v)| crate::secrets::secret_name(k) && !v.trim().is_empty() && crate::secrets::command_value(v).is_none() && v.as_str() != MASK)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (name, value) in &found {
            crate::secrets::set(&self.secret_scope(name), value);
            self.env.remove(name);
            self.secrets.insert(name.clone());
        }
        !found.is_empty()
    }

    /// The editor's text made the environment: a masked secret left as
    /// it was stays, a new value of a secret goes to the sealed store, one
    /// taken out is forgotten.
    pub fn set_env_text(&mut self, text: &str) {
        let parsed = Self::parse_env(text);
        let kept: std::collections::BTreeSet<String> = parsed.iter().filter(|(k, v)| v.as_str() == MASK && self.secrets.contains(k.as_str())).map(|(k, _)| k.clone()).collect();
        for gone in self.secrets.iter().filter(|name| !parsed.contains_key(name.as_str())) {
            crate::secrets::remove(&self.secret_scope(gone));
        }
        self.secrets = kept;
        self.env = parsed.into_iter().filter(|(k, v)| !(v.as_str() == MASK && self.secrets.contains(k.as_str()))).collect();
        self.seal_secrets();
    }

    /// A variable as the agent sees it: its own, else the app's.
    pub fn var(&self, name: &str) -> Option<String> {
        self.env_vars().into_iter().find(|(key, _)| key == name).map(|(_, value)| value).or_else(|| std::env::var(name).ok()).filter(|v| !v.is_empty())
    }

    /// `KEY=value` lines, for editing: a secret's value masked.
    pub fn env_text(&self) -> String {
        let mut lines: Vec<String> = self.env.iter().filter(|(k, _)| !self.secrets.contains(k.as_str())).map(|(k, v)| format!("{k}={v}")).collect();
        lines.extend(self.secrets.iter().map(|k| format!("{k}={MASK}")));
        lines.join("\n")
    }

    pub fn parse_env(text: &str) -> BTreeMap<String, String> {
        text.lines()
            .filter_map(|line| {
                let line = line.trim();
                let line = line.strip_prefix("export ").unwrap_or(line);
                let (key, value) = line.split_once('=')?;
                let key = key.trim();
                (!key.is_empty() && !key.starts_with('#')).then(|| (key.to_string(), value.trim().trim_matches('"').to_string()))
            })
            .collect()
    }
}

/// Whether `to` can go on with a session of `from` itself, a chat with a
/// terminal's or the other way: the same agent, keeping its sessions in
/// the same place. Claude Code's adapter shares the CLI's session ids, as
/// OpenCode's server does; Codex's are not known to. Not Claude Code on
/// GLM and on Anthropic's models: what one model thought, signed, the
/// other's endpoint refuses.
pub fn shares_sessions(from: &Profile, to: &Profile) -> bool {
    let store = match (from.kind, to.kind) {
        (Kind::Claude, Kind::Claude) | (Kind::Glm, Kind::Glm) => "CLAUDE_CONFIG_DIR",
        (Kind::OpenCode, Kind::OpenCode) => "XDG_DATA_HOME",
        _ => return false,
    };
    from.var(store) == to.var(store)
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// A new id for a profile: not one of `taken`.
pub fn new_profile_id(name: &str, taken: &[Profile]) -> String {
    let stem: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let stem = stem.trim_matches('-').to_string();
    let stem = if stem.is_empty() { "agent".to_string() } else { stem };
    std::iter::once(stem.clone()).chain((2..).map(|n| format!("{stem}-{n}"))).find(|id| !taken.iter().any(|p| &p.id == id)).unwrap_or(stem)
}

/// The agents' profiles of the machine `path` is on, and its default: a
/// task of another machine runs that machine's (their commands and keys
/// are its), with its default, or the one of the same name as this one's;
/// a machine with none of its own (a server no ideae of its own runs on)
/// runs this one's.
pub fn profiles_for(path: &std::path::Path) -> (Vec<Profile>, String) {
    let (here, default) = crate::state::with_settings(|s| (s.agents.clone(), s.default_agent.clone()));
    #[cfg(unix)]
    if let Some((host, _)) = crate::hosts::split(path) {
        return pick_profiles(here, default, crate::machine::machine_settings(&host));
    }
    let _ = path;
    (here, default)
}

#[cfg_attr(not(unix), allow(dead_code))]
/// This computer's profiles and default, or `machine`'s (its Machine layer
/// and profiles) when it has any: its default, else this one's by id, else
/// by name.
fn pick_profiles(here: Vec<Profile>, default: String, machine: Option<(serde_json::Value, Vec<serde_json::Value>)>) -> (Vec<Profile>, String) {
    let Some((settings, profiles)) = machine else { return (here, default) };
    let theirs: Vec<Profile> = profiles.into_iter().filter_map(|p| serde_json::from_value(p).ok()).collect();
    if theirs.is_empty() {
        return (here, default);
    }
    let named = here.iter().find(|p| p.id == default).map(|p| p.name.clone());
    let theirs_default = settings
        .get("default_agent")
        .and_then(|v| v.as_str())
        .filter(|id| theirs.iter().any(|p| p.id == *id))
        .map(String::from)
        .or_else(|| theirs.iter().find(|p| p.id == default).map(|p| p.id.clone()))
        .or_else(|| named.and_then(|name| theirs.iter().find(|p| p.name == name).map(|p| p.id.clone())))
        .unwrap_or_default();
    (theirs, theirs_default)
}

#[cfg(test)]
#[test]
fn a_machine_s_tasks_run_its_own_agents() {
    let profile = |id: &str, name: &str, command: &str| Profile { id: id.into(), name: name.into(), command: command.into(), ..Profile::claude_code() };
    let here = vec![profile("claude", "Claude Code", "claude"), profile("codex", "Codex", "codex")];
    let as_json = |p: &[Profile]| p.iter().map(|p| serde_json::to_value(p).unwrap()).collect::<Vec<_>>();
    // A machine with none of its own: this one's.
    let (all, default) = pick_profiles(here.clone(), "codex".into(), Some((serde_json::json!({}), Vec::new())));
    assert_eq!((all.len(), default.as_str()), (2, "codex"));
    // Its own, its own default.
    let theirs = vec![profile("cc", "Claude Code", "/opt/claude"), profile("x", "Codex", "/opt/codex")];
    let (all, default) = pick_profiles(here.clone(), "claude".into(), Some((serde_json::json!({ "default_agent": "x" }), as_json(&theirs))));
    assert_eq!((all[0].command.as_str(), default.as_str()), ("/opt/claude", "x"));
    // No default of its own: this one's by id, else by name.
    let (_, default) = pick_profiles(here.clone(), "claude".into(), Some((serde_json::json!({}), as_json(&theirs))));
    assert_eq!(default, "cc", "Claude Code by its name there");
    let (_, default) = pick_profiles(here, "x".into(), Some((serde_json::json!({ "default_agent": "gone" }), as_json(&theirs))));
    assert_eq!(default, "x", "by id");
}

/// The profile `id` of the machine `path` is on ([`profiles_for`]).
pub fn profile_of(path: &std::path::Path, id: &str) -> Option<Profile> {
    profiles_for(path).0.into_iter().find(|p| p.id == id)
}

/// The agent of a task: the one it runs now (its last session's), else
/// the one chosen when it was made, else its project's, else the default.
/// A profile since removed counts as none.
pub fn resolve<'a>(profiles: &'a [Profile], task: &[&str], project: Option<&str>, default: &str) -> Option<&'a Profile> {
    let find = |id: &str| profiles.iter().find(|p| p.id == id);
    task.iter().filter(|id| !id.is_empty()).find_map(|id| find(id)).or_else(|| project.and_then(find)).or_else(|| find(default)).or_else(|| profiles.first())
}

/// How a session of the agent begins.
#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    /// A new one: with the id ideae chose, when the agent takes one.
    New(Option<String>),
    /// Exactly this one again.
    Resume(String),
    /// The latest one in the folder, else a new one: a task of before
    /// session ids were kept.
    Last,
    /// A new one that starts from what another has said so far, which goes
    /// on untouched; with the id ideae chose, when the agent takes one.
    Fork { from: String, id: Option<String> },
}

/// How an agent tells what it does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Events {
    /// When it starts working, asks, finishes: Claude Code's hooks.
    All,
    /// Only when a turn ends; that it works is guessed from its output.
    TurnEnd,
    /// Nothing: its status is guessed from its terminal.
    None,
}

/// What the app passes to the agents it starts so they can report.
#[derive(Clone, Debug, Default)]
pub struct Hooks {
    /// The `--settings` file with Claude Code's hooks.
    pub claude_settings: Option<PathBuf>,
    /// This program, run as `ideae --hook …` by an agent.
    pub exe: Option<PathBuf>,
    /// The plugin file written for OpenCode.
    pub opencode_plugin: Option<PathBuf>,
    /// The `--mcp-config` file that gives Claude Code ideae's MCP server
    /// (`ideae --mcp`), which finds its task by the terminal's variables.
    pub claude_mcp: Option<PathBuf>,
    /// The same server over HTTP, the daemon's, one for every agent
    /// ([`ideae_core::mcp::http`]): taken in place of `claude_mcp` by an
    /// agent of this machine that runs in a daemon serving it.
    pub claude_mcp_http: Option<PathBuf>,
}

static HOOKS: std::sync::RwLock<Option<Hooks>> = std::sync::RwLock::new(None);

pub fn set_hooks(hooks: Hooks) {
    *HOOKS.write().unwrap_or_else(|e| e.into_inner()) = Some(hooks);
}

pub fn hooks() -> Option<Hooks> {
    HOOKS.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The hooks of agents on other machines, by host: files and an
/// ideae-server there ([`crate::daemon::install`]).
static HOST_HOOKS: std::sync::RwLock<std::collections::BTreeMap<String, Hooks>> = std::sync::RwLock::new(std::collections::BTreeMap::new());

#[cfg_attr(not(unix), allow(dead_code))]
pub fn set_host_hooks(host: &str, hooks: Hooks) {
    HOST_HOOKS.write().unwrap_or_else(|e| e.into_inner()).insert(host.to_string(), hooks);
}

pub fn host_hooks(host: &str) -> Option<Hooks> {
    HOST_HOOKS.read().unwrap_or_else(|e| e.into_inner()).get(host).cloned()
}

/// One question, answered once, for the app.
#[derive(Clone, Debug)]
pub enum Ask {
    /// Quick, cheap and with no tools: a commit message.
    Quick,
    /// May read these folders, nothing else: the variants' judge.
    Read(Vec<PathBuf>),
}

/// How the answer to a one-shot question comes back.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// What it prints.
    Printed,
    /// Claude Code's `--output-format json`: the answer and its tokens.
    ClaudeJson,
}

/// A one-shot run: the question goes to its standard input.
#[derive(Clone, Debug)]
pub struct OneShot {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub answer: Answer,
}

impl OneShot {
    /// As one shell line, for runs that are a process group.
    pub fn line(&self) -> String {
        std::iter::once(&self.program).chain(&self.args).map(|word| quote(word)).collect::<Vec<_>>().join(" ")
    }

    /// Runs the commands of variables made by one: not for the UI thread.
    pub fn command(&self) -> std::process::Command {
        let mut command = crate::procs::command(&self.program);
        command.args(&self.args).envs(run_made(self.env.clone())).env_remove(crate::agent::SOCK_ENV);
        command
    }

    /// The answer, and the tokens it took when told.
    pub fn read_answer(&self, printed: &str) -> (String, u64) {
        match &self.answer {
            Answer::Printed => (printed.trim().to_string(), 0),
            Answer::ClaudeJson => claude::json_answer(printed),
        }
    }
}

/// What each kind of agent can do; what it cannot, it leaves to the defaults.
pub trait Adapter: Sync {
    /// Nobody here has run it for real: its adapter follows its source.
    fn tried_live(&self) -> bool {
        true
    }

    /// It takes a session id the app chooses when it starts.
    fn chooses_session_id(&self) -> bool {
        false
    }

    /// The shell command for the agent's terminal. `unasked`: it acts without
    /// asking, as far as it can safely (the variants of a task).
    fn command(&self, profile: &Profile, start: &Start, unasked: bool, hooks: Option<&Hooks>) -> String;

    /// Variables for the agent's terminal besides the profile's own.
    fn env(&self, _profile: &Profile, _hooks: Option<&Hooks>) -> Vec<(String, String)> {
        Vec::new()
    }

    /// It is given ideae's MCP server (its tools, the task's language
    /// servers): its terminal then has the worktree's token.
    fn takes_mcp(&self, _hooks: Option<&Hooks>) -> bool {
        false
    }

    fn events(&self) -> Events {
        Events::None
    }

    /// What it tells with ideae's hooks in its own configuration, put there
    /// when the user said so ([`own_config`]).
    fn events_hooked(&self) -> Events {
        self.events()
    }

    /// It says when its input is up (Claude Code's SessionStart); others
    /// get text once their terminal has been quiet a moment.
    fn reports_ready(&self) -> bool {
        false
    }

    /// It can say what a session used.
    fn tells_usage(&self) -> bool {
        false
    }

    /// Its plan is read from its transcript (`usage`), not told by a hook:
    /// read often while it works, so a step done is taken when it is done.
    fn plan_in_transcript(&self) -> bool {
        false
    }

    /// The file a session is kept in: given its id, or the latest in `root`.
    fn transcript(&self, _profile: &Profile, _root: &Path, _session: Option<&str>) -> Option<PathBuf> {
        None
    }

    /// What a session has used, from its file. Not for the UI thread.
    fn usage(&self, _transcript: &Path) -> Option<crate::usage::Usage> {
        None
    }

    /// A file beside the transcript that tells more of the session (Claude
    /// Code's status line, meter.rs): read with it, and when it changes.
    fn meter(&self, _transcript: &Path) -> Option<PathBuf> {
        None
    }

    /// Its latest answer, from the session's file.
    fn last_answer(&self, _transcript: &Path) -> Option<String> {
        None
    }

    /// It goes on with a session of before, by its id.
    fn resumes(&self) -> bool {
        false
    }

    /// It can start a conversation from another's (`Start::Fork`).
    fn forks(&self) -> bool {
        false
    }

    /// Where the files of its sessions in `root` are kept: what
    /// `session_files` are relative to. An archived session is put back
    /// under this for the worktree it is restored in.
    fn session_base(&self, _profile: &Profile, _root: &Path) -> Option<PathBuf> {
        None
    }

    /// The files of a session, for an archive: with its id when the agent
    /// did not report it (a task of before ids were kept). Not for the UI thread.
    fn session_files(&self, _profile: &Profile, _root: &Path, _session: Option<&str>) -> Option<SessionFiles> {
        None
    }

    /// A question answered once and the program gone.
    fn one_shot(&self, _profile: &Profile, _ask: &Ask) -> Option<OneShot> {
        None
    }

    /// Its command for a question asked aside: one that does not change the
    /// task's files by default, though it may when allowed. The user's own
    /// choice of how it asks stands.
    fn aside(&self, command: &str) -> String {
        command.to_string()
    }

    /// Its variables for a question asked aside.
    fn aside_env(&self, profile: &Profile, hooks: Option<&Hooks>) -> Vec<(String, String)> {
        self.env(profile, hooks)
    }
}

/// What an agent asked a question aside is told on top of its own prompt.
pub const ASIDE: &str = "You are asked questions beside another agent that works in this same folder. Answer them; do not change files unless you are asked to.";

/// The files a session is kept in, relative to `base`.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionFiles {
    pub base: PathBuf,
    pub id: Option<String>,
    pub files: Vec<PathBuf>,
}

/// Every file under `dir`, relative to `base`.
pub fn files_under(base: &Path, dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(at) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file() {
                if let Ok(rel) = entry.path().strip_prefix(base) {
                    found.push(rel.to_path_buf());
                }
            }
        }
    }
    found.sort();
    found
}

pub use ideae_core::env::run_made;

/// The program of a command, its first word.
pub fn program(command: &str) -> &str {
    command.split_whitespace().next().unwrap_or_default()
}

/// The value after `flag` in a command (`--model opus`, `--model=opus`).
pub fn flag_value<'a>(command: &'a str, flags: &[&str]) -> Option<&'a str> {
    let words: Vec<&str> = command.split_whitespace().collect();
    words.iter().enumerate().skip(1).find_map(|(at, word)| {
        flags.iter().find_map(|flag| {
            if word == flag {
                words.get(at + 1).copied()
            } else {
                word.strip_prefix(flag).and_then(|rest| rest.strip_prefix('='))
            }
        })
    })
}

/// Whether the command has any of these words after its program.
pub fn has_flag(command: &str, flags: &[&str]) -> bool {
    command.split_whitespace().skip(1).any(|word| flags.iter().any(|flag| word == *flag || word.strip_prefix(flag).is_some_and(|rest| rest.starts_with('='))))
}

/// Single quotes, for sh and PowerShell alike; each escapes a quote its own way.
pub fn quote(s: &str) -> String {
    if cfg!(windows) { format!("'{}'", s.replace('\'', "''")) } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

/// `first`, and when it fails `second`. PowerShell 5.1 has no `||`.
pub fn or_else(first: &str, second: &str) -> String {
    if cfg!(windows) { format!("{first}; if (-not $?) {{ {second} }}") } else { format!("{first} || {second}") }
}

/// A random version-4 UUID: what Claude Code takes for a session id.
pub fn uuid() -> String {
    use std::hash::{BuildHasher as _, Hasher as _};
    let random = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        h.finish()
    };
    let (a, b) = (random(), random());
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&a.to_le_bytes());
    bytes[8..].copy_from_slice(&b.to_le_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

/// What starts an agent in a task's terminal.
#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    pub profile: Profile,
    pub start: Start,
    pub unasked: bool,
    /// Asked a question aside: it changes nothing unless allowed.
    pub aside: bool,
    /// A chat agent's choices for this task alone (a variant's model), over
    /// those the profile remembers.
    pub options: Vec<(String, String)>,
    /// The machine it runs on, when another ([`crate::hosts`]): its hooks
    /// are files there, and this machine's MCP server is not there.
    pub host: Option<String>,
    /// ideae's hooks were in the agent's own file when it started
    /// ([`own_config`]): it reads them then, not later.
    pub hooked: bool,
}

impl Launch {
    /// Its own choices of `other`'s: unasked, aside, options.
    fn with(self, other: &Launch) -> Launch {
        Launch { unasked: other.unasked, aside: other.aside, options: other.options.clone(), ..self }
    }

    pub fn new(profile: Profile, start: Start, host: Option<String>) -> Launch {
        let hooked = host.is_none() && own_config::hooked(&profile) == Some(true);
        Launch { profile, start, unasked: false, aside: false, options: Vec::new(), host, hooked }
    }

    /// What its terminal's shell is given. Variables made by a command
    /// are set before it, so that shell runs the command.
    pub fn command(&self) -> String {
        let adapter = self.profile.adapter();
        let hooks = self.hooks();
        let command = match self.aside {
            true => adapter.command(&Profile { command: adapter.aside(&self.profile.command), ..self.profile.clone() }, &self.start, false, hooks.as_ref()),
            false => adapter.command(&self.profile, &self.start, self.unasked, hooks.as_ref()),
        };
        let made: Vec<String> = self
            .profile
            .env_vars()
            .into_iter()
            .filter_map(|(k, v)| crate::secrets::command_value(&v).map(|c| format!("{k}=\"$({c})\"")))
            .collect();
        if made.is_empty() || cfg!(windows) {
            return command;
        }
        format!("{} {command}", made.join(" "))
    }

    /// Its terminal's variables, for the task at `root`. The MCP server's
    /// token is in them, not on the command line, which other users of the
    /// machine see.
    pub fn env(&self, root: &Path) -> Vec<(String, String)> {
        let hooks = self.hooks();
        let adapter = self.profile.adapter();
        let mut env = match self.aside {
            true => adapter.aside_env(&self.profile, hooks.as_ref()),
            false => adapter.env(&self.profile, hooks.as_ref()),
        };
        if adapter.takes_mcp(hooks.as_ref()) {
            env.extend(crate::mcp::server_for(root).map(|(_, _, env)| env).unwrap_or_default());
            if let Some(port) = self.mcp_port() {
                env.extend(crate::mcp::http_env(root, port));
            }
        }
        env.extend(self.profile.env_vars().into_iter().filter(|(_, v)| crate::secrets::command_value(v).is_none()));
        env
    }

    /// How it tells what it does: with ideae's hooks in its own
    /// configuration, which is this machine's, more than without.
    pub fn events(&self) -> Events {
        let adapter = self.profile.adapter();
        match self.hooked {
            true => adapter.events_hooked(),
            false => adapter.events(),
        }
    }

    /// The hooks it reports through: none for one on another machine.
    pub fn hooks(&self) -> Option<Hooks> {
        match &self.host {
            Some(host) => host_hooks(host),
            None => hooks().map(|hooks| match (self.mcp_port(), &hooks.claude_mcp_http) {
                (Some(_), Some(http)) => Hooks { claude_mcp: Some(http.clone()), ..hooks },
                _ => hooks,
            }),
        }
    }

    /// The port of the daemon's MCP server over HTTP, when this agent runs
    /// in a daemon of this machine that serves it: one server for all its
    /// agents, where `ideae --mcp` was a process of each. One on another
    /// machine, or in the window (no daemon), runs `ideae --mcp`.
    fn mcp_port(&self) -> Option<u16> {
        if self.host.is_some() || hooks().is_none_or(|h| h.claude_mcp_http.is_none()) {
            return None;
        }
        #[cfg(unix)]
        return crate::daemon::client::get()?.mcp_port();
        #[cfg(not(unix))]
        None
    }

    /// The same session once more (Restart): what was new is resumed.
    pub fn again(&self) -> Launch {
        let start = match &self.start {
            Start::New(Some(id)) | Start::Resume(id) | Start::Fork { id: Some(id), .. } => Start::Resume(id.clone()),
            Start::New(None) | Start::Last | Start::Fork { id: None, .. } => Start::Last,
        };
        // Started again: with its hooks as they are now.
        Launch { start, ..Launch::new(self.profile.clone(), Start::Last, self.host.clone()).with(self) }
    }

    pub fn session_id(&self) -> Option<String> {
        match &self.start {
            Start::New(id) | Start::Fork { id, .. } => id.clone(),
            Start::Resume(id) => Some(id.clone()),
            Start::Last => None,
        }
    }

    /// The agent reported the session it runs: later starts resume it.
    pub fn learned(&mut self, id: &str) {
        self.start = Start::Resume(id.to_string());
    }
}

/// A task's agent session, enough to find its file off the UI thread.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRef {
    pub profile: Profile,
    pub id: Option<String>,
}

impl SessionRef {
    pub fn transcript(&self, root: &Path) -> Option<PathBuf> {
        self.profile.adapter().transcript(&self.profile, root, self.id.as_deref())
    }

    /// Its own file: with an id, never the latest in the folder in its
    /// place, which there may be another agent's conversation.
    pub fn own_transcript(&self, root: &Path) -> Option<PathBuf> {
        let file = self.transcript(root)?;
        let ours = self.id.as_deref().is_none_or(|id| file.file_stem().is_some_and(|stem| stem.to_string_lossy().contains(id)));
        ours.then_some(file)
    }

    /// Its file and what it used. Not for the UI thread.
    pub fn usage(&self, root: &Path) -> Option<(PathBuf, crate::usage::Usage)> {
        let file = self.own_transcript(root)?;
        let usage = self.profile.adapter().usage(&file)?;
        Some((file, usage))
    }

    /// When what is known of the session last changed: its transcript, or its meter written after it. Not for the UI thread.
    pub fn written(&self, transcript: &Path) -> Option<std::time::SystemTime> {
        let modified = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let meter = self.profile.adapter().meter(transcript).and_then(|file| modified(&file));
        modified(transcript).max(meter)
    }

    pub fn last_answer(&self, root: &Path) -> Option<String> {
        self.profile.adapter().last_answer(&self.own_transcript(root)?)
    }
}

/// The start of the task's latest session: resumed by its id, or the
/// latest in its folder when the id is not known.
pub fn start_of(session: Option<&crate::state::AgentSession>) -> Start {
    match session.and_then(|s| s.id.clone()) {
        Some(id) => Start::Resume(id),
        None => Start::Last,
    }
}

#[cfg(test)]
mod sessions_tests {
    use super::*;

    #[test]
    fn the_same_agent_with_the_same_store_shares_sessions() {
        let chat = Profile { kind: Kind::Claude, acp: true, ..Default::default() };
        let term = Profile { kind: Kind::Claude, ..Default::default() };
        assert!(shares_sessions(&chat, &term));
        let other = Profile { kind: Kind::Claude, env: [("CLAUDE_CONFIG_DIR".to_string(), "/elsewhere".to_string())].into(), ..Default::default() };
        assert!(!shares_sessions(&chat, &other), "another account's sessions");
        assert!(!shares_sessions(&chat, &Profile { kind: Kind::OpenCode, ..Default::default() }));
        assert!(!shares_sessions(&Profile { kind: Kind::Codex, ..Default::default() }, &Profile { kind: Kind::Codex, acp: true, ..Default::default() }), "not known to");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, kind: Kind, command: &str) -> Profile {
        Profile { id: id.into(), name: id.into(), kind, command: command.into(), env: BTreeMap::new(), ..Default::default() }
    }

    /// A chat profile made with an older adapter of the app's runs today's; one the user wrote stays.
    #[test]
    fn an_older_adapter_of_the_app_s_runs_today_s() {
        let old = "npx -y @agentclientprotocol/claude-agent-acp@0.108.0 --hide-claude-auth";
        assert_eq!(Kind::Claude.acp_command_now(old), CLAUDE_ACP);
        assert_eq!(Kind::Glm.acp_command_now(old), CLAUDE_ACP);
        let own = "npx -y @agentclientprotocol/claude-agent-acp@0.108.0";
        assert_eq!(Kind::Claude.acp_command_now(own), own);
        assert_eq!(Kind::OpenCode.acp_command_now("opencode acp"), "opencode acp");
    }

    #[test]
    fn kinds_by_program() {
        assert_eq!(Kind::detect("claude --model opus"), Kind::Claude);
        assert_eq!(Kind::detect("/usr/local/bin/codex"), Kind::Codex);
        assert_eq!(Kind::detect("opencode"), Kind::OpenCode);
        assert_eq!(Kind::detect("kimi --model k2"), Kind::Kimi);
        assert_eq!(Kind::detect("/home/me/.local/bin/agy"), Kind::Antigravity);
        assert_eq!(Kind::detect("aider --yes"), Kind::Generic);
        assert_eq!(Kind::detect(""), Kind::Generic);
    }

    #[test]
    fn a_kind_of_a_newer_build_is_any_other_program() {
        let read = |json: &str| serde_json::from_str::<Profile>(json).unwrap().kind;
        assert_eq!(read(r#"{"kind":"kimi"}"#), Kind::Kimi);
        assert_eq!(read(r#"{"kind":"glm"}"#), Kind::Glm);
        assert_eq!(read(r#"{"kind":"something-new"}"#), Kind::Generic);
        assert_eq!(serde_json::to_string(&Kind::Antigravity).unwrap(), r#""antigravity""#);
        let glm = Profile { kind: Kind::Glm, ..Default::default() };
        assert!(!shares_sessions(&glm, &Profile::claude_code()), "GLM's thinking, signed, is refused by Anthropic's endpoint");
    }

    #[test]
    fn an_older_command_becomes_a_profile() {
        assert_eq!(Profile::from_command("claude"), Profile::claude_code());
        let opus = Profile::from_command(" claude --model opus ");
        assert_eq!((opus.id.as_str(), opus.name.as_str(), opus.command.as_str()), ("claude", "Claude Code", "claude --model opus"));
        let aider = Profile::from_command("/opt/bin/aider --yes");
        assert_eq!((aider.kind, aider.name.as_str(), aider.letter().as_str()), (Kind::Generic, "aider", "A"));
    }

    #[test]
    fn a_task_runs_its_own_then_its_projects_then_the_default() {
        let all = [profile("claude", Kind::Claude, "claude"), profile("codex", Kind::Codex, "codex"), profile("work", Kind::Claude, "claude")];
        let id = |p: Option<&Profile>| p.map(|p| p.id.clone());
        assert_eq!(id(resolve(&all, &[], None, "claude")).as_deref(), Some("claude"));
        assert_eq!(id(resolve(&all, &[], Some("codex"), "claude")).as_deref(), Some("codex"));
        assert_eq!(id(resolve(&all, &["work"], Some("codex"), "claude")).as_deref(), Some("work"));
        assert_eq!(id(resolve(&all, &["codex", "work"], None, "claude")).as_deref(), Some("codex"), "the session it runs, over the one it was made with");
        assert_eq!(id(resolve(&all, &["gone"], Some("gone too"), "codex")).as_deref(), Some("codex"), "what was removed counts as none");
        assert_eq!(id(resolve(&all, &[], None, "gone")).as_deref(), Some("claude"));
        assert!(resolve(&[], &[], None, "claude").is_none());
    }

    #[test]
    fn letters_and_env() {
        let mut work = profile("w", Kind::Claude, "claude");
        work.name = "Work account".into();
        assert_eq!(work.letter(), "W");
        // A mark of its own over the agent's letter, and kept with the profile.
        let personal = Profile { kind: Kind::Claude, name: "Claude Code".into(), mark: " Me ".into(), color: 2, ..Default::default() };
        assert_eq!(personal.letter(), "Me");
        let saved = serde_json::to_string(&personal).unwrap();
        let back: Profile = serde_json::from_str(&saved).unwrap();
        assert_eq!((back.mark.as_str(), back.color), (" Me ", 2));
        assert!(!serde_json::to_string(&Profile::default()).unwrap().contains("mark"), "none written when unset");
        assert_eq!(profile("c", Kind::Claude, "claude").letter(), "c".to_uppercase());
        let env = Profile::parse_env("CLAUDE_CONFIG_DIR=~/.claude-work\n# a note\nexport CODEX_HOME=\"/x/y\"\n\nbroken");
        assert_eq!(env.get("CODEX_HOME").map(String::as_str), Some("/x/y"));
        work.env = env;
        let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
        assert_eq!(work.var("CLAUDE_CONFIG_DIR"), Some(format!("{home}/.claude-work")));
        assert_eq!(work.env.len(), 2);
    }

    #[test]
    fn ids_are_new() {
        let all = [profile("codex", Kind::Codex, "codex")];
        assert_eq!(new_profile_id("Codex", &all), "codex-2");
        assert_eq!(new_profile_id("Claude — work", &all), "claude---work");
        let id = uuid();
        assert_eq!((id.len(), &id[14..15]), (36, "4"));
        assert_ne!(uuid(), uuid());
    }

    #[test]
    fn restart_resumes() {
        let launch = Launch::new(Profile::claude_code(), Start::New(Some("abc".into())), None);
        assert_eq!(launch.again().start, Start::Resume("abc".into()));
        let legacy = Launch { start: Start::Last, ..launch.clone() };
        assert_eq!(legacy.again().start, Start::Last);
        assert_eq!(flag_value("claude --model opus", &["--model"]), Some("opus"));
        assert_eq!(flag_value("codex -m=o3", &["-m", "--model"]), Some("o3"));
        assert!(has_flag("claude --resume=x", &["--resume"]) && !has_flag("claude", &["--resume"]));
    }
}
