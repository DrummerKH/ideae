use super::{AgentSession, QuestionState, TaskLink, TaskRecord, TaskState};

/// A task is written with the keys it had before its record was split out
/// of it, and read back the same.
#[test]
fn a_task_is_written_as_before_and_read_back_whole() {
    let task = TaskState {
        record: TaskRecord {
            path: "/w/t".into(),
            branch: "b".into(),
            title: "T".into(),
            main: true,
            starred: true,
            last_active: 1,
            port_slot: 2,
            group: "g".into(),
            variant: 3,
            note: "n".into(),
            prompt: "p".into(),
            created: 4,
            done_at: 5,
            seen_at: 6,
            base: "abc".into(),
            agent: "claude".into(),
            choices: vec![("model".into(), "x".into())],
            sessions: vec![AgentSession::default()],
            archive: "k".into(),
            archive_keep: true,
            fresh: true,
            woke: Some("w".into()),
            questions: vec![QuestionState::default()],
            asked: 7,
            spawned_by: Some("/w/p".into()),
            links: vec![TaskLink { what: "url".into(), url: "https://example.com".into(), ..Default::default() }],
            links_read: true,
            review: true,
            chat_space: Some("s".into()),
            memo: "m".into(),
        },
        open: true,
        session: Default::default(),
        check: None,
    };
    let written = serde_json::to_value(&task).unwrap();
    let mut keys: Vec<&str> = written.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    let mut before = vec![
        "path", "branch", "title", "main", "starred", "last_active", "open", "port_slot", "session", "group", "variant", "note", "prompt", "created", "done_at", "seen_at", "base", "check", "agent",
        "choices", "sessions", "archive", "archive_keep", "fresh", "woke", "questions", "asked", "spawned_by", "links", "links_read", "review", "chat_space", "memo",
    ];
    before.sort_unstable();
    assert_eq!(keys, before);
    assert!(serde_json::from_value::<TaskState>(written).unwrap() == task);
    // A state's task of few keys: the rest as by default.
    let few: TaskState = serde_json::from_str(r#"{"path": "/w/t", "open": true}"#).unwrap();
    assert!(few.path.to_str() == Some("/w/t") && few.open && few.title.is_empty() && few.session == Default::default());
}
