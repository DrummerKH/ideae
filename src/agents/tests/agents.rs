use super::*;

/// A one-shot question is answered, or given up when its program never ends.
#[cfg(unix)]
#[test]
fn a_one_shot_question_has_an_end() {
    let asked = |script: &str| OneShot { program: "sh".into(), args: vec!["-c".into(), script.into()], env: Vec::new(), first: String::new(), answer: Answer::Printed };
    let within = std::time::Duration::from_secs(5);
    assert_eq!(asked("tr a-z A-Z").ask("title", None, within).unwrap().0, "TITLE");
    assert_eq!(asked("echo no >&2; exit 3").ask("", None, within).unwrap_err(), "no");
    let started = std::time::Instant::now();
    let gave_up = asked("sleep 30").ask("", None, std::time::Duration::from_millis(300)).unwrap_err();
    assert!(gave_up.starts_with("no answer"), "{gave_up}");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

/// What a one-shot question started ends with it at the deadline: a
/// helper it left in the background does not hold its output for good.
#[cfg(unix)]
#[test]
fn a_one_shot_question_ends_all_it_started() {
    let file = std::env::temp_dir().join(format!("ideae-one-shot-{}.pid", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let script = format!("sleep 30 & echo $! > {}; wait", ideae_core::shell::posix(&file.display().to_string()));
    let asked = OneShot { program: "sh".into(), args: vec!["-c".into(), script], env: Vec::new(), first: String::new(), answer: Answer::Printed };
    let started = std::time::Instant::now();
    let gave_up = asked.ask("", None, std::time::Duration::from_millis(500)).unwrap_err();
    assert!(gave_up.starts_with("no answer"), "{gave_up}");
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "not held by the helper's output");
    let helper: i32 = std::fs::read_to_string(&file).unwrap().trim().parse().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while ideae_core::procs::running(helper) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!ideae_core::procs::running(helper), "the background helper ended too");
    let _ = std::fs::remove_file(&file);
}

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
    assert_eq!(new_profile_id("Claude — work", &all), "claude-work");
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
