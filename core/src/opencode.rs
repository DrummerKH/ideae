//! OpenCode started for a task (`ideae --opencode opencode -m p/m --session
//! ses_1`, `ideae-server --opencode …` on another machine): a profile's
//! command as 1.x takes it, run as it is by a 1.x, put as 2.x takes it for
//! a 2.x. Here and not in the window, since only the machine and the shell
//! the agent runs in know which one it is, and an upgrade changes it.
//!
//! What 2.x does otherwise (packages/cli/src/commands/commands.ts,
//! v2.6.6):
//! - its sessions run in a background service all its windows share, which
//!   has neither a task's variables nor its config: `--standalone` gives
//!   each task a server of its own, which ends when what started it does
//!   (services/standalone.ts: its stdin is the lease). The user's service
//!   is left alone.
//! - its TUI has no `--model` and `--agent`: the config's `model` and
//!   `default_agent`, given for the session by `OPENCODE_CONFIG_CONTENT`.
//! - nor `--fork`: `session.fork` of its API, before it starts.
//! - `run` has no `--dir`: it works where it is started.
//! - its todo list is off unless `OPENCODE_FLAGS` has `todo`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const CONTENT_ENV: &str = "OPENCODE_CONFIG_CONTENT";
const FLAGS_ENV: &str = "OPENCODE_FLAGS";
/// Tells ideae's plugin that a 1.x loads it.
const FIRST_ENV: &str = "IDEAE_OPENCODE_1";

/// How a 2.x is started for what was asked in 1.x's words.
#[derive(Debug, Default, PartialEq)]
struct Plan {
    args: Vec<String>,
    env: Vec<(String, String)>,
    dir: Option<PathBuf>,
    /// The session to make a copy of first, and go on in that.
    fork: Option<String>,
}

/// `ideae --opencode <program> <args…>`: becomes OpenCode (unix), or, where
/// a program cannot (Windows), prints the PowerShell line that starts it;
/// `run`, which has no terminal, it runs there itself. The exit code.
pub fn run(args: &[String]) -> i32 {
    let (vars, args) = assignments(args);
    for (name, value) in vars {
        // SAFETY: the process has this thread alone yet.
        unsafe { std::env::set_var(name, value) };
    }
    if args.is_empty() {
        eprintln!("usage: --opencode <opencode> [args…]");
        return 2;
    }
    let (program, args) = args.split_at(program_len(args));
    #[cfg(unix)]
    let found = by_shell(program, std::env::var("SHELL").ok().as_deref(), &std::env::var("PATH").unwrap_or_default());
    #[cfg(unix)]
    let program = found.as_deref().unwrap_or(program);
    let mut plan = match is_v2(program) {
        true => plan(args, |name| std::env::var(name).ok()),
        false => Plan { args: args.to_vec(), env: vec![(FIRST_ENV.into(), "1".into())], ..Plan::default() },
    };
    if let Some(from) = plan.fork.take() {
        match fork(program, &from) {
            Ok(id) => plan.args.extend(["--session".into(), id]),
            Err(e) => {
                eprintln!("ideae: the conversation {from} could not be copied: {e}");
                return 1;
            }
        }
    }
    start(program, plan)
}

/// Variables set in front of a command, as a shell takes them (`A=1 opencode`).
fn assignments(args: &[String]) -> (Vec<(&str, &str)>, &[String]) {
    let named = |arg: &str| arg.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && arg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let vars: Vec<_> = args.iter().map_while(|a| a.split_once('=').filter(|(name, _)| named(name))).collect();
    let rest = &args[vars.len()..];
    (vars, rest)
}

/// Programs that start another one given to them, OpenCode among their words.
const STARTERS: [&str; 17] = ["env", "nice", "ionice", "nohup", "time", "stdbuf", "caffeinate", "systemd-run", "firejail", "bunx", "npx", "pnpx", "bun", "npm", "pnpm", "yarn", "mise"];

/// Those that take a package to run a program of: `mise exec opencode@2 -- opencode`.
const PACKAGED: [&str; 7] = ["bunx", "npx", "pnpx", "npm", "pnpm", "yarn", "mise"];

/// How many of a command's words are the program: more than one when
/// another starts OpenCode (`env -u X opencode`, `bunx opencode-ai@2`).
pub fn program_len(words: &[String]) -> usize {
    let file = |word: &str| word.rsplit(['/', '\\']).next().unwrap_or(word).to_string();
    let bare = |name: &str| [".exe", ".cmd", ".bat", ".ps1"].iter().find_map(|end| name.strip_suffix(end)).unwrap_or(name).to_string();
    let first = words.first().map(|w| bare(&file(w))).unwrap_or_default();
    if !STARTERS.contains(&first.as_str()) {
        return 1.min(words.len());
    }
    let packaged = PACKAGED.contains(&first.as_str());
    let is_opencode = |word: &str| {
        // A package's: its version after it, a scope before it.
        if word.starts_with("@opencode/") {
            return true;
        }
        let name = file(word);
        let name = bare(name.split('@').next().unwrap_or_default());
        name.strip_prefix("opencode").is_some_and(|rest| rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    };
    let find = |from: usize| {
        let mut at = from;
        while let Some(word) = words.get(at) {
            let takes_value = match first.as_str() {
                "env" => matches!(word.as_str(), "-u" | "--unset" | "-C" | "--chdir"),
                _ => packaged && matches!(word.as_str(), "-p" | "--package"),
            };
            if takes_value {
                at += 2;
                continue;
            }
            // An option or a variable, whatever it is of: not the program.
            if !word.starts_with('-') && !word.contains('=') && is_opencode(word) {
                return Some(at + 1);
            }
            at += 1;
        }
        None
    };
    // The packages come before the `--`, what is run after it.
    let after = words.iter().position(|w| w == "--").filter(|_| packaged);
    after.and_then(|at| find(at + 1).filter(|end| *end == at + 2)).or_else(|| find(1)).unwrap_or(1)
}

/// A name no program has here is one of the user's shell's, an alias or a
/// function: started by that shell, as when it was typed there.
#[cfg(unix)]
fn by_shell(program: &[String], shell: Option<&str>, path: &str) -> Option<Vec<String>> {
    use std::os::unix::fs::PermissionsExt as _;
    let name = program.first()?;
    let runs = |file: PathBuf| file.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.')) || std::env::split_paths(path).any(|dir| runs(dir.join(name))) {
        return None;
    }
    let shell = shell?;
    let line = match Path::new(shell).file_name()?.to_str()? {
        "fish" => return Some([shell, "-ic", &format!("{name} $argv")].map(String::from).into_iter().chain(program[1..].iter().cloned()).collect()),
        "bash" | "zsh" | "ksh" => format!("{name} \"$@\""),
        _ => return None,
    };
    Some([shell, "-ic", &line, name].map(String::from).into_iter().chain(program[1..].iter().cloned()).collect())
}

/// Whether `program` is a 2.x or later. One that does not start is not:
/// it is started as asked, and says why itself.
pub fn is_v2(program: &[String]) -> bool {
    let printed = |arg: &str| {
        let out = asked(program).arg(arg).env_remove(CONTENT_ENV).stdin(Stdio::null()).stderr(Stdio::piped()).output().ok()?;
        Some(format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    let version = printed("--version");
    match version.as_deref().and_then(major) {
        Some(0) => printed("--help").is_some_and(|help| help.contains("--standalone")),
        // It says its name; another program that starts it (`env`) says its own.
        Some(major) => major >= 2 && version.is_some_and(|v| v.to_lowercase().contains("opencode")),
        None => false,
    }
}

/// The major version in what `--version` prints: `1.19.6`, `opencode
/// v2.6.6`. 0 is a build of a branch, of either.
fn major(printed: &str) -> Option<u32> {
    printed.split_whitespace().find_map(|word| {
        let (major, rest) = word.strip_prefix('v').unwrap_or(word).split_once('.')?;
        rest.starts_with(|c: char| c.is_ascii_digit()).then(|| major.parse().ok())?
    })
}

fn plan(args: &[String], var: impl Fn(&str) -> Option<String>) -> Plan {
    let runs = args.first().is_some_and(|a| a == "run");
    // Another command of its own (`opencode mini`, `acp`): as it is.
    if !runs && args.first().is_some_and(|a| !a.starts_with('-') && !Path::new(a).is_dir()) {
        return Plan { args: args.to_vec(), ..Plan::default() };
    }
    let mut plan = Plan::default();
    let (mut model, mut agent, mut session, mut fork, mut server, mut goes_on) = (None, None, None, false, false, false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            plan.args.push(arg.clone());
            plan.args.extend(rest.cloned());
            break;
        }
        let (flag, given) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with('-') => (flag, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || given.clone().or_else(|| rest.next().cloned());
        match flag {
            "-m" | "--model" if !runs => model = value(),
            "--agent" if !runs => agent = value(),
            "--dir" if runs => plan.dir = value().map(PathBuf::from),
            "--fork" if !runs => fork = true,
            "-s" | "--session" if !runs => session = value(),
            _ => {
                goes_on |= matches!(flag, "-c" | "--continue" | "-s" | "--session");
                server |= matches!(flag, "--standalone" | "--server");
                plan.args.push(arg.clone());
            }
        }
    }
    // Before the words of a question, which may begin with a `--`.
    let at = usize::from(runs);
    if !server {
        plan.args.insert(at, "--standalone".into());
    }
    let content = var(CONTENT_ENV).filter(|c| !c.trim().is_empty());
    match serde_json::from_str::<Value>(content.as_deref().unwrap_or("{}")) {
        Ok(Value::Object(mut config)) => {
            let before = config.clone();
            config.extend(model.map(|m| ("model".to_string(), json!(m))));
            config.extend(agent.map(|a| ("default_agent".to_string(), json!(a))));
            // ideae's tools as tools: not to be called from a script alone. A key an older 1.x refuses its config for.
            if let Some(server) = config.get_mut("mcp").and_then(|mcp| mcp.get_mut("ideae")).and_then(Value::as_object_mut) {
                server.entry("codemode").or_insert(json!(false));
            }
            if config != before {
                plan.env.push((CONTENT_ENV.into(), Value::Object(config).to_string()));
            }
        }
        _ if model.is_some() || agent.is_some() => eprintln!("ideae: {CONTENT_ENV} is not plain JSON: the model and agent of the command are left out"),
        _ => {}
    }
    if runs {
        // Not the folder's latest session afterwards, which `--continue` goes on with.
        if !goes_on {
            plan.args.insert(at, "--archived".into());
        }
        return plan;
    }
    match (session, fork) {
        (Some(id), true) => plan.fork = Some(id),
        (Some(id), false) => plan.args.extend(["--session".into(), id]),
        // Of the latest: it has no such flag, and says so.
        (None, true) => plan.args.push("--fork".into()),
        (None, false) => {}
    }
    let flags = var(FLAGS_ENV).unwrap_or_default();
    if !flags.split(',').any(|f| matches!(f.trim(), "todo" | "-todo")) {
        let flags = if flags.trim().is_empty() { "todo".to_string() } else { format!("{flags},todo") };
        plan.env.push((FLAGS_ENV.into(), flags));
    }
    plan
}

/// A copy of the session, by OpenCode's API: its id. Moved to this folder
/// when the one it is of worked in another: it would go on there.
fn fork(program: &[String], from: &str) -> Result<String, String> {
    let api = |operation: &str, session: &str, body: Value| -> Result<Value, String> {
        let mut command = asked(program);
        command.args(["--standalone", "api", operation, "--param", &format!("sessionID={session}"), "-d", &body.to_string()]);
        let out = command.env_remove(CONTENT_ENV).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
        let said = String::from_utf8_lossy(&out.stdout);
        // After what an interactive shell's rc file may say.
        let value: Value = serde_json::from_str(said.find('{').and_then(|at| said.get(at..)).unwrap_or_default().trim()).unwrap_or(Value::Null);
        if out.status.success() {
            return Ok(value);
        }
        let error = String::from_utf8_lossy(&out.stderr);
        Err(value["message"].as_str().map_or_else(|| error.trim().to_string(), str::to_string))
    };
    let copy = api("session.fork", from, json!({}))?;
    let id = copy["data"]["id"].as_str().ok_or("no id of the copy")?.to_string();
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let there = copy["data"]["location"]["directory"].as_str().map(Path::new);
    if there.is_some_and(|there| real(there) != real(&here)) {
        api("session.move", &id, json!({ "directory": here }))?;
    }
    Ok(id)
}

fn words(program: &[String]) -> Command {
    let mut command = crate::procs::command(&program[0]);
    command.args(&program[1..]);
    command
}

/// One asked something before it starts, in a session of its own: an
/// interactive shell among its words would take the terminal.
fn asked(program: &[String]) -> Command {
    #[allow(unused_mut)]
    let mut command = words(program);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            })
        };
    }
    command
}

#[cfg(unix)]
fn start(program: &[String], plan: Plan) -> i32 {
    use std::os::unix::process::CommandExt as _;
    let e = command(program, &plan).exec();
    eprintln!("ideae: {}: {e}", program[0]);
    127
}

#[cfg(not(unix))]
fn start(program: &[String], plan: Plan) -> i32 {
    if plan.args.first().is_none_or(|a| a != "run") {
        println!("{}", powershell(program, &plan));
        return 0;
    }
    match command(program, &plan).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("ideae: {}: {e}", program[0]);
            127
        }
    }
}

fn command(program: &[String], plan: &Plan) -> Command {
    let mut command = words(program);
    command.args(&plan.args).envs(plan.env.iter().map(|(k, v)| (k, v)));
    if let Some(dir) = &plan.dir {
        command.current_dir(dir);
    }
    command
}

#[cfg_attr(unix, allow(dead_code))]
fn powershell(program: &[String], plan: &Plan) -> String {
    let quote = crate::shell::powershell;
    let env: String = plan.env.iter().map(|(k, v)| format!("$env:{k}={}; ", quote(v))).collect();
    let args: String = program[1..].iter().chain(&plan.args).map(|a| format!(" {}", quote(a))).collect();
    format!("{env}& {}{args}", quote(&program[0]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planned(line: &str, vars: &[(&str, &str)]) -> Plan {
        let args: Vec<String> = line.split_whitespace().map(String::from).collect();
        plan(&args, |name| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string()))
    }

    fn env<'a>(plan: &'a Plan, name: &str) -> Option<&'a str> {
        plan.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    #[test]
    fn versions() {
        assert_eq!(major("1.19.6\n"), Some(1));
        assert_eq!(major("opencode v2.6.6\n"), Some(2));
        assert_eq!(major("opencode v12.0.0-beta.1"), Some(12));
        assert_eq!(major("0.0.0-dev-202611170722"), Some(0));
        assert_eq!(major("sh: opencode: not found."), None);
        assert!(!is_v2(&["/nowhere/opencode".into()]));
        assert!(cfg!(windows) || !is_v2(&["env".into()]), "a version of its own");
    }

    #[test]
    fn started_by_another_program() {
        let of = |line: &str| program_len(&line.split_whitespace().map(String::from).collect::<Vec<_>>());
        assert_eq!((of("opencode -m a/b"), of("/opt/oc --dir /x/opencode"), of("")), (1, 1, 0));
        assert_eq!((of("env -u HTTP_PROXY A=1 opencode -m a/b"), of("bunx opencode-ai@latest"), of("npx -y @opencode/cli -c"), of("env A=1 other")), (5, 2, 3, 1));
        assert_eq!((of("env OPENCODE_X=1 opencode -c"), of("env OPENCODE_CONFIG=/x/opencode.json opencode"), of("env -u OPENCODE_X -C /x/opencode opencode")), (3, 3, 6), "its variables and folders are not it");
        assert_eq!((of("mise exec opencode@2 -- opencode -c"), of("npx -y opencode-ai@2 -- -c"), of("npx -p opencode-ai opencode"), of("env opencode -- /x/opencode")), (5, 3, 4, 2));
    }

    #[cfg(unix)]
    #[test]
    fn a_name_of_the_shell_s() {
        let of = |program: &str, shell: &str| by_shell(&[program.to_string()], Some(shell), "/usr/bin:/bin").map(|w| w.join(" "));
        assert_eq!(of("oc", "/bin/bash").as_deref(), Some("/bin/bash -ic oc \"$@\" oc"));
        assert_eq!(of("oc", "/usr/bin/fish").as_deref(), Some("/usr/bin/fish -ic oc $argv"));
        assert_eq!((of("sh", "/bin/bash"), of("/none/oc", "/bin/bash"), of("oc", "/bin/tcsh")), (None, None, None));
    }

    #[test]
    fn ideae_s_tools_are_tools() {
        let args = ["-c".to_string()];
        let p = plan(&args, |name| (name == CONTENT_ENV).then(|| r#"{"mcp":{"ideae":{"type":"local"}}}"#.into()));
        let given: Value = serde_json::from_str(&p.env[0].1).unwrap();
        assert_eq!((p.env[0].0.as_str(), given), (CONTENT_ENV, json!({ "mcp": { "ideae": { "type": "local", "codemode": false } } })));
    }

    #[test]
    fn variables_in_front() {
        let args: Vec<String> = ["A=1", "B_2=x=y", "opencode", "--model=a"].map(String::from).to_vec();
        assert_eq!(assignments(&args), (vec![("A", "1"), ("B_2", "x=y")], &args[2..]));
        assert!(assignments(&args[2..]).0.is_empty());
    }

    #[test]
    fn a_task_has_a_server_of_its_own_and_its_model() {
        let p = planned("-m anthropic/claude-sonnet-5-5 --auto --session ses_1", &[(CONTENT_ENV, r#"{"plugin":["file:///p"]}"#)]);
        assert_eq!(p.args, ["--standalone", "--auto", "--session", "ses_1"]);
        assert_eq!(serde_json::from_str::<Value>(env(&p, CONTENT_ENV).unwrap()).unwrap(), json!({ "plugin": ["file:///p"], "model": "anthropic/claude-sonnet-5-5" }));
        assert_eq!((env(&p, FLAGS_ENV), p.fork.as_deref()), (Some("todo"), None));
        let p = planned("--model=a/b --agent plan --continue", &[(CONTENT_ENV, r#"{"model":"c/d"}"#), (FLAGS_ENV, "artifacts")]);
        assert_eq!(p.args, ["--standalone", "--continue"]);
        assert_eq!(serde_json::from_str::<Value>(env(&p, CONTENT_ENV).unwrap()).unwrap(), json!({ "model": "a/b", "default_agent": "plan" }), "the command's over the config's");
        assert_eq!(env(&p, FLAGS_ENV), Some("artifacts,todo"));
        // The user's own choices stand.
        let p = planned("--server http://h:1", &[(FLAGS_ENV, "-todo")]);
        assert_eq!((p.args.join(" ").as_str(), p.env.len()), ("--server http://h:1", 0));
        // A config that is not plain JSON is not written over.
        assert_eq!(env(&planned("-m a/b", &[(CONTENT_ENV, "{ // mine\n}")]), CONTENT_ENV), None);
    }

    #[test]
    fn a_copy_is_made_before_it_starts() {
        let p = planned("--session ses_1 --fork", &[]);
        assert_eq!((p.args, p.fork.as_deref()), (vec!["--standalone".to_string()], Some("ses_1")));
        assert_eq!(planned("--continue --fork", &[]).args, ["--standalone", "--continue", "--fork"], "refused by OpenCode, not dropped");
    }

    #[test]
    fn one_question_and_other_commands() {
        let p = planned("run --model a/b --dir /tmp/judge Answer --this", &[]);
        assert_eq!(p.args, ["run", "--archived", "--standalone", "--model", "a/b", "Answer", "--this"]);
        assert_eq!((p.dir.as_deref(), p.env.len()), (Some(Path::new("/tmp/judge")), 0));
        assert_eq!(planned("run -s ses_1 more", &[]).args, ["run", "--standalone", "-s", "ses_1", "more"]);
        assert_eq!(planned("mini --model a/b", &[]), Plan { args: vec!["mini".into(), "--model".into(), "a/b".into()], ..Plan::default() });
    }

    #[test]
    fn a_line_for_powershell() {
        let p = Plan { args: vec!["--session".into(), "it's".into()], env: vec![(FLAGS_ENV.into(), "todo".into())], ..Plan::default() };
        assert_eq!(powershell(&["opencode".into()], &p), "$env:OPENCODE_FLAGS='todo'; & 'opencode' '--session' 'it''s'");
    }
}
