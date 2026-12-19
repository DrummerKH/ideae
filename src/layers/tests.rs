use super::*;

/// A space's snippets moved to Settings as it goes: its own kept, one it
/// turned off not turned off for every project.
#[test]
fn a_space_s_snippets_go_to_settings_not_its_turning_off() {
    let snippet = |id: &str, text: &str| Snippet { id: id.into(), text: text.into() };
    let mut settings = crate::state::Settings { prompts: vec![snippet("review", "Review it")], ..Default::default() };
    let space = Overrides { prompts: vec![snippet("review", ""), snippet("ship", "Ship it")], ..Default::default() };
    into_global(&space, &mut settings);
    assert_eq!(settings.prompts, [snippet("review", "Review it"), snippet("ship", "Ship it")]);
}

fn entry(id: &str, kind: Option<&str>, url: Option<&str>) -> Entry {
    Entry { id: id.into(), kind: kind.map(Into::into), url: url.map(Into::into), ..Default::default() }
}

/// Chrome reached from another machine is yours to allow, for a space
/// or a project of yours alone: a team's file can neither allow nor forbid it.
#[test]
fn a_team_never_says_whether_its_agents_drive_chrome_here() {
    let global = Overrides { remote_browser: Some(false), ..Default::default() };
    let team = Overrides { remote_browser: Some(true), ..Default::default() }.allowed_in(Layer::Team);
    assert_eq!(team.remote_browser, None, "a team's file cannot hold it");
    let mine = Overrides { remote_browser: Some(true), ..Default::default() };
    let resolved = resolve(&global, None, Some(&team), &mine);
    assert!(resolved.values.remote_browser);
    assert_eq!(resolved.from.remote_browser, Layer::Project);
    let space = Overrides { remote_browser: Some(true), ..Default::default() };
    let by_space = resolve(&global, Some(&space), None, &Overrides::default());
    assert!(by_space.values.remote_browser && by_space.from.remote_browser == Layer::Space);
    assert!(!resolve(&global, None, None, &Overrides::default()).values.remote_browser, "off unless allowed");
}

#[test]
fn the_most_specific_layer_that_sets_a_value_wins() {
    let global = Overrides { agent: Some("claude".into()), pull_requests: Some(true), ..Default::default() };
    let space = Overrides { agent: Some("codex".into()), language_servers: Some(false), ..Default::default() };
    let project = Overrides { language_servers: Some(true), ..Default::default() };
    let r = resolve(&global, Some(&space), None, &project);
    assert_eq!((r.values.agent.as_str(), r.from.agent), ("codex", Layer::Space));
    assert_eq!((r.values.language_servers, r.from.language_servers), (true, Layer::Project));
    assert_eq!((r.values.pull_requests, r.from.pull_requests), (true, Layer::Global));
    assert_eq!((r.values.check_to_agent, r.from.check_to_agent), (0, Layer::Default));
    // In no space: Global and its own alone.
    let alone = resolve(&global, None, None, &project);
    assert_eq!((alone.values.agent.as_str(), alone.from.agent), ("claude", Layer::Global));
}

/// A team's own rules of what a test is, from its .ideae.toml, go to every place that asks; a project's own
/// take their place.
#[test]
fn a_team_names_its_tests() {
    let team = team_layer("[project]\ntests = [\"qa/**\", \"**/*.t\"]\n").unwrap();
    let resolved = resolve(&Overrides::default(), None, Some(&team), &Overrides::default());
    assert_eq!((resolved.values.tests.len(), resolved.from.tests), (2, Layer::Team));
    assert!(resolved.kinds.is_test("qa/smoke.sh") && resolved.kinds.is_test("lib/a.t") && resolved.kinds.is_test("tests/a.rs"));
    assert!(!resolved.kinds.is_test("src/a.rs"));
    let own = Overrides { tests: Some(vec!["integration/**".into()]), ..Default::default() };
    let resolved = resolve(&Overrides::default(), None, Some(&team), &own);
    assert!(resolved.kinds.is_test("integration/a.go") && !resolved.kinds.is_test("qa/smoke.sh"));
}

/// A team's own translations too, beside the built-in ones.
#[test]
fn a_team_names_its_translations() {
    use crate::file_kinds::Kind;
    let team = team_layer("[project]\ntranslations = [\"content/*/text.md\"]\n").unwrap();
    let resolved = resolve(&Overrides::default(), None, Some(&team), &Overrides::default());
    assert_eq!(resolved.from.translations, Layer::Team);
    assert_eq!([resolved.kinds.kind("content/de/text.md"), resolved.kinds.kind("res/values-de/strings.xml"), resolved.kinds.kind("content/de/a.rs")], [Kind::Translation, Kind::Translation, Kind::Code]);
}

#[test]
fn a_layer_sets_only_what_it_may() {
    // A team's file choosing the agent, or a space the base branch: not theirs to choose.
    let team = Overrides { agent: Some("codex".into()), base: Some("develop".into()), ..Default::default() };
    let space = Overrides { base: Some("main".into()), ..Default::default() };
    let r = resolve(&Overrides::default(), Some(&space), Some(&team), &Overrides::default());
    assert_eq!((r.values.agent.as_str(), r.from.agent), ("", Layer::Default));
    assert_eq!((r.values.base.as_str(), r.from.base), ("develop", Layer::Team));
    let mine = Overrides { base: Some("release".into()), ..Default::default() };
    assert_eq!(resolve(&Overrides::default(), None, Some(&team), &mine).values.base, "release", "yours over the team's");
    assert_eq!(team.clone().allowed_in(Layer::Team), Overrides { base: Some("develop".into()), ..Default::default() });
}

#[test]
fn a_list_is_put_together_by_id() {
    let global = Overrides { integrations: vec![entry("acme", Some("jira"), Some("https://acme.example.atlassian.net"))], ..Default::default() };
    let space = Overrides {
        integrations: vec![
            Entry { id: "acme".into(), keys: Some(vec!["DEV".into()]), ..Default::default() },
            entry("gl", Some("gitlab"), Some("https://gitlab.example.com")),
            // An unknown id without what it is: told, left out.
            entry("half", Some("jira"), None),
        ],
        ..Default::default()
    };
    let project = Overrides { integrations: vec![Entry { id: "gl".into(), disabled: true, ..Default::default() }], ..Default::default() };
    let r = resolve(&global, Some(&space), None, &project);
    assert_eq!(r.integrations.len(), 1, "gl is turned off in the project");
    let (acme, from) = &r.integrations[0];
    assert_eq!((acme.keys.clone(), acme.url.as_deref(), *from), (Some(vec!["DEV".to_string()]), Some("https://acme.example.atlassian.net"), Layer::Global));
    assert_eq!(r.errors.len(), 1);
    assert!(r.errors[0].contains("half"));
    // Turned off where it is added: as if it were not.
    let off = Overrides { integrations: vec![Entry { disabled: true, ..entry("x", Some("jira"), Some("https://x.example.com")) }], ..Default::default() };
    assert!(resolve(&off, None, None, &Overrides::default()).integrations.is_empty());
    // Turned off above, on again below.
    let again = Overrides { integrations: vec![Entry { id: "gl".into(), ..Default::default() }], ..Default::default() };
    let mut space_only = space.clone();
    space_only.integrations.retain(|e| e.id == "gl");
    let r = resolve(&Overrides::default(), Some(&space_only), Some(&project), &again);
    assert_eq!(r.integrations.iter().map(|(e, _)| e.id.as_str()).collect::<Vec<_>>(), ["gl"]);
}

/// How to review in Settings is the Global layer's; a space's goes there as the space goes.
#[test]
fn how_to_review_is_settings_too() {
    let settings = crate::state::Settings { review_method: "skill:team-review".into(), ..Default::default() };
    assert_eq!(super::global_layer(&settings).review.as_deref(), Some("skill:team-review"));
    assert_eq!(super::global_layer(&crate::state::Settings::default()).review, None, "empty: not set there");
    let mut moved = crate::state::Settings::default();
    super::into_global(&super::Overrides { review: Some("Our checklist".into()), ..Default::default() }, &mut moved);
    assert_eq!(moved.review_method, "Our checklist", "a space's moved to Settings as it goes");
}

#[test]
fn a_review_before_a_push_of_before_is_review_steps_before_a_push() {
    let read = |json: &str| serde_json::from_str::<Overrides>(json).unwrap().review_steps;
    assert_eq!(read(r#"{"review_before_push":true}"#).as_deref(), Some("push"));
    assert_eq!(read(r#"{"review_before_push":false}"#).as_deref(), Some("off"));
    assert_eq!(read(r#"{"review_steps":"step"}"#).as_deref(), Some("step"));
    assert_eq!(read("{}"), None);
    assert_eq!(team_layer("[project]\nreview_before_push = true\n").unwrap().review_steps.as_deref(), Some("push"));
    let written = serde_json::to_string(&Overrides { review_steps: Some("turn".into()), ..Default::default() }).unwrap();
    assert_eq!(written, r#"{"review_steps":"turn"}"#);
    assert_eq!(Values::default().review_steps, "off", "reviews cost: none unless asked");
}

#[test]
fn the_team_file_sets_what_a_team_may() {
    let text = r#"
[task]
check = "cargo test"

[project]
base = "develop"
agent = "codex"
stand_hosts = "*.example.com"

[integrations.acme]
kind = "jira"
url = "https://example.atlassian.net"
keys = ["DEV"]
"#;
    let layer = team_layer(text).unwrap();
    assert_eq!(layer.base.as_deref(), Some("develop"));
    assert_eq!(layer.agent, None, "whose agent runs is not the team's to say");
    assert_eq!(layer.stand_hosts, None, "a repository's file names no site a new task's browser is signed in to");
    assert_eq!(layer.integrations, vec![Entry { keys: Some(vec!["DEV".into()]), ..entry("acme", Some("jira"), Some("https://example.atlassian.net")) }]);
    assert_eq!(team_layer("[task]\ncheck = \"x\"\n").unwrap(), Overrides::default());
    assert!(team_layer("[project\n").is_err());
}

/// Snippets by id from every layer, a team's from `[prompts]` in its
/// file; a layer's text over the one under it, empty text one taken out.
#[test]
fn snippets_are_put_together_by_id() {
    let snippet = |id: &str, text: &str| Snippet { id: id.into(), text: text.into() };
    let team = team_layer("[prompts]\nreview = \"Review $1 as the team does\"\nnotes = \"Write the release notes\"\n").unwrap();
    assert_eq!(team.prompts, [snippet("notes", "Write the release notes"), snippet("review", "Review $1 as the team does")]);
    let global = Overrides { prompts: vec![snippet("tests", "Write tests first"), snippet("review", "Review $1")], ..Default::default() };
    let mine = Overrides { prompts: vec![snippet("notes", "")], ..Default::default() };
    let r = resolve(&global, None, Some(&team), &mine);
    let got: Vec<(&str, &str, Layer)> = r.prompts.iter().map(|(s, l)| (s.id.as_str(), s.text.as_str(), *l)).collect();
    assert_eq!(got, [("tests", "Write tests first", Layer::Global), ("review", "Review $1 as the team does", Layer::Team)]);
    let file = with_team_snippet("[task]\ncheck = \"x\" # kept\n", "fix", "Fix \"$1\"\nthen test").unwrap();
    assert!(file.starts_with("[task]\ncheck = \"x\" # kept\n"), "{file}");
    assert_eq!(team_layer(&file).unwrap().prompts, [snippet("fix", "Fix \"$1\"\nthen test")]);
    assert_eq!(new_snippet_id("fix", &["fix", "fix-2"]), "fix-3");
}

#[test]
fn the_old_fields_are_read_and_written_back() {
    // A state of before layers: its fields become the project's layer.
    let old = OldFields { agent: Some("codex".into()), base: "develop".into(), worktrees: String::new(), lsp_off: true, pr_off: false, check_to_agent: 2 };
    let mut o = Overrides::default();
    old.reconcile(&mut o);
    assert_eq!(o, Overrides { agent: Some("codex".into()), base: Some("develop".into()), language_servers: Some(false), check_to_agent: Some(2), ..Default::default() });
    assert_eq!(OldFields::from_overrides(&o), old, "written back as they were read");
    // An older build turned language servers on again and changed nothing else: only that is taken.
    let changed = OldFields { lsp_off: false, ..old.clone() };
    let mut kept = Overrides { pull_requests: Some(true), ..o.clone() };
    changed.reconcile(&mut kept);
    assert_eq!(kept, Overrides { language_servers: None, pull_requests: Some(true), ..o });
}

#[test]
fn a_move_tells_what_changes() {
    let work = Overrides { agent: Some("codex".into()), integrations: vec![entry("acme", Some("jira"), Some("https://a.example.com"))], ..Default::default() };
    let home = Overrides { integrations: vec![entry("lin", Some("linear"), Some("https://linear.app/x"))], ..Default::default() };
    let global = Overrides { agent: Some("claude".into()), ..Default::default() };
    let (before, after) = (resolve(&global, Some(&work), None, &Overrides::default()), resolve(&global, Some(&home), None, &Overrides::default()));
    let told = changes(&before, &after, |id, v| match id {
        "agent" => v.agent.clone(),
        _ => String::new(),
    });
    assert_eq!(told, ["Default agent: claude (was codex)", "Loses: acme", "Gets: lin"]);
}

#[test]
fn a_request_s_title_has_its_key() {
    assert_eq!(request_title(DEFAULT_PR_TITLE, "DEV-1", "Fix the login"), "DEV-1 Fix the login");
    assert_eq!(request_title("[{key}] {title}", "DEV-1", "Fix"), "[DEV-1] Fix");
    assert_eq!(request_title(DEFAULT_PR_TITLE, "DEV-1", "DEV-1 Fix"), "DEV-1 Fix", "once");
    assert_eq!(request_title("{key}", "DEV-1", "Fix"), "DEV-1 Fix", "no {{title}}: the default");
    assert_eq!(request_title(DEFAULT_PR_TITLE, "", "Fix"), "Fix");
}

#[test]
fn space_ids_differ() {
    let a = new_space_id(&[]);
    let b = new_space_id(&[&a]);
    assert_ne!(a, b);
    assert!(a.starts_with('s') && a.len() == 9);
}

#[test]
fn projects_are_linked_both_ways_by_name_or_by_their_space() {
    let (mut app, mut server, other) = (Overrides::default(), Overrides::default(), Overrides::default());
    let no_space = |_: &str| false;
    assert_eq!(linked(("/app", None, &app), ("/server", None, &server), no_space), None);
    link(&mut app, "/app", &mut server, "/server");
    assert_eq!(linked(("/app", None, &app), ("/server", None, &server), no_space), Some(Linked::Pair));
    assert_eq!(linked(("/server", None, &server), ("/app", None, &app), no_space), Some(Linked::Pair), "both ways");
    // Written on one side only (an older layer, a copy): still linked.
    assert_eq!(linked(("/app", None, &app), ("/server", None, &other), no_space), Some(Linked::Pair));
    link(&mut app, "/app", &mut server, "/server");
    assert_eq!(app.linked.as_deref(), Some(&["/server".to_string()][..]), "once");
    unlink(&mut app, "/app", &mut server, "/server");
    assert!(app.linked.is_none() && server.linked.is_none());
    // A space that links its projects: those of it alone, those added later too.
    let work = |id: &str| id == "work";
    assert_eq!(linked(("/app", Some("work"), &app), ("/new", Some("work"), &other), work), Some(Linked::Space));
    assert_eq!(linked(("/app", Some("work"), &app), ("/new", Some("home"), &other), work), None);
    assert_eq!(linked(("/app", Some("home"), &app), ("/new", Some("home"), &other), work), None);
    assert_eq!(linked(("/app", Some("work"), &app), ("/app", Some("work"), &app), work), None, "not with itself");
    // Linked, a project no longer keeps others from its agents.
    let mut declined = Overrides { linked_declined: Some(true), ..Default::default() };
    link(&mut declined, "/app", &mut server, "/server");
    assert_eq!(declined.linked_declined, None);
}

#[test]
fn settings_saved_keep_what_changed_meanwhile_elsewhere() {
    let opened = Overrides { base: Some("main".into()), ..Default::default() };
    // Meanwhile an agent's card linked a project.
    let now = Overrides { base: Some("main".into()), linked: Some(vec!["/server".into()]), ..Default::default() };
    // The dialog changed the base alone.
    let draft = Overrides { base: Some("develop".into()), ..Default::default() };
    let out = merged(&now, &opened, &draft);
    assert_eq!(out.base.as_deref(), Some("develop"));
    assert_eq!(out.linked.as_deref(), Some(&["/server".to_string()][..]), "the link stays");
    // A field the dialog cleared is cleared.
    let out = merged(&now, &opened, &Overrides::default());
    assert!(out.base.is_none() && out.linked.is_some());
    // One the dialog unlinked is unlinked, whatever came meanwhile to it.
    let opened = now.clone();
    let out = merged(&Overrides { linked: Some(vec!["/server".into(), "/abc".into()]), ..Default::default() }, &opened, &Overrides { base: Some("main".into()), ..Default::default() });
    assert!(out.linked.is_none());
}
