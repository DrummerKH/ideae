//! Agents that speak the Agent Client Protocol (agentclientprotocol.com):
//! the conversation shown in a chat, not a terminal. A host process per
//! agent ([`host`]) speaks ACP with it and keeps the thread; the window
//! talks with the host ([`wire`]) through the daemon, or runs it on a thread
//! when there is none ([`link`]).

pub use ideae_core::acp::{checkpoint, host, policy, thread, wire};
pub mod link;
pub mod spend;

/// Where a task's conversation is kept, next to the app's state; a
/// remote task's on its host ([`crate::hosts`]), where its agent's host
/// keeps it, in the home there.
pub fn journal_path(root: &std::path::Path) -> std::path::PathBuf {
    use sha2::Digest as _;
    // A hash that stays: the name is found again by every later build.
    let hash: String = sha2::Sha256::digest(root.as_os_str().as_encoded_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    placed(root, format!("{}-{hash}.jsonl", folder_name(root)))
}

/// The name it had before ([`journal_path`] took std's hasher, which a
/// newer Rust may change): its host moves it ([`HostSpec::journal_before`]).
pub fn journal_before(root: &std::path::Path) -> std::path::PathBuf {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut h);
    placed(root, format!("{}-{:016x}.jsonl", folder_name(root), h.finish()))
}

fn folder_name(root: &std::path::Path) -> String {
    root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn placed(root: &std::path::Path, file: String) -> std::path::PathBuf {
    if let Some((host, _)) = crate::hosts::split(root) {
        return crate::hosts::join(&host, &journals_there(root).join(file));
    }
    crate::state::state_dir().join("acp").join(file)
}

/// The conversation of one of a task's agents as it is found: under its
/// name, else under the one before. Not for the UI thread (it looks, there
/// for a remote task).
pub fn journal_found(root: &std::path::Path, tag: Option<&str>) -> std::path::PathBuf {
    let now = journal_of(root, tag);
    let before = tagged(journal_before(root), tag);
    let is_file = |p: &std::path::Path| crate::hostfs::stat(p).is_ok_and(|s| s.file);
    if !is_file(&now) && is_file(&before) { before } else { now }
}

/// Every file the conversation of one of a task's agents may have (journal, logs and its subagents'
/// folder, under either name), and its checkpoints' thread names: what goes with it.
pub fn journal_files(root: &std::path::Path, tag: Option<&str>) -> (Vec<std::path::PathBuf>, Vec<String>) {
    let mut files = Vec::new();
    let mut threads = Vec::new();
    for journal in [journal_of(root, tag), journal_of_before(root, tag)] {
        let log = host::log_path(&journal);
        threads.push(checkpoint::thread_name(Some(&journal)));
        files.extend([log.with_extension("log.old"), log, ideae_core::acp::children_dir(&journal), journal]);
    }
    (files, threads)
}

/// What is written to a chat's agent and not sent yet: beside the app's
/// state on this machine, by its conversation's name.
pub fn draft_of(journal: &std::path::Path) -> Option<std::path::PathBuf> {
    Some(crate::state::state_dir().join("acp").join(journal.file_name()?).with_extension("draft"))
}

/// A chat's conversation out of its journal, as text another agent reads: what was asked and
/// answered, each tool call a line. None when nothing was said.
pub fn told_as_text(journal: &str) -> Option<String> {
    use thread::Entry;
    let mut thread = thread::Thread::default();
    for op in journal.lines().filter_map(|line| serde_json::from_str(line).ok()) {
        thread.apply(op);
    }
    let mut text = String::new();
    for entry in &thread.entries {
        match entry {
            Entry::User { text: said } => text.push_str(&format!("## Asked\n\n{}\n\n", said.trim())),
            Entry::Agent { text: said } if !said.trim().is_empty() => text.push_str(&format!("## Answered\n\n{}\n\n", said.trim())),
            Entry::Tool(tool) if !tool.title.is_empty() => text.push_str(&format!("- {} ({})\n\n", tool.title, tool.status)),
            _ => {}
        }
    }
    (!text.is_empty()).then_some(text)
}

/// Forgets a thread's checkpoints in `repo`, on its host for a remote one.
pub fn forget_checkpoints(repo: &std::path::Path, thread: &str) {
    if crate::hosts::is_remote(repo) {
        let line = r#"git for-each-ref --format='delete %(refname)' "refs/ideae/checkpoints/$1/" | git update-ref --stdin"#;
        let _ = crate::hostfs::run(repo, "sh", &["-c", line, "sh", thread], &[], None);
        return;
    }
    checkpoint::forget(repo, thread);
}

fn tagged(journal: std::path::PathBuf, tag: Option<&str>) -> std::path::PathBuf {
    match tag {
        Some(tag) => journal.with_extension(format!("{tag}.jsonl")),
        None => journal,
    }
}

/// The folder of a remote task's conversations on its host. Its home
/// there is known once its host is connected, as it is wherever an agent
/// runs; before, a folder that is no one's, where nothing is found.
fn journals_there(root: &std::path::Path) -> std::path::PathBuf {
    #[cfg(unix)]
    let home = crate::daemon::client::for_path(root).and_then(|d| d.there()).map(|(_, home)| home);
    #[cfg(not(unix))]
    let home: Option<std::path::PathBuf> = {
        let _ = root;
        None
    };
    home.unwrap_or_else(|| "/nonexistent".into()).join(".local/share").join(crate::state::APP_ID).join("acp")
}

/// The conversation of one of a task's agents: a question's beside the
/// task's own.
pub fn journal_of(root: &std::path::Path, tag: Option<&str>) -> std::path::PathBuf {
    tagged(journal_path(root), tag)
}

/// The same under the name before.
pub fn journal_of_before(root: &std::path::Path, tag: Option<&str>) -> std::path::PathBuf {
    tagged(journal_before(root), tag)
}
#[cfg(test)]
pub mod fake;

#[cfg(test)]
#[path = "tests/name.rs"]
mod name_tests;

#[cfg(test)]
#[path = "tests/acp.rs"]
mod tests;
