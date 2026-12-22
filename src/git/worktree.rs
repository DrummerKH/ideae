//! Tasks' worktrees: made from a base, origin asked, variants parked, removed.

use super::*;

/// The most of the other branches `bases` lists: any other is typed in as
/// a branch, tag or commit.
pub(super) const BASES_MOST: usize = 300;

/// What a task's branch can be compared with: the branches other tasks are
/// on (worktrees of the repository, its own checkout and this one aside),
/// then the newest of the rest, each newest first.
pub fn bases(root: &Path) -> (Vec<String>, Vec<String>) {
    let own = git(root, &["symbolic-ref", "--short", "-q", "HEAD"]).map(|b| b.trim().to_string()).unwrap_or_default();
    let tasks: std::collections::HashSet<String> = worktrees(root).into_iter().skip(1).map(|w| w.branch).filter(|b| *b != own).collect();
    let (tasks, mut rest): (Vec<String>, Vec<String>) = branches(root).into_iter().partition(|b| tasks.contains(b));
    rest.truncate(BASES_MOST);
    (tasks, rest)
}

/// Whether `rev` names a commit there is: a branch not deleted since. One typed that starts with `-` would be
/// taken for an option, and no branch or tag starts so (`--end-of-options` is of a newer git than is asked for).
pub fn is_commit(root: &Path, rev: &str) -> bool {
    !rev.starts_with('-') && git(root, &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")]).is_some_and(|hash| !hash.trim().is_empty())
}

/// The main worktree of the repository containing `path`, or None when it is
/// not in one.
pub fn main_worktree(path: &Path) -> Option<PathBuf> {
    git(path, &["rev-parse", "--git-dir"])?;
    worktrees(path).into_iter().next().map(|w| w.path)
}

/// Fetches the remote's default branch, quietly: no prompt for a password
/// or key (it fails instead), no gc afterwards, given up after a minute.
/// The remote's default branch without `origin/`: what origin/HEAD names,
/// else main or master when origin has it (a repository given its remote by
/// `git remote add` has no origin/HEAD).
pub(crate) fn remote_default(repo: &Path) -> Option<String> {
    let head = git(repo, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]).map(|s| s.trim().to_string());
    if let Some(branch) = head.as_deref().and_then(|h| h.strip_prefix("origin/")) {
        return Some(branch.to_string());
    }
    ["main", "master"]
        .into_iter()
        .find(|b| git(repo, &["rev-parse", "--verify", "-q", &format!("refs/remotes/origin/{b}")]).is_some_and(|s| !s.trim().is_empty()))
        .map(str::to_string)
}

pub fn fetch_base(repo: &Path) -> Result<(), String> {
    let branch = remote_default(repo).ok_or("no origin/main or origin/master")?;
    fetch_quietly(repo, &["fetch", "--quiet", "--no-auto-maintenance", "origin", &branch])
}

/// The bases tasks name besides the default (`production`, a request's): each fetched on its own, so one not on
/// origin fails alone.
pub fn fetch_task_bases(repo: &Path, names: &[String]) {
    let default = remote_default(repo);
    for name in names {
        let name = name.trim().trim_start_matches("origin/");
        if name.is_empty() || name.starts_with('-') || default.as_deref() == Some(name) {
            continue;
        }
        let _ = fetch_quietly(repo, &["fetch", "--quiet", "--no-auto-maintenance", "origin", name]);
    }
}

/// Every branch of `origin`, those gone from it dropped: for the graph of
/// all branches.
pub fn fetch_all(repo: &Path) -> Result<(), String> {
    if crate::hosts::is_remote(repo) {
        git_ok(repo, &["fetch", "--quiet", "--prune", "origin"])?;
    } else {
        fetch_quietly(repo, &["fetch", "--quiet", "--no-auto-maintenance", "--prune", "origin"])?;
    }
    fetched_all(repo);
    Ok(())
}

/// A fetch that never asks for a password and gives up after a minute.
pub(super) fn fetch_quietly(repo: &Path, args: &[&str]) -> Result<(), String> {
    Git::new(repo, args).unasked().within(std::time::Duration::from_secs(60)).text().map(|_| ()).map_err(|e| format!("git fetch: {e}"))
}

pub fn task_worktree_dir(repo: &Path, branch: &str) -> PathBuf {
    task_worktrees(repo).join(branch.replace('/', "-"))
}

/// The folders projects keep their tasks' worktrees in, where their own
/// settings name one.
pub(super) static WORKTREES_IN: std::sync::RwLock<Option<std::collections::HashMap<PathBuf, PathBuf>>> = std::sync::RwLock::new(None);

/// Where a project's new tasks go: its own folder, set here; else the one
/// Settings names, a folder of the project's name in it; else beside the
/// repository, `<repo>.worktrees`.
pub fn task_worktrees(repo: &Path) -> PathBuf {
    // A remote project's beside it there: Settings and a folder chosen here name places here.
    if crate::hosts::is_remote(repo) {
        return worktrees_beside(repo);
    }
    let name = repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into());
    if let Some(own) = WORKTREES_IN.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|all| all.get(repo).cloned()) {
        return own;
    }
    match crate::state::with_settings(|s| s.worktrees_dir.trim().to_string()) {
        dir if !dir.is_empty() => home_expanded(&dir).join(name),
        _ => worktrees_beside(repo),
    }
}

/// `<repo>.worktrees`: where tasks went before a folder was chosen, and go by default.
pub fn worktrees_beside(repo: &Path) -> PathBuf {
    let name = repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into());
    repo.with_file_name(format!("{name}.worktrees"))
}

/// What a path can be ignored by, for a menu: the path itself (anchored
/// at the root), every file or folder of its name, every file of its
/// extension; each with what it is called there.
/// The first: every file (or folder) of its name, in any folder: a
/// pattern without a slash is matched at every depth. Then this one alone,
/// anchored at the root, and every file of its extension. Each with
/// whether it names this path only.
pub fn ignore_patterns(path: &str, folder: bool) -> Vec<(String, String, bool)> {
    let path = path.trim_end_matches('/');
    let name = path.rsplit('/').next().unwrap_or(path);
    let (slash, what) = if folder { ("/", "folder") } else { ("", "file") };
    let mut all = vec![
        (format!("Every {name}{slash}, in any folder"), format!("{name}{slash}"), false),
        (format!("Only this {what}: /{path}{slash}"), format!("/{path}{slash}"), true),
    ];
    if !folder && let Some((_, ext)) = name.rsplit_once('.').filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty()) {
        all.push((format!("Every *.{ext} file"), format!("*.{ext}"), false));
    }
    all
}

/// Where `ignore` writes: the worktree's .gitignore, shared with the team;
/// the repository's info/exclude, for you alone; git's own file for every
/// repository of this user (`core.excludesFile`, else ~/.config/git/ignore).
#[derive(Clone, Copy, PartialEq)]
pub enum IgnoreIn {
    Shared,
    Local,
    Everywhere,
}

/// Adds `pattern` to the worktree's `.gitignore`, or with `local` to the
/// repository's `info/exclude`, which is not committed; once.
pub fn ignore(root: &Path, pattern: &str, place: IgnoreIn) -> Result<String, String> {
    let file = match place {
        IgnoreIn::Shared => root.join(".gitignore"),
        IgnoreIn::Local => {
            let at = git(root, &["rev-parse", "--git-path", "info/exclude"]).ok_or("not a git repository")?;
            let at = PathBuf::from(at.trim());
            if at.is_absolute() { at } else { root.join(at) }
        }
        IgnoreIn::Everywhere => match git(root, &["config", "--global", "--get", "core.excludesFile"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(file) => home_expanded(&file),
            None => match std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
                Some(config) => PathBuf::from(config).join("git/ignore"),
                None => home_expanded("~/.config/git/ignore"),
            },
        },
    };
    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
    let named = match place {
        IgnoreIn::Shared => ".gitignore".to_string(),
        IgnoreIn::Local => "info/exclude".to_string(),
        IgnoreIn::Everywhere => file.display().to_string(),
    };
    if text.lines().any(|line| line.trim() == pattern) {
        return Ok(format!("{pattern} is in {named} already"));
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(pattern);
    text.push('\n');
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(format!("{pattern} added to {named}"))
}

/// A project's own folder for its tasks, or none for what Settings say.
pub fn set_project_worktrees(repo: &Path, dir: &str) {
    let mut all = WORKTREES_IN.write().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_with(Default::default);
    match dir.trim() {
        "" => all.remove(repo),
        dir => all.insert(repo.to_path_buf(), home_expanded(dir)),
    };
}

/// `~/x` as the home folder's `x`.
pub fn home_expanded(dir: &str) -> PathBuf {
    match (dir.strip_prefix("~/").or((dir == "~").then_some("")), std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(dir),
    }
}

/// Creates the worktree of a new task next to the repository, in
/// `<repo>.worktrees/<branch>`, and copies the main worktree's untracked
/// `.env*` files into it.
/// `base`: where the project's tasks branch from, empty for the remote's default.
pub fn create_task_worktree(repo: &Path, branch: &str, base: &str, copy_env: bool) -> Result<PathBuf, String> {
    let name = base_name(repo, base);
    let now = name.as_deref().and_then(|name| origin_now(repo, &[name]));
    worktree_at(repo, branch, &base_start(repo, base, now.as_deref()), copy_env)
}

/// A new task's worktree: on origin's branch of its name when it has one,
/// the local branch following it, someone's work or yours from elsewhere,
/// which a new branch of its name beside it could be pushed only over. A
/// branch of that name here with no worktree is taken as it is. Else as
/// `create_task_worktree`, with nothing to tell; what it did instead comes
/// back with the worktree.
pub fn new_task_worktree(repo: &Path, branch: &str, base: &str, copy_env: bool) -> Result<(PathBuf, Option<String>), String> {
    task_worktree_on(repo, branch, Some(base), copy_env)
}

/// A review's worktree: on origin's branch of that name, or one here; never
/// a new branch, which would have nothing to review. Nothing to tell when it
/// is on origin's, as a review is.
pub fn review_worktree(repo: &Path, branch: &str, copy_env: bool) -> Result<(PathBuf, Option<String>), String> {
    task_worktree_on(repo, branch, None, copy_env)
}

/// `new_task_worktree`, or with no `base` a review's.
/// origin is asked once, for the task's branch and the base together, or
/// not at all when the dialog asked it a moment ago ([`ask_origin`]); a
/// branch is fetched only when origin's is not what was fetched last.
pub(super) fn task_worktree_on(repo: &Path, branch: &str, base: Option<&str>, copy_env: bool) -> Result<(PathBuf, Option<String>), String> {
    let theirs = format!("origin/{branch}");
    let base_branch = base.and_then(|base| base_name(repo, base));
    let wanted: Vec<&str> = std::iter::once(branch).chain(base_branch.as_deref()).collect();
    // None: origin not reached (offline, no origin, a network that does not answer): as last fetched.
    let now = origin_now(repo, &wanted);
    let on_origin = match &now {
        Some(now) => now.contains_key(branch),
        None => git_ok(repo, &["rev-parse", "--verify", "-q", &format!("refs/remotes/{theirs}")]).is_ok(),
    };
    let here = branch_exists(repo, branch);
    if !on_origin && !here {
        let Some(base) = base else { return Err(format!("{branch} is not on origin any more, nor here: nothing to review")) };
        return worktree_at(repo, branch, &base_start(repo, base, now.as_deref()), copy_env).map(|dir| (dir, None));
    }
    if let Some(now) = &now {
        // Its commits as they are now.
        fetch_if_moved(repo, branch, now);
    }
    // Followed apart from making it: `--track` fails where no fetch refspec
    // maps to origin's branch (a single-branch or shallow clone).
    let follow = |dir: &Path| git_ok(dir, &["branch", "--set-upstream-to", &theirs]).is_ok();
    if !here {
        let dir = worktree_at(repo, branch, &theirs, copy_env)?;
        let told = if follow(&dir) { "the task starts from its commits and follows it" } else { "the task starts from its commits" };
        return Ok((dir, base.map(|_| format!("{branch} is on origin already: {told}."))));
    }
    let dir = add_worktree(repo, branch, &[], branch, copy_env)?;
    if !on_origin {
        return Ok((dir, Some(format!("{branch} was a branch here already, with no task: the task is on it as it was."))));
    }
    let follows = follow(&dir);
    let own: u32 = git(&dir, &["rev-list", "--count", &format!("{theirs}..HEAD")]).and_then(|n| n.trim().parse().ok()).unwrap_or(0);
    let told = if own > 0 {
        let commits = if own == 1 { "a commit".to_string() } else { format!("{own} commits") };
        format!("{branch} was a branch here already, with {commits} that origin's has not: the task is on it as it was, and Pull brings origin's.")
    } else if let Err(why) = git_ok(&dir, &["merge", "--ff-only", "--quiet", &theirs]) {
        format!("{branch} was a branch here already and stays where it was: {}", why.trim())
    } else if follows {
        format!("{branch} was a branch here already: the task is on it, up to date with origin's, and follows it.")
    } else {
        format!("{branch} was a branch here already: the task is on it, up to date with origin's.")
    };
    Ok((dir, Some(told)))
}

/// The branch of origin a new task starts from, without `origin/`: the one
/// the project names, else the remote's default. None: no remote's branch
/// to ask about (no origin/HEAD, no main or master of origin's).
pub(super) fn base_name(repo: &Path, base: &str) -> Option<String> {
    match base.trim() {
        "" => remote_default(repo),
        base => Some(base.strip_prefix("origin/").unwrap_or(base).to_string()),
    }
}

/// Where a new task starts, `base` as the project says it (empty: the
/// remote's default), fetched first when origin's has moved since it was
/// fetched last. `now`: what origin has now, None when it was not reached.
pub(super) fn base_start(repo: &Path, base: &str, now: Option<&Heads>) -> String {
    let Some(name) = base_name(repo, base) else {
        return git(repo, &["rev-parse", "--abbrev-ref", "HEAD"]).map(|s| s.trim().to_string()).unwrap_or_else(|| "HEAD".into());
    };
    if let Some(now) = now {
        fetch_if_moved(repo, &name, now);
    }
    let remote = format!("origin/{name}");
    let fetched = git(repo, &["rev-parse", "--verify", "-q", &format!("{remote}^{{commit}}")]).is_some_and(|s| !s.trim().is_empty());
    match base.trim() {
        "" => remote,
        // A local branch, a tag or a commit, when origin has no branch of that name.
        said if !fetched => said.to_string(),
        _ => remote,
    }
}

/// Fetches origin's `branch` when what origin has of it (`now`) is not
/// what was fetched last; not at all when origin has none.
pub(super) fn fetch_if_moved(repo: &Path, branch: &str, now: &Heads) {
    let Some(theirs) = now.get(branch) else { return };
    // One at a time in a repository: a task made while `ready_origin` fetches finds it fetched, not a ref locked.
    static FETCHING: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, Arc<std::sync::Mutex<()>>>>> = std::sync::Mutex::new(None);
    let lock = FETCHING.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().entry(repo.to_path_buf()).or_default().clone();
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let ours = git(repo, &["rev-parse", "--verify", "-q", &format!("refs/remotes/origin/{branch}")]).map(|s| s.trim().to_string());
    if ours.as_deref() != Some(theirs.as_str()) {
        let _ = git_ok(repo, &["fetch", "--quiet", "--no-auto-maintenance", "origin", &format!("+refs/heads/{branch}:refs/remotes/origin/{branch}")]);
    }
}

/// origin's branches and their commits: `name` (without `refs/heads/`) → hash.
pub type Heads = std::collections::HashMap<String, String>;

/// One asking of origin for all its branches, shared by whoever wants it
/// while it goes and for a while after.
pub(super) struct Asked {
    at: std::time::Instant,
    /// Some once answered: None inside when origin was not reached.
    answer: std::sync::Mutex<Option<Option<Arc<Heads>>>>,
    done: std::sync::Condvar,
}

impl Asked {
    fn new(answer: Option<Option<Arc<Heads>>>) -> Arc<Self> {
        Arc::new(Self { at: std::time::Instant::now(), answer: std::sync::Mutex::new(answer), done: std::sync::Condvar::new() })
    }

    fn set(&self, heads: Option<Heads>) {
        *self.answer.lock().unwrap_or_else(|e| e.into_inner()) = Some(heads.map(Arc::new));
        self.done.notify_all();
    }

    /// Its answer once there; None, as origin not reached, if none comes
    /// in the time an asking takes (its thread gone without one).
    fn wait(&self) -> Option<Arc<Heads>> {
        let deadline = std::time::Instant::now() + ORIGIN_ASKED_FOR + std::time::Duration::from_secs(2);
        let mut answer = self.answer.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(answer) = answer.as_ref() {
                return answer.clone();
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return None;
            }
            answer = self.done.wait_timeout(answer, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// What origin was asked lately, by repository.
pub(super) static ASKED: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, Arc<Asked>>>> = std::sync::Mutex::new(None);

/// How long what origin said stands for a new task: the time a title is
/// typed in, not more.
pub(super) const ORIGIN_STANDS: std::time::Duration = std::time::Duration::from_secs(90);

/// Asks origin for all its branches on a thread of its own, unless it was
/// a moment ago or is being asked: as New Task opens, so that Create finds
/// the answer there and waits on no network.
pub fn ask_origin(repo: &Path) -> bool {
    let asked = {
        let mut all = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        let all = all.get_or_insert_default();
        // Kept no longer than they stand: one per repository asked lately.
        all.retain(|_, a| a.at.elapsed() < ORIGIN_STANDS);
        if all.contains_key(repo) {
            return false;
        }
        let asked = Asked::new(None);
        all.insert(repo.to_path_buf(), asked.clone());
        asked
    };
    let repo = repo.to_path_buf();
    std::thread::spawn(move || {
        let heads = ls_remote(&repo, &[]);
        // Not reached: not kept either, so that Create asks again itself.
        if heads.is_none() {
            let mut all = ASKED.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(all) = all.as_mut()
                && all.get(&repo).is_some_and(|a| Arc::ptr_eq(a, &asked))
            {
                all.remove(&repo);
            }
        }
        asked.set(heads);
    });
    true
}

/// Ahead of a task likely made soon (a question answered, its To task
/// pointed at): origin asked and the base fetched where it moved, so that
/// making it waits on no network. Once while origin's answer stands.
pub fn ready_origin(repo: &Path, base: &str) {
    if !ask_origin(repo) {
        return;
    }
    let (repo, base) = (repo.to_path_buf(), base.to_string());
    std::thread::spawn(move || {
        if let (Some(now), Some(name)) = (origin_now(&repo, &[]), base_name(&repo, &base)) {
            fetch_if_moved(&repo, &name, &now);
        }
    });
}

/// What origin has now of `wanted` branches (all of them when asked
/// lately), None when it cannot be reached: from [`ask_origin`]'s answer
/// when that is recent, waited for while it comes; else asked now, for
/// those alone. Not for the UI thread.
pub(super) fn origin_now(repo: &Path, wanted: &[&str]) -> Option<Arc<Heads>> {
    let asked = ASKED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|all| all.get(repo).cloned()).filter(|a| a.at.elapsed() < ORIGIN_STANDS);
    if let Some(asked) = asked {
        return asked.wait();
    }
    if wanted.is_empty() {
        return Some(Arc::default());
    }
    ls_remote(repo, wanted).map(Arc::new)
}

/// What origin has now after a fetch of all its branches (`--prune`): what
/// a new task asks of it, for a while. Only where the fetch brings every
/// branch: a single-branch clone's has origin's main alone.
pub(super) fn fetched_all(repo: &Path) {
    let refspecs = git(repo, &["config", "--get-all", "remote.origin.fetch"]).unwrap_or_default();
    if !refspecs.lines().any(|r| r.trim() == "+refs/heads/*:refs/remotes/origin/*") {
        return;
    }
    let listed = git(repo, &["for-each-ref", "--format=%(objectname) %(refname:lstrip=3)", "refs/remotes/origin"]).unwrap_or_default();
    let heads: Heads = listed.lines().filter_map(|l| l.split_once(' ')).filter(|(_, name)| *name != "HEAD").map(|(hash, name)| (name.to_string(), hash.to_string())).collect();
    let mut all = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    all.retain(|_, a| a.at.elapsed() < ORIGIN_STANDS);
    all.insert(repo.to_path_buf(), Asked::new(Some(Some(Arc::new(heads)))));
}

/// `git ls-remote --heads origin`, of `wanted` branches alone when there are
/// any; None when origin did not answer in time.
pub(super) fn ls_remote(repo: &Path, wanted: &[&str]) -> Option<Heads> {
    let refs: Vec<String> = wanted.iter().map(|b| format!("refs/heads/{b}")).collect();
    let mut args = vec!["ls-remote", "--heads", "origin"];
    args.extend(refs.iter().map(String::as_str));
    let listed = Git::new(repo, &args).within(ORIGIN_ASKED_FOR).text().ok()?;
    Some(listed.lines().filter_map(|l| l.split_once('\t')).filter_map(|(hash, name)| Some((name.trim().strip_prefix("refs/heads/")?.to_string(), hash.trim().to_string()))).collect())
}

/// How long a new task waits for origin to say whether it has its branch:
/// a network that does not answer (a VPN gone, ssh waiting for a passphrase)
/// would leave it "creating…" for minutes.
pub(super) const ORIGIN_ASKED_FOR: std::time::Duration = std::time::Duration::from_secs(8);

pub(super) fn worktree_at(repo: &Path, branch: &str, base: &str, copy_env: bool) -> Result<PathBuf, String> {
    add_worktree(repo, branch, &["--no-track", "-b", branch], base, copy_env)
}

/// `git worktree add <how> <the task's dir of branch> <start>`.
pub(super) fn add_worktree(repo: &Path, branch: &str, how: &[&str], start: &str, copy_env: bool) -> Result<PathBuf, String> {
    let dir = task_worktree_dir(repo, branch);
    // On the repository's machine (crate::hostfs), by its path there.
    if crate::hostfs::stat(&dir).is_ok() {
        return Err(format!("{} already exists", crate::hosts::there(&dir).display()));
    }
    let dir_s = crate::hosts::there(&dir).to_string_lossy().into_owned();
    let args: Vec<&str> = ["worktree", "add"].into_iter().chain(how.iter().copied()).chain([dir_s.as_str(), start]).collect();
    git_ok(repo, &args)?;
    if copy_env {
        copy_env_files(repo, &dir);
    }
    Ok(dir)
}

/// Worktrees for several tries at one task, all from one commit so their
/// diffs compare: `from`, or where a new task would start, looked up once.
///
/// With the commit they are from: what their diffs are counted against.
pub fn create_variant_worktrees(repo: &Path, branches: &[String], from: Option<&str>, base: &str, copy_env: bool) -> Result<(String, Vec<Result<PathBuf, String>>), String> {
    let base = match from {
        Some(from) => from.to_string(),
        None => {
            let now = base_name(repo, base).and_then(|name| origin_now(repo, &[&name]));
            base_start(repo, base, now.as_deref())
        }
    };
    let commit = git(repo, &["rev-parse", "--verify", "-q", &format!("{base}^{{commit}}")])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{base} is no commit"))?;
    let made = branches.iter().map(|branch| worktree_at(repo, branch, &commit, copy_env)).collect();
    Ok((commit, made))
}

/// The names a new task would run into, read once for asking about many:
/// the repository's branches and the directories its worktrees are in.
#[derive(Default)]
pub struct TakenNames {
    branches: std::collections::HashSet<String>,
    dirs: std::collections::HashSet<String>,
}

impl TakenNames {
    pub fn read(repo: &Path) -> Self {
        let branches = git(repo, &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).unwrap_or_default().lines().map(str::to_string).collect();
        let place = task_worktree_dir(repo, "");
        let dirs = if crate::hosts::is_remote(repo) {
            let there = crate::hosts::there(&place).display().to_string();
            let listed = crate::hostfs::run(repo, "sh", &["-c", r#"ls -1A "$1" 2>/dev/null || true"#, "sh", &there], &[], None);
            listed.map(|out| String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect()).unwrap_or_default()
        } else {
            std::fs::read_dir(place).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
        };
        Self { branches, dirs }
    }

    pub fn has(&self, branch: &str) -> bool {
        self.branches.contains(branch) || self.dirs.contains(&branch.replace('/', "-"))
    }
}

/// Where a task's branch left its base.
pub fn fork_point(root: &Path) -> Option<String> {
    fork_of(root, &base_ref(root)?)
}

/// Where HEAD left `base`, the one a diff of the branch is against; none for one that starts with `-`, as for
/// `is_commit`.
pub fn fork_of(root: &Path, base: &str) -> Option<String> {
    if base.starts_with('-') {
        return None;
    }
    git(root, &["merge-base", "HEAD", base]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// What a task changed since `base` (the commit it was made from; where
/// it forked when that is not known), uncommitted work included: files,
/// lines added, lines removed. New files not yet added count with theirs.
pub fn change_size(root: &Path, base: Option<&str>) -> Option<(usize, usize, usize)> {
    let fork = base.filter(|b| !b.is_empty()).map(str::to_string).or_else(|| fork_point(root))?;
    let (files, mut added, removed) = shortstat(&git(root, &["diff", "--shortstat", &fork])?);
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
    let new: Vec<&str> = untracked.split('\0').filter(|f| !f.is_empty()).collect();
    for file in &new {
        // Text of a sensible size; a binary or a dump adds no lines.
        let path = root.join(file);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() < 1_000_000) {
            if let Ok(text) = std::fs::read_to_string(&path) {
                added += text.lines().count();
            }
        }
    }
    Some((files + new.len(), added, removed))
}

/// " 3 files changed, 84 insertions(+), 12 deletions(-)".
pub(super) fn shortstat(line: &str) -> (usize, usize, usize) {
    let number = |word: &str| {
        line.split(',').find(|part| part.contains(word)).and_then(|part| part.split_whitespace().next()?.parse().ok()).unwrap_or(0)
    };
    (number("file"), number("insertion"), number("deletion"))
}

/// What a worktree changed since `base` as one text, uncommitted work
/// included: the diff, then the new files not yet added, as they are.
pub fn diff_with_new_files(root: &Path, base: &str) -> String {
    const MOST: usize = 1_500_000;
    let mut text = git(root, &["diff", base]).unwrap_or_default();
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
    for file in untracked.split('\0').filter(|f| !f.is_empty()) {
        let path = root.join(file);
        if text.len() > MOST || !std::fs::metadata(&path).is_ok_and(|m| m.len() < 200_000) {
            text.push_str(&format!("\nnew file {file} (not shown)\n"));
        } else if let Ok(content) = std::fs::read_to_string(&path) {
            text.push_str(&format!("\nnew file {file}:\n{content}\n"));
        }
    }
    if text.len() > MOST {
        let mut end = MOST;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n… (cut)\n");
    }
    text
}

/// Where tries that were not kept are parked: refs no branch list shows.
pub const PARKED: &str = "refs/ideae/variants";

/// Removes a try's worktree and branch, and keeps what it had, uncommitted
/// work too, under `keep_ref`.
pub fn park_and_remove(repo: &Path, path: &Path, branch: &str, keep_ref: &str) -> Result<(), String> {
    if path.exists() {
        if git(path, &["status", "--porcelain"]).is_some_and(|s| !s.trim().is_empty()) {
            git_ok(path, &["add", "-A"])?;
            // An identity of its own and no signing: the user's may not be
            // set, or ask for a key. Not committed is not removed.
            let own = ["-c", "user.name=ideae", "-c", "user.email=ideae@localhost", "-c", "commit.gpgsign=false"];
            git_ok(path, &[&own[..], &["commit", "--no-verify", "-q", "-m", "As it was left"]].concat())?;
        }
        // A name of its own: never over what was parked before.
        let free = std::iter::once(keep_ref.to_string())
            .chain((2..).map(|n| format!("{keep_ref}-{n}")))
            .find(|name| git_ok(repo, &["rev-parse", "--verify", "-q", name]).is_err())
            .unwrap_or_else(|| keep_ref.to_string());
        git_ok(path, &["update-ref", &free, "HEAD"])?;
    }
    remove_task_worktree(repo, path, branch, false).map(|_| ())
}

/// Drops the parked tries whose ref, `…/<unix seconds>-<group>/<letter>`,
/// is older than `seconds`.
pub fn prune_parked(repo: &Path, now: u64, seconds: u64) {
    let Some(refs) = git(repo, &["for-each-ref", "--format=%(refname)", PARKED]) else { return };
    for name in refs.lines() {
        let parked = name.strip_prefix(PARKED).and_then(|rest| rest.trim_start_matches('/').split('-').next()?.parse::<u64>().ok());
        if parked.is_some_and(|at| now.saturating_sub(at) > seconds) {
            let _ = git_ok(repo, &["update-ref", "-d", name]);
        }
    }
}

pub(crate) fn copy_env_files(from: &Path, to: &Path) {
    let Some(out) = git(from, &["ls-files", "--others", "--ignored", "--exclude-standard", "-z", "--", ":(glob)**/.env*"])
    else {
        return;
    };
    // There: copied by its shell, in one go.
    if crate::hosts::is_remote(from) {
        copy_there(from, to, out.split('\0').filter(|f| !f.is_empty()));
        return;
    }
    for rel in out.split('\0').filter(|f| !f.is_empty()) {
        let target = to.join(rel);
        if target.exists() {
            continue;
        }
        if let Some(dir) = target.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::copy(from.join(rel), &target);
    }
}

/// Files of `from` (relative paths) into `to`, where it has none of its own,
/// on their machine, by its shell in one go: for a remote project's worktrees.
pub(crate) fn copy_there<'a>(from: &Path, to: &Path, rels: impl Iterator<Item = &'a str>) {
    let (from_s, to_s) = (crate::hosts::there(from).display().to_string(), crate::hosts::there(to).display().to_string());
    let mut args: Vec<&str> = vec!["-c", r#"f=$1; t=$2; shift 2; for r; do [ -e "$t/$r" ] || { mkdir -p "$(dirname "$t/$r")" && cp -p "$f/$r" "$t/$r"; }; done"#, "sh", from_s.as_str(), to_s.as_str()];
    let rels: Vec<&str> = rels.collect();
    args.extend(rels.iter().copied());
    let _ = crate::hostfs::run(from, "sh", &args, &[], None);
}

/// The file as the last commit has it, or with `since_fork` as the commit
/// the branch left its base at has it. Empty for a file that commit lacks:
/// every line of it is new. None for what git ignores, or outside a
/// repository: there is nothing to compare such a file with.
pub fn committed_text(root: &Path, file: &Path, since_fork: bool) -> Option<String> {
    let rel = file.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
    let commit = since_fork.then(|| fork_point(root)).flatten().unwrap_or_else(|| "HEAD".into());
    if let Ok(text) = git_ok(root, &["show", &format!("{commit}:./{rel}")]) {
        return Some(text);
    }
    let in_repository = git_ok(root, &["rev-parse", "--is-inside-work-tree"]).is_ok();
    let ignored = git_ok(root, &["check-ignore", "-q", "--", &rel]).is_ok();
    (in_repository && !ignored).then(String::new)
}

/// A new name for the branch a worktree is on.
pub fn rename_branch(root: &Path, from: &str, to: &str) -> Result<(), String> {
    git_ok(root, &["branch", "-m", from, to]).map(|_| ())
}

/// Whether the repository has a branch of this name.
pub fn branch_exists(repo: &Path, branch: &str) -> bool {
    git_ok(repo, &["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}")]).is_ok()
}

/// Whether the branch was pushed: it follows a branch of a remote, or the
/// remote has one of its name (a push without `-u`).
pub fn has_upstream(root: &Path) -> bool {
    if git_ok(root, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).is_ok() {
        return true;
    }
    git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .is_some_and(|branch| git_ok(root, &["rev-parse", "--verify", "-q", &format!("refs/remotes/origin/{}", branch.trim())]).is_ok())
}

/// A branch name like `name` that neither this repository nor its origin
/// has: `name`, else `name-2`, `name-3`…
pub fn free_branch_name(repo: &Path, name: &str) -> String {
    let taken = |b: &str| {
        branch_exists(repo, b)
            || git_ok(repo, &["rev-parse", "--verify", "-q", &format!("refs/remotes/origin/{b}")]).is_ok()
            || crate::hostfs::stat(&task_worktree_dir(repo, b)).is_ok()
    };
    std::iter::once(name.to_string()).chain((2..100).map(|n| format!("{name}-{n}"))).find(|b| !taken(b)).unwrap_or_else(|| format!("{name}-{}", crate::state::now()))
}

/// A branch of origin as last fetched, for New Task to tell that the one a
/// title would make is there already.
#[derive(Clone, Debug, PartialEq)]
pub struct OriginBranch {
    /// Without `origin/`.
    pub name: String,
    /// Of its last commit.
    pub author: String,
    pub when: String,
}

/// origin's branches as last fetched, the latest first: no network.
pub fn origin_branches(repo: &Path) -> Vec<OriginBranch> {
    let listed = git(repo, &["for-each-ref", "--sort=-committerdate", "--format=%(refname:lstrip=3)%1f%(authorname)%1f%(committerdate:relative)", "refs/remotes/origin"]);
    listed
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\x1f');
            let name = parts.next()?.trim();
            (!name.is_empty() && name != "HEAD").then(|| OriginBranch { name: name.to_string(), author: parts.next().unwrap_or_default().to_string(), when: parts.next().unwrap_or_default().to_string() })
        })
        .collect()
}

/// A task's worktree on a branch of origin, fetched first: the branch of a
/// pull request that is still open. The local branch follows origin's.
pub fn remote_branch_worktree(repo: &Path, branch: &str, copy_env: bool) -> Result<PathBuf, String> {
    fetch_quietly(repo, &["fetch", "--quiet", "--no-auto-maintenance", "origin", &format!("+refs/heads/{branch}:refs/remotes/origin/{branch}")])?;
    let dir = worktree_at(repo, branch, &format!("origin/{branch}"), copy_env)?;
    let _ = git_ok(&dir, &["branch", "--set-upstream-to", &format!("origin/{branch}")]);
    Ok(dir)
}

/// Removes a worktree an agent made for itself. Its branch goes too when
/// everything on it is on a remote or another branch; else it stays, and
/// the reason is returned.
pub fn remove_side_worktree(repo: &Path, path: &Path, branch: &str) -> Result<Option<String>, String> {
    let named = !branch.is_empty() && !branch.starts_with('(');
    let own = if named { Some(format!("--exclude={branch}")) } else { None };
    let mut args = vec!["rev-list", "--count", "HEAD", "--not", "--remotes"];
    if let Some(own) = own.as_deref() {
        args.push(own);
    }
    args.push("--branches");
    let only_here: u32 = if path.exists() { git(path, &args).and_then(|n| n.trim().parse().ok()).unwrap_or(0) } else { 0 };
    remove_task_worktree(repo, path, "", false)?;
    if !named {
        return Ok(None);
    }
    if only_here > 0 {
        return Ok(Some(format!("The branch {branch} stays: {only_here} commit{} on it {} on no remote and no other branch.", if only_here == 1 { "" } else { "s" }, if only_here == 1 { "is" } else { "are" })));
    }
    git_ok(repo, &["branch", "-D", branch]).map(|_| None)
}

/// Removes a task's worktree and its branch `branch`, the one the task
/// owns, not whatever the worktree is on; a lock is overridden only when
/// `unlock`. The branch stays when it has commits that neither the
/// worktree's HEAD nor a remote or another branch has, and the reason is
/// returned.
pub fn remove_task_worktree(repo: &Path, path: &Path, branch: &str, unlock: bool) -> Result<Option<String>, String> {
    let named = !branch.is_empty() && !branch.starts_with('(');
    // Where the worktree's machine is (crate::hostfs), and by its path there.
    // A host that cannot be asked keeps the task: gone here, it would be left there, its branch and all.
    let exists = match crate::hostfs::stat(path) {
        Ok(_) => true,
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotConnected | std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::TimedOut) => return Err(format!("{e}: the task stays until it is")),
        Err(_) => false,
    };
    let only_there: u32 = if named && exists && branch_exists(repo, branch) {
        let exclude = format!("--exclude={branch}");
        git(path, &["rev-list", "--count", &format!("refs/heads/{branch}"), "--not", "HEAD", "--remotes", &exclude, "--branches"])
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or(0)
    } else {
        0
    };
    // A chat agent's conversation goes with its task (an archive keeps its copy).
    // A remote task's on its host; under its name of before too.
    let (files, threads) = crate::acp::journal_files(path, None);
    for file in files {
        let _ = crate::hostfs::remove_all(&file);
    }
    // What was written to its agent and not sent is on this machine.
    if let Some(draft) = crate::acp::draft_of(&crate::acp::journal_path(path)) {
        let _ = std::fs::remove_file(draft);
    }
    // Its chat's checkpoints: refs of the repository, not of the worktree.
    for thread in threads {
        crate::acp::forget_checkpoints(repo, &thread);
    }
    // And its plan's steps (task/steps.rs), and how far its review was read.
    if named {
        crate::acp::forget_checkpoints(repo, &crate::task::steps::thread(branch));
        crate::acp::forget_checkpoints(repo, &reviewed_thread(branch));
    }
    // So do its browser's logins.
    crate::browser::forget(path);
    let path_s = crate::hosts::there(path).to_string_lossy().into_owned();
    if exists && let Some(trash) = set_aside(repo, path, unlock) {
        // Its files, build output and all, go after: the task is gone at once.
        std::thread::spawn(move || delete_tree(&trash));
    } else if exists {
        let mut args = vec!["worktree", "remove", "--force"];
        if unlock {
            args.push("--force");
        }
        args.push(&path_s);
        git_ok(repo, &args)?;
    } else {
        let _ = git_ok(repo, &["worktree", "prune"]);
    }
    if !named {
        return Ok(None);
    }
    if only_there > 0 {
        return Ok(Some(format!(
            "The branch {branch} stays: {only_there} commit{} on it {} on no remote, no other branch and not where the worktree was.",
            if only_there == 1 { "" } else { "s" },
            if only_there == 1 { "is" } else { "are" }
        )));
    }
    let _ = git_ok(repo, &["branch", "-D", branch]);
    Ok(None)
}

/// Where a project's worktrees set aside wait to be deleted: beside them,
/// on their file system, so that setting one aside is a rename.
pub(super) fn trash_of(worktree: &Path) -> Option<PathBuf> {
    Some(worktree.parent()?.join(".ideae-trash"))
}

/// A local worktree taken out of git and out of the way at once, as `git
/// worktree remove` would, its files still to delete: moved to the trash
/// beside it, git's own record of it removed. None, nothing done, where
/// that cannot be (a remote one, locked and not to be unlocked, a move
/// across file systems, a file open on Windows): `git worktree remove` then.
pub(super) fn set_aside(repo: &Path, path: &Path, unlock: bool) -> Option<PathBuf> {
    // Only where the start's sweep looks ([`empty_trash`]): the project's folder of tasks.
    if crate::hosts::is_remote(path) || path.parent() != Some(task_worktrees(repo).as_path()) {
        return None;
    }
    let pointer = std::fs::read_to_string(path.join(".git")).ok()?;
    let admin = path.join(pointer.strip_prefix("gitdir:")?.trim());
    let common = git(repo, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let worktrees = Path::new(common.trim()).join("worktrees");
    // git's record of this worktree and nothing else.
    let admin = admin.canonicalize().ok()?;
    if admin.parent() != Some(worktrees.canonicalize().ok()?.as_path()) {
        return None;
    }
    if admin.join("locked").exists() && !unlock {
        return None;
    }
    let trash = trash_of(path)?;
    std::fs::create_dir_all(&trash).ok()?;
    let name = path.file_name()?.to_string_lossy();
    let aside = trash.join(format!("{name}-{}-{}", crate::state::now(), std::process::id()));
    std::fs::rename(path, &aside).ok()?;
    if std::fs::remove_dir_all(&admin).is_err() {
        let _ = git_ok(repo, &["worktree", "prune"]);
    }
    Some(aside)
}

/// Deletes a worktree set aside, its folders made writable first where
/// one is not (a Go module cache's are read-only). What stays is said on
/// stderr, and tried again at the next start.
pub(super) fn delete_tree(tree: &Path) {
    if std::fs::remove_dir_all(tree).is_ok() || !tree.exists() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut dirs = vec![tree.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            let Ok(meta) = std::fs::symlink_metadata(&dir) else { continue };
            if !meta.is_dir() {
                continue;
            }
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(meta.permissions().mode() | 0o700));
            dirs.extend(std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()));
        }
    }
    if let Err(e) = std::fs::remove_dir_all(tree) {
        eprintln!("{} stays: {e}", tree.display());
    }
}

/// Deletes what the trash beside `worktrees` (a project's folder of them)
/// still holds: worktrees set aside by a run that ended before it had.
pub fn empty_trash(worktrees: &Path) {
    let trash = worktrees.join(".ideae-trash");
    for entry in std::fs::read_dir(&trash).into_iter().flatten().flatten() {
        delete_tree(&entry.path());
    }
    let _ = std::fs::remove_dir(trash);
}
