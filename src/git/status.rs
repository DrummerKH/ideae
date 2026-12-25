//! The repository read for a task's refresh: its status, branch, changed files and their patches; a plain folder, a repository made.

use super::*;
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BranchInfo {
    pub head: String,
    pub upstream: Option<String>,
    /// Push and PR go to `origin`.
    pub has_origin: bool,
    pub ahead: u32,
    pub behind: u32,
    /// The commit its upstream is at, as last fetched, where this copy is behind it; empty else.
    pub upstream_oid: String,
    /// The branch work starts from (origin/main), and the commits there
    /// this branch lacks.
    pub base: Option<String>,
    pub behind_base: u32,
    pub last_hash: String,
    pub last_subject: String,
    /// HEAD's whole hash.
    pub oid: String,
    /// The last commit is on the remote already: amending it would rewrite
    /// what others may have.
    pub head_pushed: bool,
    /// The files a pull would leave in conflict, with what is committed
    /// here or only written; empty when none, or when it cannot be told.
    pub pull_conflicts: Vec<String>,
    /// The same for the base branch as last fetched: what a rebase onto it
    /// would stop at, known before the PR says so.
    pub base_conflicts: Vec<String>,
    /// The repository's own checkout is on another branch than the default.
    pub off_default: Option<OffDefault>,
    /// A folder without git: nothing here has a branch.
    pub plain: bool,
    /// One never made a repository (`init_refused`): no Make it one.
    pub init_refused: bool,
}

/// The repository's own checkout on a branch other than the default one.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct OffDefault {
    /// The default branch as checked out (main), and the ref it is
    /// compared with (origin/main, or main itself without a remote).
    pub default: String,
    pub base: String,
    /// All the branch changed is in the base already (merged, squashed or
    /// rebased): nothing of it is lost when it goes.
    pub contained: bool,
}

/// Whether `base` holds all that HEAD changed: merged into it, it would
/// stay as it is.
pub(super) fn holds_all(root: &Path, base: &str) -> bool {
    let merged = git(root, &["merge-tree", "--write-tree", base, "HEAD"]).and_then(|out| out.lines().next().map(str::to_string));
    let tree = git(root, &["rev-parse", &format!("{base}^{{tree}}")]).map(|t| t.trim().to_string());
    merged.is_some() && merged == tree
}

/// The main checkout goes to its default branch, brought up to the base
/// when it only lags behind; the branch it was on is deleted when the base
/// holds all of it.
pub fn switch_to_default(root: &Path, off: &OffDefault, from: &str) -> Result<String, String> {
    let contained = holds_all(root, off.base.as_str());
    let mut said = switch_default(root, off)?;
    if contained {
        git_ok(root, &["branch", "-D", from])?;
        said.push_str(&format!("; {from} deleted, {} has all of it", off.base));
    }
    Ok(said)
}

pub(super) fn switch_default(root: &Path, off: &OffDefault) -> Result<String, String> {
    let local = git(root, &["rev-parse", "--verify", "-q", &format!("refs/heads/{}", off.default)]).is_some_and(|hash| !hash.trim().is_empty());
    if local || off.base == off.default {
        git_ok(root, &["switch", &off.default])?;
    } else {
        git_ok(root, &["switch", "--track", "-c", &off.default, &off.base])?;
    }
    let mut said = format!("On {}", off.default);
    if off.base != off.default && git_ok(root, &["merge", "--ff-only", "-q", &off.base]).is_err() {
        said.push_str(&format!(", which has commits {} lacks: not brought up to it", off.base));
    }
    Ok(said)
}

/// The branch the main checkout is on goes to a worktree of its own, with
/// what is not committed yet, and the checkout to its default branch.
pub fn move_to_task(root: &Path, off: &OffDefault, branch: &str, copy_env: bool) -> Result<PathBuf, String> {
    let dir = task_worktree_dir(root, branch);
    if dir.exists() {
        return Err(format!("{} already exists", dir.display()));
    }
    let dirty = git(root, &["status", "--porcelain"]).is_some_and(|out| !out.trim().is_empty());
    if dirty {
        git_ok(root, &["stash", "push", "-u", "-m", &format!("ideae: {branch} to a task of its own")])?;
    }
    if let Err(e) = switch_default(root, off) {
        if dirty {
            let _ = git_ok(root, &["stash", "pop", "--index"]);
        }
        return Err(e);
    }
    let dir_s = dir.to_string_lossy().into_owned();
    git_ok(root, &["worktree", "add", &dir_s, branch])?;
    if dirty {
        git_ok(&dir, &["stash", "pop", "--index"]).map_err(|e| format!("{e}; the changes are in the stash"))?;
    }
    if copy_env {
        copy_env_files(root, &dir);
    }
    Ok(dir)
}

/// `git status` read once for all it tells: the branch, how far it is from
/// its upstream, each changed file's state, the untracked files.
#[derive(Default)]
pub(super) struct Status {
    /// How many are staged as renamed: each has two states, the name before a deletion of its own.
    pub(super) renamed: usize,
    pub(super) info: BranchInfo,
    /// The commit HEAD is at.
    pub(super) oid: String,
    pub(super) states: std::collections::HashMap<String, FileState>,
    pub(super) untracked: Vec<String>,
    /// The tracked files that changed, with where a renamed one was.
    pub(super) changed: Vec<String>,
    /// What `.gitignore` keeps out: files, and folders as `target/` with
    /// nothing of what is in them.
    pub(super) ignored: Vec<String>,
}

/// With `light` git reads the worktree on one thread, not ten: the same
/// answer for a sixth of the processor's time and a little more of the
/// clock's, which is the better trade for a task nobody looks at.
pub(super) fn light_args<'a>(light: bool, args: &[&'a str]) -> Vec<&'a str> {
    let mut all = if light { vec!["-c", "core.preloadIndex=false"] } else { Vec::new() };
    all.extend_from_slice(args);
    all
}

pub(super) fn parse_status(out: &str) -> Status {
    let mut status = Status::default();
    let mut entries = out.split('\0');
    while let Some(entry) = entries.next() {
        // What comes before the path: the kind, then fields by the kind.
        let changed = |fields: usize| {
            let mut parts = entry.splitn(fields + 1, ' ');
            let xy = parts.nth(1)?.as_bytes();
            Some((*xy.first()?, *xy.get(1)?, parts.nth(fields - 2)?.to_string()))
        };
        if let Some(head) = entry.strip_prefix("# branch.head ") {
            status.info.head = head.to_string();
        } else if let Some(oid) = entry.strip_prefix("# branch.oid ") {
            status.oid = oid.to_string();
        } else if let Some(upstream) = entry.strip_prefix("# branch.upstream ") {
            status.info.upstream = Some(upstream.to_string());
        } else if let Some(ab) = entry.strip_prefix("# branch.ab ") {
            for part in ab.split_whitespace() {
                if let Some(n) = part.strip_prefix('+') {
                    status.info.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix('-') {
                    status.info.behind = n.parse().unwrap_or(0);
                }
            }
        } else if let Some(path) = entry.strip_prefix("? ") {
            // A directory, when it holds a repository of its own: no file of this one.
            if path.ends_with('/') {
                continue;
            }
            // Staged as deleted, and there again: both.
            let staged = status.states.contains_key(path);
            let change = if staged { Change::Modified } else { Change::Untracked };
            status.states.insert(path.to_string(), FileState { staged, unstaged: true, change });
            status.untracked.push(path.to_string());
        } else if let Some(path) = entry.strip_prefix("! ") {
            status.ignored.push(path.to_string());
        } else {
            let fields = match entry.as_bytes().first() {
                Some(b'1') => 8,
                Some(b'2') => {
                    // The original path of a rename or copy.
                    if let Some(from) = entries.next() {
                        // Its deletion is staged with the new name: told as a file of its own where the two are no longer alike.
                        if entry.split(' ').nth(1).is_some_and(|xy| xy.starts_with('R')) {
                            status.states.insert(from.to_string(), FileState { staged: true, unstaged: false, change: Change::Deleted });
                            status.renamed += 1;
                        }
                        status.changed.push(from.to_string());
                    }
                    9
                }
                Some(b'u') => 10,
                _ => continue,
            };
            let kind = entry.as_bytes()[0];
            if let Some((x, y, path)) = changed(fields) {
                let change = match (kind, x, y) {
                    (b'u', ..) => Change::Conflict,
                    (_, b'D', _) | (_, _, b'D') => Change::Deleted,
                    (_, b'A', _) | (_, _, b'A') => Change::Added,
                    _ => Change::Modified,
                };
                status.changed.push(path.clone());
                status.states.insert(path, FileState { staged: x != b'.', unstaged: y != b'.', change });
            }
        }
    }
    status
}

/// A file's time and size: whether it is the one seen before.
pub type Stamp = Option<(std::time::SystemTime, u64)>;

pub(super) fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// What a refresh need not ask git every time: where the repository keeps
/// itself, whether it has an origin, the branch work starts from (asked
/// again now and then, since a remote can be added and a default changed),
/// and the answers of the last refresh that still hold, each with what it
/// was read from.
#[derive(Default)]
pub struct Known {
    /// What a pull was last tried on in the mind, and how it came out.
    pub(super) pull: (String, Vec<String>),
    /// The upstream's commit, by its name and the stamps of the refs it could be (a fetch that moves it changes them).
    pub(super) upstream_oid: (Option<(String, Vec<Stamp>)>, String),
    /// The same for the base branch taken in (a rebase or a merge of it):
    /// HEAD and how far behind, what the worktree held, when, and the files.
    pub(super) onto_base: (String, u64, Option<std::time::Instant>, Vec<String>),
    pub(super) age: u32,
    pub(super) git_dir: Option<PathBuf>,
    pub(super) refs: Option<PathBuf>,
    /// A remote task's refs, watched there: not stamped here.
    pub(super) refs_there: Option<PathBuf>,
    pub(super) has_origin: bool,
    pub(super) base: Option<String>,
    /// The branch the task goes into, as its request or its project tells it (`production`): its base where it is
    /// found here, rather than the remote's default branch.
    pub base_hint: Option<String>,
    /// That branch as found here (`origin/production`), with the hint it was looked for by and the stamps of the
    /// refs it could be (a fetch that brings it changes them).
    pub(super) hinted: Option<(String, Option<String>, Option<Vec<Stamp>>)>,
    /// The tracked files, by the index they were listed from.
    pub(super) tracked: Option<(Stamp, Arc<Vec<String>>)>,
    /// Every file and the directories to watch, as made from the tracked
    /// files and the new ones last: made again only when one of the two is
    /// another, and one list for all who read it.
    pub(super) listed: Option<Listed>,
    /// The repository's own checkout, not a worktree added to it.
    pub(super) main_worktree: bool,
    /// What only a new commit or a moved base changes.
    pub(super) history: Option<(HistoryKey, History)>,
    /// What the patches last given were made of.
    pub(super) patches: Option<u64>,
    /// The stashes, by the log they were listed from.
    pub(super) stashes: (Stamp, Vec<Stash>),
    /// For a task out of view: the files committed since the fork, by the
    /// fork and HEAD they were listed from.
    pub(super) committed: Option<((String, String), Arc<std::collections::BTreeSet<String>>)>,
}

pub(super) struct Listed {
    tracked: Arc<Vec<String>>,
    untracked: Vec<String>,
    files: Arc<Vec<String>>,
    flat: Arc<std::collections::BTreeSet<PathBuf>>,
}

/// HEAD, the branch compared with, and the files its ref can be in.
#[derive(PartialEq)]
pub(super) struct HistoryKey {
    oid: String,
    base: Option<String>,
    compared: Option<String>,
    refs: Vec<Stamp>,
}

#[derive(Clone, Default)]
pub(super) struct History {
    behind_base: u32,
    ahead_of_base: u32,
    last_hash: String,
    last_subject: String,
    /// Where the branch left the one it is compared with.
    fork: Option<String>,
    off_default: Option<OffDefault>,
}

/// A path as git prints it on the task's machine, which may be another
/// system than this one: `/…` there, or `C:/…` on Windows.
pub(super) fn absolute_there(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('/') || (bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'/' || bytes[2] == b'\\'))
}

/// Whether a repository has origin, and the branch work starts from: the
/// same for all its worktrees, asked once a minute for them all.
pub(super) fn of_repository(root: &Path, common: &Path) -> (bool, Option<String>) {
    type Seen = std::collections::HashMap<PathBuf, (std::time::Instant, bool, Option<String>)>;
    static SEEN: std::sync::LazyLock<std::sync::Mutex<Seen>> = std::sync::LazyLock::new(Default::default);
    if let Some((at, origin, base)) = SEEN.lock().unwrap().get(common)
        && at.elapsed() < std::time::Duration::from_secs(60)
    {
        return (*origin, base.clone());
    }
    let (origin, base) = (git(root, &["remote", "get-url", "origin"]).is_some(), base_ref(root));
    let mut seen = SEEN.lock().unwrap();
    // Bounded: projects come and go over a long run.
    if seen.len() > 256 {
        seen.clear();
    }
    seen.insert(common.to_path_buf(), (std::time::Instant::now(), origin, base.clone()));
    (origin, base)
}

impl Known {
    /// The branch the task's work is compared with and taken onto: the hinted one where it is found (looked for
    /// again when the refs it could be change: a fetch brings it), else the remote's default.
    /// The repository's own checkout keeps the default: it is what work starts from, and on another branch it is
    /// offered to go back to it.
    fn task_base(&mut self, root: &Path) -> Option<String> {
        let hint = self.base_hint.clone().filter(|hint| !hint.trim().is_empty() && !self.main_worktree);
        let Some(hint) = hint else { return self.base.clone() };
        let name = hint.trim().trim_start_matches("origin/");
        let remote = format!("origin/{name}");
        // Refs not stamped (reftable, a remote task's): asked again now and then instead.
        let stamps = self.ref_stamps(&[Some(remote.as_str()), Some(name)]);
        let stale = match &self.hinted {
            Some((seen, _, seen_stamps)) => *seen != hint || if stamps.is_some() { *seen_stamps != stamps } else { self.age % 30 == 1 },
            None => true,
        };
        if stale {
            let found = hinted_branch(root, &hint).map(|(name, _)| name);
            self.hinted = Some((hint, found, stamps));
        }
        self.hinted.as_ref().and_then(|(_, found, _)| found.clone()).or_else(|| self.base.clone())
    }

    fn fresh(&mut self, root: &Path) {
        if self.age % 30 == 0 {
            // Paths on the task's machine: keyed as the window knows it (a
            // remote one's are not looked at here).
            // Both in one asking: the worktree's own folder, and the repository's.
            // A git before 2.31 knows no --path-format and says it back as a
            // line of its answer: its folder asked alone then.
            let dirs = git(root, &["rev-parse", "--path-format=absolute", "--absolute-git-dir", "--git-common-dir"]).unwrap_or_default();
            let mut dirs = dirs.lines().map(str::trim).filter(|dir| absolute_there(dir)).map(|dir| crate::hostfs::rekey(root, PathBuf::from(dir)));
            let (git_dir, common) = match (dirs.next(), dirs.next()) {
                (Some(dir), Some(common)) => (Some(dir), Some(common)),
                _ => (git(root, &["rev-parse", "--absolute-git-dir"]).map(|dir| crate::hostfs::rekey(root, PathBuf::from(dir.trim()))), None),
            };
            self.git_dir = git_dir;
            self.main_worktree = self.git_dir.is_some() && self.git_dir == common;
            self.refs_there = common.as_ref().filter(|_| crate::hosts::is_remote(root)).map(|common| common.join("refs"));
            self.refs = common.as_ref().map(|common| common.join("refs")).filter(|refs| refs.is_dir());
            (self.has_origin, self.base) = match &common {
                Some(common) => of_repository(root, common),
                None => (git(root, &["remote", "get-url", "origin"]).is_some(), base_ref(root)),
            };
        }
        self.age += 1;
    }

    /// The tracked files: listed again only when the index is another one.
    fn tracked(&mut self, root: &Path) -> Arc<Vec<String>> {
        // Stamped before it is read: an index written meanwhile is read again next time.
        let now = self.git_dir.as_ref().and_then(|dir| stamp(&dir.join("index")));
        if now.is_none() || self.tracked.as_ref().is_none_or(|(seen, _)| *seen != now) {
            let out = git(root, &["ls-files", "--cached", "-z"]).unwrap_or_default();
            self.tracked = Some((now, Arc::new(out.split('\0').filter(|f| !f.is_empty()).map(str::to_string).collect())));
        }
        self.tracked.as_ref().map(|(_, files)| files.clone()).unwrap_or_default()
    }

    /// The files a ref named `name` can be read from, as they are now. None
    /// where refs are not kept in files that tell (reftable): ask every time.
    fn ref_stamps(&self, names: &[Option<&str>]) -> Option<Vec<Stamp>> {
        let common = self.refs.as_ref()?.parent()?;
        if common.join("reftable").exists() {
            return None;
        }
        let mut stamps = vec![stamp(&common.join("packed-refs"))];
        for name in names.iter().flatten() {
            stamps.extend([stamp(&common.join("refs/remotes").join(name)), stamp(&common.join("refs/heads").join(name)), stamp(&common.join("refs").join(name))]);
        }
        Some(stamps)
    }
}

/// All a task shows of its worktree, read in one go.
pub struct Refreshed {
    pub files: Arc<Vec<String>>,
    /// What `.gitignore` keeps out, as the status names it; not asked for out of view.
    pub ignored: Option<Vec<String>>,
    pub watch: (Arc<std::collections::BTreeSet<PathBuf>>, Vec<PathBuf>),
    pub info: BranchInfo,
    pub states: std::collections::HashMap<String, FileState>,
    /// The branch compared with.
    pub base: Option<String>,
    /// None when they are the ones of the refresh before.
    pub patches: Option<Patches>,
    /// Git did not answer (no repository any more, no git): nothing here
    /// is to be believed, and what was read before stays.
    pub failed: bool,
    /// Work put away, the latest first.
    pub stashes: Vec<Stash>,
    /// Out of view, with the worktree changed since the patches were last
    /// made: what the sidebar shows of it, in place of the patches.
    pub light: Option<Light>,
    /// What the patches would be made of: another value, another worktree.
    pub made_of: u64,
}

/// A task out of view: its changes counted from the status, no patch made.
#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    /// The files not committed, as many as the patch would name.
    pub count: usize,
    /// What the branch changed since it forked, uncommitted work included;
    /// None with no branch compared.
    pub touched: Option<Arc<std::collections::BTreeSet<String>>>,
}

pub struct Patches {
    /// The uncommitted changes, untracked files included.
    pub working: String,
    /// The changes since the branch forked from the one compared with.
    pub branch: String,
    /// What is staged; asked for only when something is.
    pub staged: String,
    /// The files staged in part, changed again since: what of each is staged and what is not.
    pub partly: HashMap<String, Partly>,
}

/// Lines added and removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub added: usize,
    pub removed: usize,
}

/// A file staged in part: its lines in the index against HEAD, and in the worktree against the index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Partly {
    pub staged: Lines,
    pub unstaged: Lines,
}

/// Asked of git only when a file is staged in part: of any other, the whole diff's counts are its section's.
fn partly_staged(root: &Path, states: &HashMap<String, FileState>) -> HashMap<String, Partly> {
    let paths: Vec<&str> = states.iter().filter(|(_, state)| state.staged && state.unstaged && state.change != Change::Conflict).map(|(path, _)| path.as_str()).collect();
    if paths.is_empty() {
        return HashMap::new();
    }
    // The index whole: a renamed file is told as one only beside the name it had.
    let staged = numstat(root, &["--cached"], &[]);
    let unstaged = numstat(root, &[], if paths.len() > NAMED_PATHS { &[] } else { &paths });
    let of = |lines: &HashMap<String, Lines>, path: &str| lines.get(path).copied().unwrap_or_default();
    paths.into_iter().map(|path| (path.to_string(), Partly { staged: of(&staged, path), unstaged: of(&unstaged, path) })).collect()
}

fn numstat(root: &Path, of: &[&str], paths: &[&str]) -> HashMap<String, Lines> {
    let mut args = vec!["--literal-pathspecs", "diff", "--numstat", "-z", "--no-ext-diff", "--no-textconv", "--find-renames"];
    if ignore_whitespace() {
        args.extend(IGNORE_WHITESPACE_ARGS);
    }
    args.extend(of);
    args.push("--");
    args.extend(paths);
    parse_numstat(&git(root, &args).unwrap_or_default())
}

/// "3\t1\tpath", or for a rename "3\t1\t", then the old path and the new as entries of their own.
pub(super) fn parse_numstat(out: &str) -> HashMap<String, Lines> {
    let mut found = HashMap::new();
    let mut entries = out.split('\0');
    while let Some(entry) = entries.next() {
        let mut fields = entry.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (fields.next(), fields.next(), fields.next()) else { continue };
        let path = if path.is_empty() { entries.nth(1).unwrap_or_default() } else { path };
        // A binary file has "-" for both.
        found.insert(path.to_string(), Lines { added: added.parse().unwrap_or(0), removed: removed.parse().unwrap_or(0) });
    }
    found
}

/// Entries of a folder without git that are listed and watched: one opened
/// by mistake (a home directory) must not take the machine's inotify watches.
pub(super) const PLAIN_FOLDER_LIMIT: usize = 50_000;

/// Where version control keeps itself: not a project's files.
pub(super) const VCS_DIRS: [&str; 5] = [".git", ".svn", ".hg", ".bzr", "CVS"];
/// What tells a Perforce workspace, which keeps no folder of its own.
pub(super) const VCS_FILES: [&str; 3] = [".p4config", ".p4ignore", "P4CONFIG"];
/// A build's output, which a folder without a .gitignore does not name.
pub(super) const OUTPUT_DIRS: [&str; 8] = ["node_modules", "target", "__pycache__", ".venv", "venv", ".gradle", ".cache", ".next"];

pub fn is_repository(path: &Path) -> bool {
    git(path, &["rev-parse", "--git-dir"]).is_some()
}

/// Whether a folder may become a repository unasked: git is there, no other
/// version control has it, and it is not a whole home or disk.
pub(super) fn may_init(root: &Path) -> bool {
    init_refused(root).is_none()
        && !root.ancestors().any(|folder| VCS_DIRS.iter().chain(&VCS_FILES).any(|mark| folder.join(mark).exists()))
        && crate::procs::command("git").arg("--version").output().is_ok_and(|out| out.status.success())
}

/// Why `root` is never made a repository, asked or not: every folder in it would be in it. A disk's root, the
/// user's home (HOME, USERPROFILE) or a folder holding it, compared as they are on disk (a home through a link,
/// Windows' `\\?\` paths): reads the disk, not on the UI thread.
pub(super) fn init_refused(root: &Path) -> Option<&'static str> {
    let homes = ["HOME", "USERPROFILE"].into_iter().filter_map(std::env::var_os).filter(|home| !home.is_empty()).map(PathBuf::from);
    refused_among(root, homes)
}

pub(super) fn refused_among(root: &Path, homes: impl IntoIterator<Item = PathBuf>) -> Option<&'static str> {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let root = real(root);
    if root.parent().is_none() {
        return Some("not at a disk's root, where every folder would be in the repository");
    }
    let home = homes.into_iter().map(|home| real(&home)).find(|home| home.starts_with(&root))?;
    Some(if home == root {
        "not in your home folder, where every folder would be in the repository"
    } else {
        "not in a folder holding your home folder, where every folder would be in the repository"
    })
}

/// Makes `root` a repository if it may be one. Whether a task can have a
/// worktree of it: that takes a commit, and the first is the user's to make.
pub fn adopt(root: &Path) -> bool {
    if !is_repository(root) && (!may_init(root) || make_repository(root).is_err()) {
        return false;
    }
    git(root, &["rev-parse", "--verify", "-q", "HEAD^{commit}"]).is_some_and(|hash| !hash.trim().is_empty())
}

/// `git init`, nothing committed. The project gets no file of ours: what to
/// leave out is in .git/info. Never of a home folder or a disk (`init_refused`).
pub fn make_repository(root: &Path) -> Result<String, String> {
    if let Some(why) = init_refused(root) {
        return Err(why.to_string());
    }
    let out = git_ok(root, &["init", "-q"])?;
    let exclude = VCS_DIRS.iter().chain(&OUTPUT_DIRS).map(|dir| format!("{dir}/\n")).collect::<String>();
    let at = root.join(".git/info");
    std::fs::create_dir_all(&at).and_then(|()| std::fs::write(at.join("exclude"), exclude)).map_err(|e| e.to_string())?;
    Ok(out)
}

/// A project that is a plain folder: its files from the disk, no changes.
pub(super) fn refresh_plain_folder(root: &Path, known: &mut Known) -> Refreshed {
    // With no .gitignore to say so: a build's output is shown as ignored, read
    // when opened, or every build would walk it again.
    fn is_output(name: &str) -> bool {
        OUTPUT_DIRS.contains(&name)
    }
    // A `git init` here is seen at the next refresh, not thirty later.
    known.age = 0;
    let mut files = Vec::new();
    let mut ignored = Vec::new();
    let mut flat = std::collections::BTreeSet::from([root.to_path_buf()]);
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| {
            let in_output = entry.depth() > 1 && entry.path().parent().and_then(Path::file_name).and_then(|name| name.to_str()).is_some_and(is_output);
            !in_output && !entry.file_name().to_str().is_some_and(|name| VCS_DIRS.contains(&name) || is_junk(name))
        })
        .build();
    for entry in walk.flatten().skip(1).take(PLAIN_FOLDER_LIMIT) {
        let Some(path) = entry.path().strip_prefix(root).ok().and_then(Path::to_str).map(|path| path.replace('\\', "/")) else { continue };
        if !entry.file_type().is_some_and(|kind| kind.is_dir()) {
            files.push(path);
        } else if entry.file_name().to_str().is_some_and(is_output) {
            ignored.push(path + "/");
        } else {
            flat.insert(entry.into_path());
        }
    }
    files.sort();
    ignored.sort();
    let same = known.listed.as_ref().is_some_and(|listed| *listed.files == files && *listed.flat == flat);
    if !same {
        known.listed = Some(Listed { tracked: Arc::default(), untracked: Vec::new(), files: Arc::new(files), flat: Arc::new(flat) });
    }
    let (files, flat) = known.listed.as_ref().map(|listed| (listed.files.clone(), listed.flat.clone())).unwrap_or_default();
    Refreshed {
        files,
        ignored: Some(ignored),
        watch: (flat, Vec::new()),
        info: BranchInfo { plain: true, init_refused: init_refused(root).is_some(), ..Default::default() },
        states: Default::default(),
        base: None,
        patches: None,
        stashes: Vec::new(),
        failed: false,
        light: None,
        made_of: 0,
    }
}

/// `picked`: the branch to compare with when not the one work starts from.
/// `light`: for a task out of view, see `light_args`; the changes are
/// counted, not made into patches, and what is ignored is not asked for.
pub fn refresh(root: &Path, picked: Option<String>, light: bool, known: &mut Known) -> Refreshed {
    use std::hash::{Hash as _, Hasher as _};
    known.fresh(root);
    let ignored_arg = if light { "--ignored=no" } else { "--ignored=matching" };
    let raw = git(root, &light_args(light, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all", ignored_arg])).unwrap_or_default();
    // A status has its branch lines at the least.
    let failed = raw.is_empty();
    if failed && known.git_dir.is_none() {
        return refresh_plain_folder(root, known);
    }
    let Status { mut info, oid, states, untracked, changed, mut ignored, renamed } = parse_status(&raw);
    info.oid = oid.clone();
    ignored.retain(|path| !is_junk(path));

    // Every file: the tracked ones and, from the status, those that are new.
    let tracked = known.tracked(root);
    if !known.listed.as_ref().is_some_and(|listed| Arc::ptr_eq(&listed.tracked, &tracked) && listed.untracked == untracked) {
        // With nothing new the tracked files are all of them, as git lists them: in order.
        let shown = untracked.iter().filter(|path| !is_junk(path));
        let files = if shown.clone().next().is_none() && tracked.is_sorted() {
            tracked.clone()
        } else {
            let mut files: Vec<String> = tracked.iter().chain(shown).cloned().collect();
            files.sort();
            files.dedup();
            Arc::new(files)
        };
        let mut flat: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
        let mut last = "";
        for dir in files.iter().filter_map(|file| file.rsplit_once('/')).map(|(dir, _)| dir) {
            // Sorted: a directory's files come together.
            if dir != last {
                flat.insert(root.join(dir));
                last = dir;
            }
        }
        flat.insert(root.to_path_buf());
        flat.extend(known.git_dir.clone());
        known.listed = Some(Listed { tracked, untracked: untracked.clone(), files, flat: Arc::new(flat) });
    }
    let (files, flat) = known.listed.as_ref().map(|listed| (listed.files.clone(), listed.flat.clone())).unwrap_or_default();
    let watch = (flat, known.refs.clone().or_else(|| known.refs_there.clone()).into_iter().collect());

    info.has_origin = known.has_origin;
    let task_base = known.task_base(root);
    // Not for the base branch itself (main, tracking origin/main).
    let base = task_base.clone().filter(|b| b.rsplit('/').next() != Some(info.head.as_str()));
    // On the base branch itself the comparison is the uncommitted diff again.
    let compared = picked.or_else(|| task_base.filter(|base| *base != info.head));
    let key = known.ref_stamps(&[base.as_deref(), compared.as_deref()]).map(|refs| HistoryKey { oid: oid.clone(), base: base.clone(), compared: compared.clone(), refs });
    let history = match (&key, &known.history) {
        (Some(key), Some((seen, history))) if key == seen => history.clone(),
        _ => {
            let mut history = History::default();
            if let Some(base) = &base {
                // Both ways in one walk: "ahead behind".
                let counts = git(root, &["rev-list", "--left-right", "--count", &format!("HEAD...{base}")]).unwrap_or_default();
                let mut counts = counts.split_whitespace().map(|n| n.parse().unwrap_or(0));
                history.ahead_of_base = counts.next().unwrap_or(0);
                history.behind_base = counts.next().unwrap_or(0);
            }
            if let Some(last) = git(root, &["log", "-1", "--format=%h%x1f%s"]) {
                if let Some((hash, subject)) = last.trim_end().split_once('\x1f') {
                    (history.last_hash, history.last_subject) = (hash.to_string(), subject.to_string());
                }
            }
            // The main checkout on another branch than the one work starts from.
            if let Some(base) = base.as_ref().filter(|_| known.main_worktree && info.head != "(detached)" && !info.head.is_empty()) {
                let default = base.split_once('/').filter(|_| base.starts_with("origin/")).map_or(base.as_str(), |(_, name)| name).to_string();
                let contained = history.ahead_of_base == 0 || holds_all(root, base);
                history.off_default = Some(OffDefault { default, base: base.clone(), contained });
            }
            history.fork = compared.as_ref().and_then(|base| fork_of(root, base));
            known.history = key.map(|key| (key, history.clone()));
            history
        }
    };
    if base.is_some() {
        info.behind_base = history.behind_base;
        // Not published yet: its own commits are the ones ahead.
        if info.upstream.is_none() {
            info.ahead = history.ahead_of_base;
        }
        info.base = base;
    }
    info.off_default = history.off_default.clone();
    (info.last_hash, info.last_subject) = (history.last_hash, history.last_subject);
    info.head_pushed = head_pushed(info.upstream.is_some(), info.ahead, info.base.is_some(), history.ahead_of_base);

    // The patches are of what the status tells, the files it names as they
    // are on disk, and where the branch forked: the same of all three, the
    // same patches, and git is not asked.
    let mut made_of = std::collections::hash_map::DefaultHasher::new();
    // Not what is ignored: a build writing its output changes no patch.
    raw.split('\0').filter(|entry| !entry.starts_with("! ")).for_each(|entry| entry.hash(&mut made_of));
    (&history.fork, &compared, ignore_whitespace()).hash(&mut made_of);
    for path in changed.iter().chain(&untracked) {
        stamp(&root.join(path)).hash(&mut made_of);
    }
    let made_of = made_of.finish();
    // Asked again at once when HEAD or the base has moved (a fetch brings
    // more commits to be behind); for the work written meanwhile, twice a
    // minute at most: each asking writes a tree and runs a merge.
    if let Some(onto) = info.base.clone().filter(|_| info.behind_base > 0) {
        let key = format!("{oid} {onto} {}", info.behind_base);
        let (seen, written, at, _) = &known.onto_base;
        let wrote = *written != made_of && at.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30));
        if *seen != key || wrote {
            known.onto_base = (key, made_of, Some(std::time::Instant::now()), merge_conflicts(root, None, &onto).unwrap_or_default());
        }
        info.base_conflicts = known.onto_base.3.clone();
    }
    let base = compared.filter(|_| history.fork.is_some());
    // The log of the stash is there as long as something is stashed, and
    // is written to whenever the list changes.
    if let Some(upstream) = info.upstream.clone().filter(|_| info.behind > 0) {
        let key = known.ref_stamps(&[Some(upstream.as_str())]).map(|stamps| (upstream, stamps));
        if key.is_none() || known.upstream_oid.0 != key {
            known.upstream_oid = (key, git(root, &["rev-parse", "--verify", "-q", "@{u}"]).map(|oid| oid.trim().to_string()).unwrap_or_default());
        }
        info.upstream_oid = known.upstream_oid.1.clone();
    }
    let log = stamp(&known.refs.as_ref().and_then(|refs| refs.parent()).map(|common| common.join("logs/refs/stash")).unwrap_or_default());
    if known.stashes.0 != log {
        known.stashes = (log, if log.is_some() { stashes(root) } else { Vec::new() });
    }
    let stashes = known.stashes.1.clone();
    let ignored = (!light).then_some(ignored);
    if known.patches == Some(made_of) || light {
        // As found when the patches were made: nothing it depends on has moved.
        if info.upstream.is_some() && info.behind > 0 {
            info.pull_conflicts = known.pull.1.clone();
        }
        // Out of view and changed since: counted, the patches made when it is looked at.
        let light = (known.patches != Some(made_of)).then(|| {
            let tracked = states.values().filter(|state| state.change != Change::Untracked).count().saturating_sub(renamed);
            let touched = base.as_ref().zip(history.fork.as_ref()).map(|(_, fork)| {
                let mut touched: std::collections::BTreeSet<String> = if *fork == oid {
                    Default::default()
                } else {
                    let key = (fork.clone(), oid.clone());
                    if known.committed.as_ref().is_none_or(|(seen, _)| *seen != key) {
                        let names = git(root, &["diff", "--name-only", "--no-renames", "-z", fork, &oid]).unwrap_or_default();
                        known.committed = Some((key, Arc::new(names.split('\0').filter(|f| !f.is_empty()).map(str::to_string).collect())));
                    }
                    known.committed.as_ref().map(|(_, names)| (**names).clone()).unwrap_or_default()
                };
                touched.extend(states.keys().cloned());
                touched.retain(|path| !is_lockfile(path));
                Arc::new(touched)
            });
            Light { count: tracked + untracked.len().min(NEW_FILES), touched }
        });
        return Refreshed { files, ignored, watch, info, states, base, patches: None, stashes, failed, light, made_of };
    }
    known.patches = Some(made_of);

    let untracked: Vec<&str> = untracked.iter().map(String::as_str).collect();
    let new_files = new_files_patch(root, &untracked);
    let working = changed_patch(root, &oid, &changed, light) + &new_files;
    let branch = match &history.fork {
        // No commit of its own yet: the same patch, not asked for twice.
        Some(fork) if *fork == oid => working.clone(),
        Some(fork) => tracked_patch(root, fork, light) + &new_files,
        None => String::new(),
    };
    if info.upstream.is_some() && info.behind > 0 {
        // Asked again only when a side of it has moved.
        let theirs = git(root, &["rev-parse", "@{u}"]).unwrap_or_default();
        let key = format!("{oid} {} {}", theirs.trim(), working.len() ^ working.bytes().fold(0usize, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte as usize)));
        if known.pull.0 != key {
            known.pull = (key, pull_conflicts(root).unwrap_or_default());
        }
        info.pull_conflicts = known.pull.1.clone();
    }
    let staged = if states.values().any(|state| state.staged) { git(root, &[&["diff", "--cached"][..], &diff_args()].concat()).unwrap_or_default() } else { String::new() };
    let partly = partly_staged(root, &states);
    Refreshed { files, ignored, watch, info, states, base, patches: Some(Patches { working, branch, staged, partly }), stashes, failed, light: None, made_of }
}

/// The most changed files `git diff` is told by name. More, and naming
/// them costs more than it saves (and a command line has an end).
pub(super) const NAMED_PATHS: usize = 50;

/// The tree of no files, which every repository has.
pub(super) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The tracked files against HEAD, when the status has told which changed:
/// none, and git is not asked; a few, and it looks at those and not at
/// every file of the worktree.
pub(super) fn changed_patch(root: &Path, head: &str, changed: &[String], light: bool) -> String {
    if changed.is_empty() {
        return String::new();
    }
    // Before the first commit there is no HEAD to compare with: what is
    // added is new against a tree with nothing in it.
    let head = if head == "(initial)" { EMPTY_TREE } else { "HEAD" };
    if changed.len() > NAMED_PATHS {
        return tracked_patch(root, head, light);
    }
    let mut args = vec!["--literal-pathspecs", "diff", head];
    args.extend(diff_args());
    args.push("--");
    args.extend(changed.iter().map(String::as_str));
    without_huge_files(git(root, &args).unwrap_or_default())
}

/// The most of one tracked file's changes a patch shows. A lock file or a
/// bundle written anew is megabytes that would be parsed, laid out and kept
/// for every task at every change: such a file is named, as a binary one is.
pub(super) const FILE_PATCH_BYTES: usize = 1024 * 1024;

pub(super) fn without_huge_files(patch: String) -> String {
    const START: &str = "diff --git ";
    let starts: Vec<usize> = patch.match_indices(START).map(|(at, _)| at).filter(|&at| at == 0 || patch.as_bytes()[at - 1] == b'\n').collect();
    let ends = starts.iter().skip(1).copied().chain([patch.len()]);
    if !starts.iter().zip(ends.clone()).any(|(start, end)| end - start > FILE_PATCH_BYTES) {
        return patch;
    }
    let mut out = String::with_capacity(patch.len().min(4 * FILE_PATCH_BYTES));
    for (&start, end) in starts.iter().zip(ends) {
        let section = &patch[start..end];
        // Named by the file as it is now, or as it was when it is gone.
        let name = section.lines().take_while(|line| !line.starts_with("@@ ")).find_map(|line| line.strip_prefix("+++ b/").or(line.strip_prefix("--- a/")));
        match name.filter(|_| section.len() > FILE_PATCH_BYTES) {
            Some(name) => {
                let name = name.trim_end_matches('\t');
                out.push_str(section.lines().next().unwrap_or_default());
                out.push_str(&format!("\nBinary files a/{name} and b/{name} differ\n"));
            }
            None => out.push_str(section),
        }
    }
    out
}
