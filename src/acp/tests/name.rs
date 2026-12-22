/// The name a task's conversation is found by is the same for every build: a fixed hash.
#[test]
fn a_journal_s_name_stays_from_build_to_build() {
    let root = std::path::Path::new("/home/me/proj.worktrees/fix-login");
    let name = super::journal_path(root).file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(name, "fix-login-475fa1d3edf0771a.jsonl");
    assert_ne!(super::journal_before(root).file_name(), super::journal_path(root).file_name());
    assert_eq!(super::journal_of(root, Some("q-1")).file_name().unwrap().to_string_lossy(), "fix-login-475fa1d3edf0771a.q-1.jsonl");
}

#[test]
fn a_chat_is_told_as_text() {
    use super::thread::{Entry, Op, Tool};
    let ops = [
        Op::Push { entry: Entry::User { text: "Почему one?".into() } },
        Op::Push { entry: Entry::Tool(Tool { title: "Read f.txt".into(), status: "completed".into(), ..Default::default() }) },
        Op::Push { entry: Entry::Agent { text: "It is".into() } },
        Op::Append { ix: 2, text: " so.".into() },
    ];
    let journal: Vec<String> = ops.iter().map(|op| serde_json::to_string(op).unwrap()).collect();
    assert_eq!(super::told_as_text(&journal.join("\n")).as_deref(), Some("## Asked\n\nПочему one?\n\n- Read f.txt (completed)\n\n## Answered\n\nIt is so.\n\n"));
    assert_eq!(super::told_as_text(""), None);
}
