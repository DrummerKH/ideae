//! A task's folder of results: `.ideae/out/` in its worktree, for what an
//! agent makes for the user that is not code (a report, a mockup, a
//! screenshot, a table). Kept out of git by the repository's own
//! `info/exclude` (shared by its worktrees; no file of the repository
//! changes), shown under the task when the agent presents it, kept in the
//! task's archive. `.ideae/in/` beside it: files given to the agent.

use std::path::{Path, PathBuf};

/// Where in a worktree, with `/`.
pub const OUT: &str = ".ideae/out";
/// What the user gave its agent with a prompt (a screenshot, a log): beside
/// it, out of git the same way, kept in the archive too (src/attach.rs).
pub const IN: &str = ".ideae/in";
/// The line that keeps `.ideae/` of every worktree out of git.
const EXCLUDED: &str = "/.ideae/";

/// The repository's own folder that its worktrees share: `.git` of the
/// main checkout, whatever a worktree's `.git` file names as its common one.
pub fn common_dir(worktree: &Path) -> Option<PathBuf> {
    let own = crate::cut::git_dir(worktree)?;
    match std::fs::read_to_string(own.join("commondir")) {
        Ok(text) => {
            let named = Path::new(text.trim());
            Some(if named.is_absolute() { named.to_path_buf() } else { own.join(named) })
        }
        Err(_) => Some(own),
    }
}

/// `.ideae/` kept out of git in the repository of `worktree`, once.
pub fn ensure_excluded(worktree: &Path) {
    let Some(common) = common_dir(worktree) else { return };
    let file = common.join("info").join("exclude");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    if text.lines().any(|l| matches!(l.trim(), "/.ideae/" | ".ideae/" | "/.ideae" | ".ideae")) {
        return;
    }
    let _ = std::fs::create_dir_all(common.join("info"));
    let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    let _ = std::fs::write(&file, format!("{text}{sep}# ideae: a task's results\n{EXCLUDED}\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_kept_out_of_git_by_the_repository_s_own_exclude() {
        let main = std::env::temp_dir().join(format!("ideae-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&main);
        let repo = main.join("repo");
        let gitdir = repo.join(".git/worktrees/t");
        std::fs::create_dir_all(repo.join(".git/info")).unwrap();
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        std::fs::write(repo.join(".git/info/exclude"), "# git's own\n*.swp").unwrap();
        let tree = main.join("t");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();

        assert_eq!(common_dir(&tree).unwrap().canonicalize().unwrap(), repo.join(".git").canonicalize().unwrap());
        ensure_excluded(&tree);
        ensure_excluded(&repo);
        let text = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
        assert!(text.starts_with("# git's own\n*.swp\n"), "{text}");
        assert_eq!(text.matches("/.ideae/").count(), 1, "{text}");
        let _ = std::fs::remove_dir_all(&main);
    }
}
