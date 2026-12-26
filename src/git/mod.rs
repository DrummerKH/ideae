use std::{
    path::{Path, PathBuf},
};
use std::sync::Arc;
#[cfg(all(test, unix))]
use std::process::Command;

pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
    /// `git worktree lock`, with its reason when given.
    pub locked: Option<String>,
}

impl Worktree {
    /// Locked by a process that still runs, such as a Claude Code subagent
    /// working in it ("claude agent … (pid N start T)"): someone else's
    /// working copy for now.
    pub fn in_use(&self) -> bool {
        self.locked.as_deref().and_then(lock_owner).is_some_and(|(pid, start)| process_alive(pid, start))
    }
}

/// The pid and start time named in a lock reason.
pub(super) fn lock_owner(reason: &str) -> Option<(u32, Option<u64>)> {
    let rest = &reason[reason.find("pid ")? + 4..];
    let pid = rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    let start = rest
        .find("start ")
        .and_then(|i| rest[i + 6..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok());
    Some((pid, start))
}

/// The process exists and, when its start time is known, is the same one
/// and not a later process given the same pid.
pub(super) fn process_alive(pid: u32, start: Option<u64>) -> bool {
    if cfg!(not(target_os = "linux")) {
        return crate::procs::alive(pid);
    }
    let Some(stat) = ideae_core::procs::stat(pid as i32) else { return false };
    start.is_none_or(|start| stat.start == start)
}

mod run;
mod head;
mod patch;
mod status;
mod stash;
mod history;
mod commit;
mod touched;
mod blame;
mod review;
mod merge;
mod branches;
mod worktree;

pub use run::*;
pub use head::*;
pub use patch::*;
pub use status::*;
pub use stash::*;
pub use history::*;
pub use commit::*;
pub use touched::*;
pub use blame::*;
pub use review::*;
pub use merge::*;
pub use branches::*;
pub use worktree::*;

#[cfg(test)]
#[path = "tests/line_change.rs"]
mod line_change_tests;

#[cfg(test)]
#[path = "tests/snapshot.rs"]
mod snapshot_tests;

#[cfg(test)]
#[path = "tests/lock.rs"]
mod lock_tests;

// They script repositories with bash, which Windows lacks or has as WSL's.
#[cfg(all(test, unix))]
#[path = "tests/pull.rs"]
mod pull_tests;

#[cfg(test)]
#[path = "tests/variant.rs"]
mod variant_tests;

#[cfg(all(test, unix))]
#[path = "tests/refresh.rs"]
mod refresh_tests;

#[cfg(all(test, unix))]
#[path = "tests/blame.rs"]
mod blame_tests;

#[cfg(all(test, unix))]
#[path = "tests/versions.rs"]
mod versions_tests;

#[cfg(all(test, unix))]
#[path = "tests/edge.rs"]
mod edge_tests;

#[cfg(test)]
#[path = "tests/request.rs"]
mod request_tests;

#[cfg(test)]
#[path = "tests/push.rs"]
mod push_tests;

#[cfg(all(test, unix))]
#[path = "tests/own_branch.rs"]
mod own_branch_tests;
