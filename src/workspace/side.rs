//! Worktrees an agent made for itself: Claude Code's subagents in
//! `.claude/worktrees/`, or one made in a temporary place to try something.
//! They are not tasks of the user's: listed folded under the task they came
//! from (or under the project, when that cannot be told), opened without
//! an agent, with what was done in them.

use std::path::{Path, PathBuf};

use ideae_core::children::Child;

/// A worktree an agent made, and what is in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Side {
    /// The task whose folder holds it; none for one in a temporary place.
    pub parent: Option<PathBuf>,
    /// Commits it has that the branch it came from has not.
    pub ahead: u32,
    /// Changes not committed.
    pub dirty: bool,
    /// What it was made for, as the agent that made it was asked.
    pub about: Option<String>,
    /// The subagent it is of: its transcript is shown when it is opened.
    pub child: Option<Child>,
}

/// Whether `path`, a worktree of the repository whose worktrees are `all`
/// (the main one first), is one an agent made: inside another worktree's
/// folder (that one is its parent), or in a temporary place.
pub fn made_by_agent(path: &Path, all: &[PathBuf]) -> Option<Option<PathBuf>> {
    // Where the app makes tasks, wherever the repository is.
    if let Some(main) = all.first() {
        // Beside it, and where Settings or the project put them now.
        let places = [crate::git::worktrees_beside(main), crate::git::task_worktrees(main)];
        if places.iter().any(|tasks| path.starts_with(tasks)) && !path.components().any(|c| c.as_os_str() == ".claude") {
            return None;
        }
    }
    let parent = all.iter().filter(|other| other.as_path() != path && path.starts_with(other)).max_by_key(|other| other.components().count());
    if let Some(parent) = parent {
        return Some(Some(parent.clone()));
    }
    temporary(path).then_some(None)
}

/// The Claude Code subagent a worktree (`.claude/worktrees/agent-<id>`)
/// is of: what it was asked, its transcript. Claude Code keeps them under
/// the projects folder of the session that started it (`from`, the
/// worktree that session ran in), in the config folder of one of the
/// Claude Code profiles.
pub fn subagent(path: &Path, from: &Path) -> Option<Child> {
    use std::{collections::HashMap, sync::Mutex, time::{Duration, Instant}};
    // Asked every time the worktrees are read again.
    static KNOWN: Mutex<Option<HashMap<PathBuf, Result<(Child, Instant), (Instant, Instant)>>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    // Found: read again now and then while it may still work. Not found:
    // Claude Code may write it a moment after the worktree, so looked for
    // at every read for a minute, then every five (each look reads a
    // folder of every session of the project).
    match known.get(path) {
        Some(Ok((child, read))) if child.finished || read.elapsed() < Duration::from_secs(30) => return Some(child.clone()),
        Some(Err((first, last))) if first.elapsed() >= Duration::from_secs(60) && last.elapsed() < Duration::from_secs(300) => return None,
        _ => {}
    }
    if known.len() >= 256 {
        known.clear();
    }
    let child = read_subagent(path, from, &config_dirs());
    let entry = match &child {
        Some(child) => Ok((child.clone(), Instant::now())),
        None => Err((known.get(path).and_then(|was| was.as_ref().err()).map_or_else(Instant::now, |(first, _)| *first), Instant::now())),
    };
    known.insert(path.to_path_buf(), entry);
    child
}

/// Where the Claude Code profiles keep their sessions, the default first.
fn config_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude"))).into_iter().collect();
    for profile in crate::state::with_settings(|s| s.agents.clone()) {
        if matches!(profile.kind, crate::agents::Kind::Claude | crate::agents::Kind::Glm)
            && let Some(dir) = crate::agents::claude::config_dir(&profile)
            && !dirs.contains(&dir)
        {
            dirs.push(dir);
        }
    }
    dirs
}

fn read_subagent(path: &Path, from: &Path, configs: &[PathBuf]) -> Option<Child> {
    let id = path.file_name()?.to_str()?.strip_prefix("agent-")?;
    let file = format!("agent-{id}.meta.json");
    // A session folder each; the subagent's is in the one that started it.
    let meta = configs
        .iter()
        .filter_map(|config| std::fs::read_dir(config.join("projects").join(project_dir(from))).ok())
        .flat_map(|dir| dir.flatten())
        .map(|session| session.path().join("subagents").join(&file))
        .find(|meta| meta.is_file())?;
    let mut child = ideae_core::children::claude::child(id, &std::fs::read_to_string(&meta).ok()?, &meta.with_file_name(format!("agent-{id}.jsonl")));
    child.about = child.about.map(|about| about.chars().take(120).collect());
    Some(child)
}

/// Claude Code's folder name for a working directory: each character that
/// is not a letter or a digit becomes a dash.
fn project_dir(path: &Path) -> String {
    path.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Under the system's temporary or cache folders, or Claude Code's own.
fn temporary(path: &Path) -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut places = vec![std::env::temp_dir(), PathBuf::from("/tmp")];
    places.extend(std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from));
    if let Some(home) = &home {
        places.push(home.join(".cache"));
        places.push(home.join("Library/Caches"));
    }
    places.extend(std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Temp")));
    let inside = |place: &PathBuf| path.starts_with(place) || place.canonicalize().is_ok_and(|real| path.starts_with(real));
    places.iter().any(inside) || path.components().collect::<Vec<_>>().windows(2).any(|w| w[0].as_os_str() == ".claude" && w[1].as_os_str() == "worktrees")
}

#[cfg(test)]
mod tests {
    use super::{made_by_agent, project_dir, read_subagent};
    use std::path::PathBuf;

    #[test]
    fn inside_a_task_or_in_a_temporary_place() {
        let p = PathBuf::from;
        let all = [p("/w/repo"), p("/w/repo.worktrees/DEV-1_x"), p("/w/repo/.claude/worktrees/agent-1"), p("/w/repo.worktrees/DEV-1_x/.claude/worktrees/agent-2")];
        assert_eq!(made_by_agent(&all[1], &all), None, "a task of the user's");
        assert_eq!(made_by_agent(&all[2], &all), Some(Some(p("/w/repo"))));
        assert_eq!(made_by_agent(&all[3], &all), Some(Some(p("/w/repo.worktrees/DEV-1_x"))), "the nearest");
        let tmp = std::env::temp_dir().join("try-1");
        assert_eq!(made_by_agent(&tmp, &all), Some(None));
        // A repository in a temporary place: its tasks are still tasks.
        let in_tmp = [std::env::temp_dir().join("r"), std::env::temp_dir().join("r.worktrees/DEV-2_y")];
        assert_eq!(made_by_agent(&in_tmp[1], &in_tmp), None);
        assert_eq!(made_by_agent(&p("/elsewhere/.claude/worktrees/agent-3"), &all), Some(None));
    }

    #[test]
    fn a_subagent_tells_what_it_is_for() {
        assert_eq!(project_dir(std::path::Path::new("/w/my.repo_x")), "-w-my-repo-x");
        let config = std::env::temp_dir().join(format!("ideae-side-{}", std::process::id()));
        let from = std::path::Path::new("/w/repo");
        let session = config.join("projects").join(project_dir(from)).join("s1").join("subagents");
        std::fs::create_dir_all(&session).unwrap();
        let meta = r#"{"agentType":"general-purpose","worktreePath":"/w/repo/.claude/worktrees/agent-a1","description":"Fix the login form","finished":true}"#;
        std::fs::write(session.join("agent-a1.meta.json"), meta).unwrap();
        let child = read_subagent(&from.join(".claude/worktrees/agent-a1"), from, std::slice::from_ref(&config)).unwrap();
        assert_eq!((child.id.as_str(), child.about.as_deref(), child.finished), ("a1", Some("Fix the login form"), true));
        assert_eq!(child.transcript, session.join("agent-a1.jsonl"));
        assert!(read_subagent(&from.join(".claude/worktrees/agent-b2"), from, &[config.clone()]).is_none());
        assert!(read_subagent(&from.join("elsewhere"), from, &[config.clone()]).is_none());
        let _ = std::fs::remove_dir_all(config);
    }
}
