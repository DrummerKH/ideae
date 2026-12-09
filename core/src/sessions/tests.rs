use super::*;
use serde_json::json;

fn tool_use(id: &str, name: &str, input: serde_json::Value) -> String {
    json!({ "type": "assistant", "cwd": "/w/t", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } }).to_string()
}

fn result(id: &str, error: bool, text: &str) -> String {
    json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": error, "content": text }] } }).to_string()
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ideae-sessions-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn claude(paths: &[PathBuf]) -> Vec<Transcript> {
    paths.iter().map(|p| Transcript::new(p.clone(), Kind::Claude, Of::Main)).collect()
}

fn none() -> BTreeSet<String> {
    BTreeSet::new()
}

/// A session made of events, as findings see it.
fn entry(of: Of, mtime: u64, events: Vec<Event>) -> Entry {
    let mut digest = Digest::default();
    for e in events {
        digest.take(e);
    }
    Entry { of, mtime, digest, ..Entry::default() }
}

fn run(command: &str, ok: bool) -> Event {
    Event::ToolCall(ToolCall::of(Call::run(command), ok, None, if ok { "ok" } else { "Exit code 2\nerror: no such flag" }))
}

fn edit(path: &str) -> Event {
    Event::Edit { path: path.into() }
}

fn used(input: u64) -> Event {
    Event::Usage { tokens: Tokens { input, ..Tokens::default() }, cost: None }
}

fn index(entries: Vec<(&str, Entry)>) -> Index {
    Index { version: VERSION, files: entries.into_iter().map(|(p, e)| (PathBuf::from(p), e)).collect(), dropped_to: 0 }
}

fn keys(found: &[Finding]) -> Vec<&str> {
    found.iter().map(|f| f.key.as_str()).collect()
}

#[test]
fn a_command_is_known_by_what_it_does() {
    assert_eq!(command_head("cd /w && RUST_LOG=1 cargo test -p core --lib"), "cargo test");
    assert_eq!(command_head("npm run build -- --prod | tail"), "npm run build");
    assert_eq!(command_head("timeout 60 ./scripts/check.sh"), "check.sh");
    assert_eq!(command_head("git -C x status"), "git");
    assert_eq!(command_head("echo hi; pytest tests/"), "pytest");
    assert!(Call::run("cd x && cargo test -p a").is_test() && Call::run("python -m pytest -q").is_test() && Call::run("./scripts/check.sh").is_test());
    assert!(!Call::run("cargo build").is_test() && !Call::run("git status").is_test());
    assert_eq!(Call::run("cargo test --lib").allow_rule(), "Bash(cargo test:*)");
}

#[test]
fn what_looks_like_a_secret_is_masked() {
    assert_eq!(mask("curl -H token=abc https://x"), "curl -H token=••• https://x");
    assert_eq!(mask("use Zq8a71bQwXk93LmP02rTvY5sNe4 now"), "use ••• now");
    assert_eq!(mask("--password hunter2 -u me"), "--password ••• -u me");
    assert_eq!(mask("cargo test --release"), "cargo test --release");
    assert_eq!(mask_text("a\nkey=v b"), "a\nkey=••• b");
}

/// A prompt is masked whole before it is cut: a secret where the cut
/// falls leaves nothing of itself.
#[test]
fn a_prompt_is_masked_before_it_is_cut() {
    let secret = "Zq8a71bQwXk93LmP02rTvY5sNe4Zq8a71bQwXk93LmP";
    let text = format!("{} and deploy with the token {secret} please, then tell me how it went", "considerably ".repeat(40));
    let mut digest = Digest::default();
    digest.take(Event::Prompt { text, at: 1 });
    let kept = &digest.prompts[0].text;
    assert!(kept.chars().count() <= SAID && !kept.contains("Zq8a71"), "{kept}");
    digest.take(Event::Prompt { text: "[Sent by ideae, not typed: the check failed after your turn.] Fix it and run it again please".into(), at: 2 });
    digest.take(Event::Prompt { text: "go on".into(), at: 3 });
    assert_eq!(digest.prompts.len(), 1, "what ideae sent and a command are not counted");
    // A list of what to do this time, or a long brief, is no rule to keep.
    digest.take(Event::Prompt { text: "Two things in this one please:\n1. the tab's icon is cut\n2. the title is lost when a page opens".into(), at: 4 });
    digest.take(Event::Prompt { text: "word ".repeat(70), at: 5 });
    assert_eq!(digest.prompts.len(), 1);
    assert_eq!(digest.turns, 4, "each is a turn all the same, ideae's not");
}

#[test]
fn alike_prompts_have_alike_signatures() {
    let a = signature("Run scripts/check.sh before you commit, and never push to main yourself.").unwrap();
    let b = signature("Please run scripts/check.sh before you commit, and never push to main yourself!").unwrap();
    let c = signature("Explain how the session store keeps its ids when the daemon restarts").unwrap();
    assert!(alike(&a, &b) >= 0.6, "{}", alike(&a, &b));
    assert!(alike(&a, &c) < 0.3);
    assert_eq!(signature("/compact keep the plan and the failing tests and all the rest"), None);
    assert!(signature("Проверь всё перед коммитом и не пушь в main сам, только через PR").is_some(), "any language");
}

#[test]
fn an_exit_code_is_read_where_it_is_said() {
    assert_eq!(exit_code("Exit code 101\nerror"), Some(101));
    assert_eq!(exit_code("Exit code: 1\nWall time: 3s"), Some(1));
    assert_eq!(exit_code("Chunk ID: 4\nWall time: 1s\nProcess exited with code 2\nOutput:"), Some(2));
    assert_eq!(exit_code("all fine"), None);
    assert_eq!(skill_of_path("/home/me/.claude/skills/release/SKILL.md").as_deref(), Some("release"));
    assert_eq!(skill_of_path("/w/docs/SKILL.md"), None);
}


fn failed(command: &str, output: &str) -> Event {
    Event::ToolCall(ToolCall::of(Call::run(command), false, None, output))
}

fn out(command: &str, chars: usize) -> Event {
    Event::ToolCall(ToolCall::of(Call::run(command), true, None, &"x".repeat(chars)))
}

fn read_ok(path: &str) -> Event {
    read(path, 100)
}

fn read(path: &str, chars: usize) -> Event {
    Event::ToolCall(ToolCall::of(Call::of("Read", &json!({ "file_path": path }), ""), true, None, &"x".repeat(chars)))
}

fn tool(name: &str, input: serde_json::Value, ok: bool) -> Event {
    Event::ToolCall(ToolCall::of(Call::of(name, &input, ""), ok, None, if ok { "ok" } else { "Error: invalid range" }))
}

fn find(index: &Index, ctx: &Context) -> Vec<Finding> {
    findings(index, &none(), ctx)
}

fn indexed(sessions: Vec<Vec<Event>>) -> Index {
    let entries: Vec<(String, Entry)> = sessions.into_iter().enumerate().map(|(n, events)| (format!("/p/s{n}.jsonl"), entry(Of::Main, 1, events))).collect();
    index(entries.iter().map(|(p, e)| (p.as_str(), e.clone())).collect())
}

fn the<'a>(found: &'a [Finding], key: &str) -> &'a Finding {
    found.iter().find(|f| f.key.starts_with(key)).unwrap_or_else(|| panic!("no {key} in {:?}", keys(found)))
}

/// A transcript read as it grows: what was read is not read again, a
/// file rewritten is read from its start, another kind under its name read
/// again as that.
#[test]
fn sessions_are_read_on_as_they_grow() {
    let dir = temp("read-on");
    let index = dir.join("p.idx");
    let mut files = Vec::new();
    for s in 0..3 {
        let file = dir.join(format!("s{s}.jsonl"));
        let lines = [
            tool_use("a", "Bash", json!({ "command": "cargo test --lib" })),
            result("a", true, "Exit code 101\nerror: no library targets found in package `app`"),
            tool_use("b", "Bash", json!({ "command": "cargo test --bin app" })),
            result("b", false, "ok"),
        ];
        std::fs::write(&file, lines.join("\n") + "\n").unwrap();
        files.push(file);
    }
    let first = update(&index, &claude(&files));
    let read = first.files[&files[0]].offset;
    assert!(read > 0 && first.files[&files[0]].digest.commands["cargo test"].fails == 1);
    use std::io::Write as _;
    let mut grow = std::fs::OpenOptions::new().append(true).open(&files[0]).unwrap();
    writeln!(grow, "{}", tool_use("f", "Bash", json!({ "command": "cargo test --lib" }))).unwrap();
    writeln!(grow, "{}", result("f", true, "error: no library targets found in package `app`")).unwrap();
    write!(grow, "{{\"type\":\"assi").unwrap();
    let again = update(&index, &claude(&files));
    let entry = &again.files[&files[0]];
    assert_eq!(entry.digest.commands["cargo test"].runs, 3, "read on, not again");
    assert!(entry.offset > read && entry.offset < std::fs::metadata(&files[0]).unwrap().len());
    let found = find(&again, &Context::default());
    let cmd = the(&found, "cmd:cargo test");
    assert!(matches!(&cmd.actions[0], Action::Rule { text } if text.contains("as `cargo test --bin app`, not as `cargo test --lib`") && text.contains("no library targets")), "{cmd:?}");
    assert!(cmd.lines[0].contains("+--bin +app −--lib") && cmd.title.contains("4 failed runs"), "{cmd:?}");
    assert!(cmd.weight > 0);
    let hidden: BTreeSet<String> = ["cmd:cargo test".to_string()].into();
    assert!(!findings(&again, &hidden, &Context::default()).iter().any(|f| f.key == "cmd:cargo test"));
    std::fs::write(&files[1], tool_use("z", "Bash", json!({ "command": "ls" })) + "\n").unwrap();
    let rewritten = update(&index, &claude(&files));
    assert!(!rewritten.files[&files[1]].digest.commands.contains_key("cargo test"));
    let as_codex = update(&index, &[Transcript::new(files[2].clone(), Kind::Codex, Of::Main)]);
    assert!(as_codex.files[&files[2]].digest.commands.is_empty() && as_codex.files.len() == 1, "the others gone");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Failing commands that are the work itself are no finding: a build
/// failing on what the agent is writing, run again the same once fixed; a
/// search finding nothing; a script of one use.
#[test]
fn failures_of_the_work_itself_are_not_findings() {
    let session = |n: usize| {
        vec![
            failed("cargo build", &format!("error[E0425]: cannot find value `x{n}` in this scope")),
            edit("src/a.rs"),
            run("cargo build", true),
            failed("grep -rn needle src", "Exit code 1"),
            failed("python3 -c 'print(1/0)'", "ZeroDivisionError"),
            failed("cat missing.txt", "No such file or directory"),
            failed("cargo test", "test result: FAILED. 3 passed; 1 failed"),
            run("cargo test", true),
        ]
    };
    let found = find(&indexed((0..4).map(session).collect()), &Context::default());
    assert!(found.is_empty(), "{:?}", keys(&found));
}

/// A tool failing a large share of its calls, far more than the others:
/// how the argument that changed before it worked is to be passed, by its
/// shape only. One failing as rarely as the rest is not told.
#[test]
fn a_tool_s_argument_fixed_again_and_again_is_a_rule() {
    let session = || {
        let mut events = Vec::new();
        for _ in 0..3 {
            events.push(tool("mcp__logs__search", json!({ "query": "status:500", "from": "2026-01-02" }), false));
            events.push(tool("mcp__logs__search", json!({ "query": "status:500", "from": "2026-01-02T00:00:00Z" }), true));
        }
        events.extend((0..10).map(|k| tool("mcp__docs__get", json!({ "id": k }), true)));
        events.push(tool("mcp__docs__get", json!({ "id": 2 }), false));
        events
    };
    let found = find(&indexed(vec![session(), session()]), &Context::default());
    assert_eq!(keys(&found), ["tool:mcp__logs__search"], "the other tool fails as rarely as tools do");
    let f = &found[0];
    assert!(matches!(&f.actions[0], Action::Rule { text } if text == "When calling `mcp__logs__search`, pass `from` as a time (YYYY-MM-DDTHH:MM:SSZ), not as a date (YYYY-MM-DD): such calls fail."), "{f:?}");
    assert!(matches!(&f.actions[1], Action::Task { .. }));
    assert!(!format!("{f:?}").contains("2026-01-02"), "no value, only its shape");
    assert!(f.title.contains("6 of 12 calls"), "{}", f.title);
}

/// A tool that refuses calls by a limit it states, whatever else changed
/// in the next call: the rule is its own words, the values of one call
/// left out. Its refusals are not the environment's.
#[test]
fn a_tool_s_stated_limit_is_the_rule() {
    let refused = |from: &str, tenant: &str| {
        Event::ToolCall(ToolCall::of(
            Call::of("mcp__logs__search", &json!({ "from": from, "tenant": tenant }), ""),
            false,
            None,
            &format!("window {from}..2026-02-20T00:00:00Z exceeds the maximum of 7 days; narrow the range"),
        ))
    };
    let session = |k: u32| {
        let mut events = vec![refused(&format!("2026-01-0{k}T00:00:00Z"), "a"), refused("2026-01-05T00:00:00Z", "abc"), refused("2026-01-06T00:00:00Z", "a")];
        events.push(tool("mcp__logs__search", json!({ "from": "2026-02-18T00:00:00Z", "tenant": "abcdef" }), true));
        events.extend((0..10).map(|n| tool("mcp__docs__get", json!({ "id": n }), true)));
        events
    };
    let found = find(&indexed(vec![session(1), session(2), session(3)]), &Context::default());
    assert_eq!(keys(&found), ["tool:mcp__logs__search"], "not the environment's");
    let f = &found[0];
    assert!(matches!(&f.actions[0], Action::Rule { text } if text.contains("exceeds the maximum of 7 days; narrow the range") && !text.contains("2026")), "{f:?}");
}

/// A chain of commands failing is no command written wrong: which of them
/// failed is not known.
#[test]
fn a_chain_is_not_a_command_written_wrong() {
    let session = || vec![failed("make build && git commit -m x", "Author identity unknown"), run("make build -j4 && git commit -m x", true)];
    assert!(!find(&indexed(vec![session(), session(), session()]), &Context::default()).iter().any(|f| f.key.starts_with("cmd:")));
    assert!(!Call::run("grep -rn pytest src").is_test(), "looking for tests runs none");
    let mut digest = Digest::default();
    for _ in 0..4 {
        digest.take(read_ok("src/a.rs"));
    }
    assert!(digest.loops.is_empty(), "a file read again is a re-read, not a wait");
    let read = |path: &str| Call::of("Read", &json!({ "file_path": path }), "/w/p").allow_rule();
    assert_eq!(read("/w/p/src/a.rs"), "Read");
    assert_eq!(read("/home/me/.cache/tool/x/y.txt"), "Read(//home/me/.cache/**)", "a file outside the project: its folder");
    assert_eq!(super::command_head("for f in *.rs; do wc -l $f; done"), "wc", "the loop's command");
    assert_eq!(super::command_head("-rln foo"), "");
}

/// One error from different commands in three sessions: the environment,
/// with its known fix. A test suite failing the same way is the work.
#[test]
fn an_error_of_the_environment_across_sessions_is_a_task() {
    let session = || {
        vec![
            failed("git commit -m 'a change'", "Author identity unknown\n*** Please tell me who you are."),
            failed("git commit --amend --no-edit", "Author identity unknown"),
            failed("cargo test", "test result: FAILED. 3 passed; 1 failed"),
            run("cargo test", true),
        ]
    };
    let found = find(&indexed(vec![session(), session(), session()]), &Context::default());
    assert_eq!(keys(&found).len(), 1, "{:?}", keys(&found));
    let f = the(&found, "env:");
    assert!(f.lines.iter().any(|l| l.contains("git config user.name")), "{f:?}");
    assert!(matches!(&f.actions[0], Action::Task { prompt, .. } if prompt.contains("Author identity unknown")));
    assert!(find(&indexed(vec![session(), session()]), &Context::default()).is_empty(), "two sessions are not yet a pattern");
}

/// Reading again what is still in the context is waste; read again after
/// a compaction, it is not.
#[test]
fn re_reads_in_the_same_context_are_waste() {
    let wasteful = || vec![read("src/big.rs", 40_000), edit("src/big.rs"), read("src/big.rs", 40_000), read("src/other.rs", 2_000)];
    let found = find(&indexed(vec![wasteful(), wasteful(), wasteful()]), &Context::default());
    let f = the(&found, "reread");
    assert_eq!(f.weight, 30_000);
    assert!(f.lines[1].contains("src/big.rs (3 times") && matches!(&f.actions[0], Action::Rule { text } if text.contains("offset and limit")), "{f:?}");
    let compacted = || vec![read("src/big.rs", 40_000), Event::Compact, read("src/big.rs", 40_000)];
    assert!(find(&indexed(vec![compacted(), compacted(), compacted()]), &Context::default()).is_empty());
}

#[test]
fn a_flood_of_output_is_a_rule_to_cut_it() {
    let found = find(&indexed(vec![vec![out("cargo build --release", 60_000), out("cargo build", 60_000)], vec![out("cargo build", 60_000)]]), &Context::default());
    let f = the(&found, "dump:cargo build");
    assert!(matches!(&f.actions[0], Action::Rule { text } if text.contains("`-q`") && text.contains("tail -n 80")), "{f:?}");
    assert!(find(&indexed(vec![vec![out("cargo build", 60_000), out("cargo build", 60_000), out("cargo build", 60_000)]]), &Context::default()).is_empty(), "one session");
}

/// A session calling a tool many times the project's median: a rule and
/// a question; a project whose every session calls it so: nothing.
#[test]
fn a_tool_called_far_more_than_usual_is_told() {
    let calls = |n: usize| (0..n).map(|k| tool("mcp__logs__search", json!({ "query": format!("id:{k}") }), true)).collect::<Vec<_>>();
    let found = find(&indexed(vec![calls(3), calls(4), calls(2), calls(60)]), &Context::default());
    let f = the(&found, "calls:mcp__logs__search:s3");
    assert!(matches!(&f.actions[0], Action::Rule { .. }) && matches!(&f.actions[1], Action::AskWhy { transcript, .. } if transcript == Path::new("/p/s3.jsonl")), "{f:?}");
    assert!(find(&indexed(vec![calls(60), calls(55), calls(70)]), &Context::default()).is_empty());
    // A long session asks as often for each of your prompts: no loop.
    let long: Vec<Event> = (0..20).flat_map(|k| std::iter::once(said(&format!("Look into the next case of the report, number {k} of them, and tell me"))).chain(calls(3))).collect();
    assert!(find(&indexed(vec![calls(3), calls(4), calls(2), long]), &Context::default()).is_empty(), "per prompt, it is the usual");
    // Looking around in a shell, however often, is how agents work.
    let grep = |n: usize| (0..n).map(|k| run(&format!("grep -rn item{k} src"), true)).collect::<Vec<_>>();
    assert!(!find(&indexed(vec![grep(3), grep(4), grep(2), grep(80)]), &Context::default()).iter().any(|f| f.key.starts_with("calls:")));
}

fn said(text: &str) -> Event {
    Event::Prompt { text: text.into(), at: 0 }
}

/// Changes to one file followed by failing tests far more than the
/// project's other changes: a task to write down what it must keep; a
/// session going round on it: asked why.
#[test]
fn a_file_whose_changes_break_the_tests_is_told() {
    let breaks = || vec![edit("src/parser.rs"), failed("cargo test", "assertion failed: tokens == 3"), edit("src/parser.rs"), run("cargo test", true)];
    let fine = || vec![edit("src/view.rs"), run("cargo test", true)];
    let found = find(&indexed(vec![breaks(), breaks(), breaks(), fine(), fine(), fine(), fine(), fine(), fine()]), &Context::default());
    let f = the(&found, "breaks:src/parser.rs");
    assert!(f.lines[0].contains("in 3 of 3 sessions (100%), against 33%"), "{f:?}");
    assert!(matches!(&f.actions[0], Action::Task { prompt, .. } if prompt.contains("assertion failed")));
    // Where every session sees failing tests, one file's do not stand out.
    assert!(!find(&indexed(vec![breaks(), breaks(), breaks()]), &Context::default()).iter().any(|f| f.key.starts_with("breaks:")));
    let going_round: Vec<Event> = (0..6).flat_map(|_| [edit("src/parser.rs"), failed("cargo test", "assertion failed: tokens == 3")]).collect();
    let found = find(&indexed(vec![going_round, fine(), fine()]), &Context::default());
    assert!(matches!(&the(&found, "churn:src/parser.rs:s0").actions[0], Action::AskWhy { .. }));
}

/// A session costing more than three medians, with a cause: asked about;
/// as costly but with no cause in sight (long work): not.
#[test]
fn a_session_costing_three_medians_is_asked_about_with_its_cause() {
    let mut sessions: Vec<Vec<Event>> = (0..5).map(|n| vec![used(1000 + n * 10)]).collect();
    sessions.push(vec![used(9000), Event::Compact, Event::Compact]);
    let found = find(&indexed(sessions.clone()), &Context::default());
    let f = the(&found, "cost:s5");
    assert!(f.lines[0].contains("compacted 2 times") && matches!(&f.actions[0], Action::AskWhy { transcript, .. } if transcript == Path::new("/p/s5.jsonl")), "{f:?}");
    sessions[5] = vec![used(9000)];
    assert!(find(&indexed(sessions.clone()), &Context::default()).is_empty());
    // As costly, compacted as often, over nine prompts: long work, at the usual cost of a prompt.
    sessions[5] = (0..9).map(|k| said(&format!("Go on with the next part of the plan, part {k}, and report"))).chain([used(9000), Event::Compact, Event::Compact]).collect();
    assert!(find(&indexed(sessions), &Context::default()).is_empty(), "a long session is not a costly one");
}

#[test]
fn a_skill_never_loaded_is_told_as_a_guess() {
    let skill = |name: &str, since: u64| Skill { name: name.into(), path: PathBuf::from(format!("/w/.claude/skills/{name}/SKILL.md")), description: "Deploys the docs".into(), since, own: true };
    let ctx = Context { skills: vec![skill("deploy-docs", 0), skill("release", 0), skill("new", 100)], now: 1000, ..Context::default() };
    let mut entries: Vec<(String, Entry)> = (0..5).map(|n| (format!("/p/{n}.jsonl"), entry(Of::Main, 50, vec![]))).collect();
    entries.push(("/p/x.jsonl".into(), entry(Of::Question, 50, vec![Event::Skill { name: "plugin:release".into() }])));
    let found = find(&index(entries.iter().map(|(p, e)| (p.as_str(), e.clone())).collect()), &ctx);
    assert_eq!(keys(&found), ["skill:deploy-docs"], "release was loaded, new is newer than the sessions");
    assert!(found[0].heuristic && matches!(&found[0].actions[0], Action::Task { prompt, .. } if prompt.contains("Deploys the docs")));
}

/// Done without the tests in a quarter of the sessions that changed
/// files, five or more: a rule with the test command run here.
#[test]
fn done_without_the_tests_is_a_rule() {
    let tested = || vec![edit("a.rs"), run("cargo test -p x", true)];
    let untested = || vec![run("cargo test", true), edit("a.rs")];
    let mut sessions: Vec<Vec<Event>> = (0..5).map(|_| untested()).collect();
    sessions.extend((0..10).map(|_| tested()));
    let ctx = Context { now: 10_000, ..Context::default() };
    let found = find(&indexed(sessions.clone()), &ctx);
    let f = the(&found, "untested");
    assert!(matches!(&f.actions[0], Action::Rule { text } if text.contains("`cargo test`")), "{f:?}");
    assert!(f.title.contains("5 of 15 sessions"));
    assert!(find(&indexed(sessions.clone()), &Context { now: 100, ..Context::default() }).is_empty(), "still going");
    sessions.extend((0..10).map(|_| tested()));
    assert!(find(&indexed(sessions), &ctx).is_empty(), "5 of 25: the usual slip, not a habit");
}

/// What you said alike in three sessions: a rule of its text, masked;
/// not when the project's rules say it already.
#[test]
fn a_repeated_instruction_is_a_rule() {
    let said = |text: &str, at: u64| Event::Prompt { text: text.into(), at };
    let idx = index(vec![
        ("/p/a.jsonl", entry(Of::Main, 1, vec![said("Run scripts/check.sh before you commit, and never push to main yourself.", 1)])),
        ("/p/b.jsonl", entry(Of::Main, 1, vec![said("Please run scripts/check.sh before you commit, and never push to main yourself!", 2)])),
        ("/p/c.jsonl", entry(Of::Question, 1, vec![said("run scripts/check.sh before you commit and never push to main yourself, token=abc", 3)])),
        ("/p/d.jsonl", entry(Of::Main, 1, vec![said("Explain how the session store keeps its ids when the daemon restarts", 4)])),
    ]);
    let found = find(&idx, &Context::default());
    let f = the(&found, "said:");
    assert!(matches!(&f.actions[0], Action::Rule { text } if text.contains("token=•••")), "{f:?}");
    assert!(f.title.contains("in 3 sessions"));
    let rules = Context { rules: "# Rules\n- Run scripts/check.sh before you commit and never push to main yourself.\n".into(), ..Context::default() };
    assert!(find(&idx, &rules).is_empty(), "said in the rules");
    let two = index(idx.files.iter().take(2).map(|(p, e)| (p.to_str().unwrap(), e.clone())).collect());
    assert!(find(&two, &Context::default()).is_empty());
    // One prompt in three files, its session continued twice: said once.
    let copied = index(["/p/a.jsonl", "/p/a2.jsonl", "/p/a3.jsonl"].iter().map(|p| (*p, entry(Of::Main, 1, vec![said("Run scripts/check.sh before you commit, and never push to main yourself.", 7)]))).collect());
    assert!(find(&copied, &Context::default()).is_empty());
}

#[test]
fn a_tool_waited_for_is_offered_to_allow() {
    let asked = |command: &str, refused: bool| {
        let mut call = ToolCall::of(Call::run(command), true, None, "ok");
        call.asked = true;
        call.refused = refused;
        call.waited = 40;
        Event::ToolCall(call)
    };
    let found = find(
        &indexed(vec![vec![asked("cargo test", false), asked("cargo test -p a", false), asked("rm -rf x", true)], vec![asked("cargo test --lib", false), asked("rm -rf y", true), asked("rm -rf z", true)]]),
        &Context::default(),
    );
    assert_eq!(keys(&found), ["allow:Bash(cargo test:*)"]);
    assert_eq!(found[0].actions, [Action::Allow { rule: "Bash(cargo test:*)".into() }]);
    assert!(found[0].title.contains("2 min waiting"), "{}", found[0].title);
}

/// Every kind in one index: kept on disk and read back the same, a chat's
/// paths relative to its task.
#[test]
fn every_agent_s_transcripts_go_to_one_index() {
    let dir = temp("kinds");
    let folder = dir.join("projects/-w-t");
    std::fs::create_dir_all(folder.join("s-1/subagents")).unwrap();
    let main = folder.join("s-1.jsonl");
    let sub = folder.join("s-1/subagents/agent-a.jsonl");
    std::fs::write(&main, tool_use("e", "Edit", json!({ "file_path": "/w/t/src/lib.rs" })) + "\n" + &result("e", false, "ok") + "\n").unwrap();
    std::fs::write(&sub, tool_use("e", "Edit", json!({ "file_path": "/w/t/src/lib.rs" })) + "\n" + &result("e", false, "ok") + "\n").unwrap();
    let rollout = dir.join("rollout-2026-12-01T10-00-00-0199.jsonl");
    std::fs::write(&rollout, json!({ "type": "session_meta", "payload": { "id": "0199", "cwd": "/w/t" } }).to_string() + "\n").unwrap();
    let journal = dir.join("t-1234.jsonl");
    use crate::acp::thread::{Entry as Said, Location, Op, Tool};
    let tool = Tool { id: "x".into(), kind: "edit".into(), status: "completed".into(), locations: vec![Location { path: "/w/t/src/lib.rs".into(), line: None }], ..Tool::default() };
    let ops = [Op::Session { id: "s-1".into() }, Op::Push { entry: Said::Tool(tool) }];
    std::fs::write(&journal, ops.iter().map(|o| serde_json::to_string(o).unwrap() + "\n").collect::<String>()).unwrap();
    let transcripts = [
        Transcript::new(main.clone(), Kind::Claude, Of::Main),
        Transcript::new(sub.clone(), Kind::Claude, Of::Subagent),
        Transcript::new(rollout.clone(), Kind::Codex, Of::Main),
        Transcript { cwd: Some("/w/t".into()), ..Transcript::new(journal.clone(), Kind::Acp, Of::Main) },
    ];
    let index = update(&dir.join("p.idx"), &transcripts);
    assert_eq!(index.files.len(), 4);
    assert_eq!(index.files[&rollout].reading.session, "0199");
    assert_eq!(index.files[&sub].of, Of::Subagent);
    assert_eq!(index.files[&journal].digest.edits["src/lib.rs"], 1);
    assert_eq!(read_index(&dir.join("p.idx")), index);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_index_is_kept_under_its_bounds() {
    let dir = temp("bounds");
    let files: Vec<PathBuf> = (0..MOST_FILES + 20)
        .map(|n| {
            let f = dir.join(format!("{n}.jsonl"));
            std::fs::write(&f, tool_use("a", "Bash", json!({ "command": "ls" })) + "\n").unwrap();
            f
        })
        .collect();
    let index = update(&dir.join("p.idx"), &claude(&files));
    assert!(index.files.len() <= MOST_FILES && index.files.len() > MOST_FILES / 2, "{}", index.files.len());
    let again = update(&dir.join("p.idx"), &claude(&files));
    assert_eq!(again.files.keys().collect::<Vec<_>>(), index.files.keys().collect::<Vec<_>>(), "those let go are not read again to be let go again");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Findings are quick: a full index in well under a second or two, at
/// most [`SHOWN`] of them, the costliest first.
#[test]
fn findings_of_a_full_index_are_quick_and_few() {
    let entries: Vec<(String, Entry)> = (0..MOST_FILES)
        .map(|n| {
            let events: Vec<Event> = (0..MOST_PROMPTS)
                .map(|k| Event::Prompt { text: format!("please look at module {} part {} and say what the word{n} and the word{k} mean there", n % 7, k), at: k as u64 })
                .chain((0..20).map(|k| edit(&format!("src/{}.rs", (n + k) % 50))))
                .chain((0..20).map(|k| read(&format!("src/{}.rs", (n + k) % 9), 5_000)))
                .chain([failed("cargo test --lib", "error: no library targets"), run("cargo test --bin x", true), out(&format!("make t{}", n % 30), 60_000), used(1000 + n as u64)])
                .collect();
            (format!("/p/{n}.jsonl"), entry(Of::Main, 1, events))
        })
        .collect();
    let idx = index(entries.iter().map(|(p, e)| (p.as_str(), e.clone())).collect());
    let start = std::time::Instant::now();
    let found = find(&idx, &Context { now: 1 << 40, ..Context::default() });
    assert!(start.elapsed() < std::time::Duration::from_secs(2), "{:?}", start.elapsed());
    assert!(!found.is_empty() && found.len() <= 10);
    assert!(found.windows(2).all(|w| w[0].weight >= w[1].weight));
}
