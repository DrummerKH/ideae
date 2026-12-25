//! Staging, committing, pushing, a pull request.

use super::*;

/// Index (staged) and worktree (unstaged) state per path.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FileState {
    pub staged: bool,
    pub unstaged: bool,
    pub change: Change,
}

/// What became of a file since the last commit, as the tree colors it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Change {
    #[default]
    Modified,
    /// New, and added to the index.
    Added,
    /// New, and not added.
    Untracked,
    Conflict,
    /// Gone from disk, git has it still.
    Deleted,
}

/// What is staged, as a patch.
pub fn staged_patch(root: &Path) -> String {
    git(root, &["diff", "--cached"]).unwrap_or_default()
}

/// The messages of the latest `n` commits, newest first.
pub fn recent_messages(root: &Path, n: usize) -> Vec<String> {
    let log = git(root, &["log", &format!("-{n}"), "--format=%B%x1e"]).unwrap_or_default();
    log.split('\x1e').map(str::trim).filter(|m| !m.is_empty()).map(str::to_string).collect()
}

pub fn stage(root: &Path, paths: &[String]) -> Result<String, String> {
    let mut args = vec!["--literal-pathspecs", "add", "--"];
    args.extend(paths.iter().map(String::as_str));
    git_said(root, &args)
}

pub fn unstage(root: &Path, paths: &[String]) -> Result<String, String> {
    // A renamed file with the name it had, else that stays staged as deleted.
    let renamed = git(root, &["diff", "--cached", "--name-status", "-z", "--find-renames", "--diff-filter=R"]).unwrap_or_default();
    let mut fields = renamed.split('\0');
    let mut before = Vec::new();
    while let (Some(_), Some(from), Some(to)) = (fields.next(), fields.next(), fields.next()) {
        if paths.iter().any(|path| path == to) {
            before.push(from);
        }
    }
    // Not `restore --staged`: before the first commit it has no HEAD to restore from.
    let mut args = vec!["--literal-pathspecs", "reset", "-q", "--"];
    args.extend(paths.iter().map(String::as_str));
    args.extend(before);
    git_said(root, &args)
}

/// Of `paths`, those with something not staged, and whether each is in conflict. Git is asked, not the window: a name
/// neither in the index nor on disk (a deletion staged already) fails `add`, and with it every other.
fn not_staged(root: &Path, paths: &[String]) -> Result<Vec<(String, bool)>, String> {
    let status = git(root, &["status", "--porcelain", "-z", "--no-renames", "--untracked-files=all"]).ok_or("git did not tell what changed")?;
    let paths: std::collections::HashSet<&str> = paths.iter().map(String::as_str).collect();
    let found = status.split('\0').filter_map(|entry| Some((entry.get(..2)?, entry.get(3..)?))).filter(|(xy, path)| !xy.ends_with(' ') && paths.contains(path));
    Ok(found.map(|(xy, path)| (path.to_string(), xy.contains('U') || matches!(xy, "AA" | "DD"))).collect())
}

/// Stages what of `paths` is not staged yet.
pub fn stage_rest(root: &Path, paths: &[String]) -> Result<String, String> {
    let rest: Vec<String> = not_staged(root, paths)?.into_iter().map(|(path, _)| path).collect();
    if rest.is_empty() { Ok(String::new()) } else { stage(root, &rest) }
}

/// Of the files ticked whole, those changed since are staged again: what is committed is the file as it is now. Not
/// one that came into conflict meanwhile: staged, it would count as resolved.
pub fn stage_ticked(root: &Path, ticked: &[String]) -> Result<(), String> {
    if ticked.is_empty() {
        return Ok(());
    }
    let again: Vec<String> = not_staged(root, ticked)?.into_iter().filter(|(_, conflict)| !conflict).map(|(path, _)| path).collect();
    if again.is_empty() { Ok(()) } else { stage(root, &again).map(|_| ()) }
}

/// Commits what is staged; with nothing staged, everything (`git add -A`
/// first) if that is what was asked for (`all`), and not in place of files
/// chosen that have no change left. Asked of git here: what the window last read may be from before
/// a change was staged.
pub fn commit(root: &Path, message: &str, amend: bool, all: bool) -> Result<String, String> {
    if git(root, &["diff", "--cached", "--name-only"]).is_some_and(|staged| staged.trim().is_empty()) {
        if all {
            git_said(root, &["add", "-A"])?;
        } else if !amend {
            return Err("nothing chosen for the commit has a change left".into());
        }
    }
    if amend {
        git_said(root, &["commit", "--amend", "-m", message])
    } else {
        git_said(root, &["commit", "-m", message])
    }
}

/// Whether the last commit is on the remote: in the upstream (nothing
/// ahead of it), or, for a branch not published, in the branch work starts
/// from. With neither it is nowhere but here.
pub fn head_pushed(has_upstream: bool, ahead: u32, has_base: bool, ahead_of_base: u32) -> bool {
    if has_upstream {
        ahead == 0
    } else {
        has_base && ahead_of_base == 0
    }
}

/// Takes the last commit back: its changes are staged again, as they were
/// before it was made, and nothing in the files changes. For a commit that
/// is nowhere but here; `hash` is the one the asker saw, and another in
/// its place is left alone. Gives a line to tell, then the commit's message.
pub fn undo_commit(root: &Path, hash: &str) -> Result<String, String> {
    let head = git(root, &["rev-parse", "HEAD"]).unwrap_or_default();
    if hash.is_empty() || !head.trim().starts_with(hash) {
        return Err("the last commit is another one now".into());
    }
    if git(root, &["rev-parse", "--verify", "--quiet", "HEAD~1"]).is_none_or(|parent| parent.trim().is_empty()) {
        return Err("it is the first commit: there is nothing to go back to".into());
    }
    let message = last_message(root).unwrap_or_default();
    git_said(root, &["reset", "--soft", "HEAD~1"])?;
    Ok(format!("Undone {hash}: its changes are staged again\n{message}"))
}

/// The whole message of the last commit.
pub fn last_message(root: &Path) -> Option<String> {
    git(root, &["log", "-1", "--format=%B"]).map(|m| m.trim_end().to_string())
}

/// A push the remote turned down because it has commits this branch has
/// not, as git words it; not one that failed for any other reason.
pub fn push_refused(error: &str) -> bool {
    error.lines().any(|line| {
        let line = line.trim();
        (line.starts_with("! [rejected]") && ["(non-fast-forward)", "(fetch first)", "(stale info)"].iter().any(|why| line.ends_with(why)))
            || line.starts_with("Updates were rejected because the tip of your current branch is behind")
            || line.starts_with("Updates were rejected because the remote contains work")
    })
}

/// Where a branch pushes: the remote, and the branch there.
#[derive(Clone, Debug, PartialEq)]
pub struct PushTarget {
    pub remote: String,
    pub branch: String,
}

impl PushTarget {
    /// `origin/feature`.
    pub fn tracking(&self) -> String {
        format!("{}/{}", self.remote, self.branch)
    }
}

/// The branch's upstream, or `origin/<branch>` where a first push would go.
pub fn push_target(root: &Path) -> Option<PushTarget> {
    let head = git(root, &["symbolic-ref", "--short", "HEAD"])?.trim().to_string();
    let config = |key: &str| git(root, &["config", "--get", &format!("branch.{head}.{key}")]).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    match (config("remote"), config("merge")) {
        (Some(remote), Some(merge)) if remote != "." => Some(PushTarget { remote, branch: merge.strip_prefix("refs/heads/").unwrap_or(&merge).to_string() }),
        _ => Some(PushTarget { remote: "origin".into(), branch: head }),
    }
}

/// A push turned down: what the remote has that is not here.
#[derive(Clone, Debug)]
pub struct Diverged {
    pub target: PushTarget,
    /// The commit the remote branch is at, as fetched just now: an
    /// overwrite replaces that one and no other.
    pub remote_hash: String,
    /// The remote's commits not here, as "abc1234 subject (author)".
    pub theirs: Vec<String>,
    /// Why it is not to be overwritten, when it is not.
    pub keep: Option<String>,
}

/// Whether a branch is one not to overwrite: the repository's default
/// one, or one others have pushed to (`authors` of the commits that would
/// go; `me` the user's email).
pub fn keep_reason(branch: &str, default: Option<&str>, authors: &[(String, String)], me: Option<&str>) -> Option<String> {
    if default == Some(branch) || ["main", "master"].contains(&branch) {
        return Some(format!("{branch} is the repository's main branch"));
    }
    let others: std::collections::BTreeSet<&str> = authors.iter().filter(|(_, email)| me.is_none_or(|me| !email.eq_ignore_ascii_case(me))).map(|(name, _)| name.as_str()).collect();
    if !others.is_empty() {
        return Some(format!("the remote has commits by {}", others.into_iter().collect::<Vec<_>>().join(", ")));
    }
    None
}

/// Fetches the branch a push was turned down by, and tells what it has.
pub fn diverged(root: &Path) -> Result<Diverged, String> {
    let target = push_target(root).ok_or("not on a branch")?;
    let _ = fetch_quietly(root, &["fetch", "--quiet", "--no-auto-maintenance", &target.remote, &target.branch]);
    let tracking = target.tracking();
    let remote_hash = git(root, &["rev-parse", "--verify", "-q", &format!("refs/remotes/{tracking}")]).map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).ok_or_else(|| format!("{tracking} could not be read"))?;
    let log = git(root, &["log", "--format=%h %s%x1f%an%x1f%ae", &format!("HEAD..{remote_hash}")]).unwrap_or_default();
    let mut theirs = Vec::new();
    let mut authors = Vec::new();
    for line in log.lines() {
        let mut parts = line.split('\x1f');
        let (what, name, email) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        theirs.push(format!("{what} ({name})"));
        authors.push((name.to_string(), email.to_string()));
    }
    let me = git(root, &["config", "user.email"]).map(|m| m.trim().to_string());
    let keep = keep_reason(&target.branch, remote_default(root).as_deref(), &authors, me.as_deref());
    Ok(Diverged { target, remote_hash, theirs, keep })
}

/// Pushes; a push turned down for what the remote has comes back as what
/// it has, to be pulled first or overwritten.
pub fn push_or_tell(root: &Path, has_upstream: bool) -> Result<String, Result<Diverged, String>> {
    match push(root, has_upstream) {
        Ok(out) => Ok(out),
        Err(error) if push_refused(&error) => Err(diverged(root).map_err(|why| format!("{}: {why}", first_line(&error)))),
        Err(error) => Err(Err(error)),
    }
}

pub(super) fn first_line(text: &str) -> &str {
    text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default()
}

/// Brings in what the remote branch has (a rebase of the commits here onto
/// it, as `git pull --rebase` does), then pushes. A conflict undoes the
/// rebase: the branch is as it was, and the files that conflict are told.
pub fn pull_and_push(root: &Path, has_upstream: bool) -> Result<String, RebaseError> {
    let target = push_target(root).ok_or_else(|| RebaseError::Failed("not on a branch".into()))?;
    git_said(root, &["fetch", &target.remote, &target.branch]).map_err(|e| RebaseError::Failed(first_line(&e).to_string()))?;
    let theirs = target.tracking();
    if let Some(files) = merge_conflicts(root, None, &theirs).filter(|files| !files.is_empty()) {
        return Err(RebaseError::Conflicts(files));
    }
    if let Err(e) = git_said(root, &["rebase", "--autostash", &theirs]) {
        let conflicts: Vec<String> = git(root, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default().lines().map(str::to_string).collect();
        let _ = git_said(root, &["rebase", "--abort"]);
        return Err(if conflicts.is_empty() { RebaseError::Failed(first_line(&e).to_string()) } else { RebaseError::Conflicts(conflicts) });
    }
    push(root, has_upstream).map_err(|e| RebaseError::Failed(first_line(&e).to_string()))?;
    Ok(format!("Rebased onto {theirs} and pushed"))
}

/// Pushes over what the remote branch has, as long as it is still at the
/// commit that was shown (`--force-with-lease` with it): never a bare
/// `--force`.
pub fn push_overwrite(root: &Path, diverged: &Diverged) -> Result<String, String> {
    let Diverged { target, remote_hash, keep, .. } = diverged;
    if let Some(why) = keep {
        return Err(format!("not overwritten: {why}"));
    }
    let lease = format!("--force-with-lease=refs/heads/{}:{remote_hash}", target.branch);
    let refspec = format!("HEAD:refs/heads/{}", target.branch);
    git_said(root, &["push", "--set-upstream", &lease, &target.remote, &refspec])?;
    Ok(format!("Overwrote {}", target.tracking()))
}

/// Pushes, setting the upstream on the first push of a branch.
pub fn push(root: &Path, has_upstream: bool) -> Result<String, String> {
    if has_upstream {
        git_said(root, &["push"])
    } else {
        git_said(root, &["push", "-u", "origin", "HEAD"])
    }
}

/// The branch's pull request (GitHub) or merge request (GitLab), made
/// from its commits if there is none: pushed where the checkout is, asked
/// for here, where gh or glab has the user's sign-in. As `gh pr create
/// --fill` does, one commit gives its subject and body, several the
/// branch's name and their subjects.
/// What a request says of its task's tickets: its key for the title, and
/// a line for each (`Fixes DEV-1`, `Refs DEV-1`), none when `closes` is none.
#[derive(Clone, Debug, Default)]
pub struct RequestText {
    pub title_template: String,
    pub key: String,
    pub tickets: Vec<(String, String)>,
    pub closes: String,
}

impl RequestText {
    pub fn title(&self, title: &str) -> String {
        crate::layers::request_title(&self.title_template, &self.key, title)
    }

    pub fn body(&self, body: &str) -> String {
        let word = match self.closes.as_str() {
            "fixes" => "Fixes",
            "refs" => "Refs",
            _ => return body.to_string(),
        };
        let lines: Vec<String> = self.tickets.iter().map(|(key, url)| if url.is_empty() { format!("{word} {key}") } else { format!("{word} {key} ({url})") }).collect();
        if lines.is_empty() {
            return body.to_string();
        }
        let body = body.trim_end();
        if body.is_empty() { lines.join("\n") } else { format!("{body}\n\n{}", lines.join("\n")) }
    }
}

pub fn pull_request(root: &Path, has_upstream: bool, text: &RequestText) -> Result<String, String> {
    let host = crate::integrations::code_host(root).map_err(|e| e.to_string())?;
    let branch = git_said(root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if let Ok(Some(url)) = host.existing_pr(root, &branch) {
        return Ok(url);
    }
    push(root, has_upstream)?;
    let base = base_ref(root).unwrap_or_else(|| "origin/main".into());
    let log = git_said(root, &["log", "--reverse", "--format=%s%x1f%b%x1e", &format!("{base}..HEAD")])?;
    let commits: Vec<(&str, &str)> = log.split('\x1e').map(str::trim).filter(|c| !c.is_empty()).filter_map(|c| c.split_once('\x1f')).collect();
    let (title, body) = match commits.as_slice() {
        [(subject, body)] => (subject.to_string(), body.trim().to_string()),
        many => (branch.clone(), many.iter().map(|(subject, _)| format!("- {subject}")).collect::<Vec<_>>().join("\n")),
    };
    let into = base.split_once('/').map_or(base.as_str(), |(_, b)| b);
    host.create_pr(root, &branch, into, &text.title(&title), &text.body(&body)).map_err(|e| e.to_string())
}

/// A task's base as its request or project names it (`production`, `origin/production`), as found here: on origin,
/// else a branch of here; with its commit.
pub(super) fn hinted_branch(root: &Path, hint: &str) -> Option<(String, String)> {
    let name = hint.trim().trim_start_matches("origin/");
    [format!("origin/{name}"), name.to_string()].into_iter().find_map(|candidate| {
        let oid = git(root, &["rev-parse", "--verify", "-q", &format!("{candidate}^{{commit}}")])?.trim().to_string();
        (!oid.is_empty()).then_some((candidate, oid))
    })
}

pub fn base_ref(root: &Path) -> Option<String> {
    let nonempty = |out: Option<String>| out.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(r) = nonempty(git(root, &["rev-parse", "--abbrev-ref", "origin/HEAD"])) {
        if r != "origin/HEAD" {
            return Some(r);
        }
    }
    ["origin/main", "origin/master", "main", "master"]
        .into_iter()
        .find(|c| nonempty(git(root, &["rev-parse", "--verify", "-q", c])).is_some())
        .map(str::to_string)
}
