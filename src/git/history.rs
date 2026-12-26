//! Commits, the history and the graph of branches.

use super::*;

#[derive(Clone, Debug)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    /// "3 weeks ago", and the moment itself (seconds since the epoch).
    pub date: String,
    pub time: i64,
    pub subject: String,
    /// The branches and tags that point at it: "main, origin/main, tag: v1".
    pub refs: String,
    /// Joins branches: shown dimmer, as there is seldom anything to read in one.
    pub merge: bool,
}

impl Commit {
    /// Its "3 weeks ago" from its time.
    pub(super) fn dated(self) -> Self {
        Self { date: ago(self.time), ..self }
    }

    /// Its moment whole, for under the pointer.
    pub fn when(&self) -> String {
        crate::local_time::full(self.time.max(0) as u64)
    }
}

/// Whose history is read and which commits of it: all fields empty, the
/// task's own branch, all of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistoryQuery {
    /// A branch, tag or commit other than HEAD.
    pub rev: String,
    /// In the message, whatever the case.
    pub text: String,
    pub author: String,
    /// Commits that touched this file or folder.
    pub path: String,
}

impl HistoryQuery {
    /// As typed into one field: words are looked for in the message,
    /// `@ann` is the author, `file:src/a.rs` what the commit touched.
    pub fn typed(rev: &str, typed: &str) -> Self {
        let mut query = Self { rev: rev.to_string(), ..Self::default() };
        let mut words = Vec::new();
        for word in typed.split_whitespace() {
            if let Some(author) = word.strip_prefix('@') {
                query.author = author.to_string();
            } else if let Some(path) = word.strip_prefix("file:") {
                query.path = path.to_string();
            } else {
                words.push(word);
            }
        }
        query.text = words.join(" ");
        query
    }
}

/// The newest `limit` commits reachable from HEAD.
pub fn history(root: &Path, limit: usize, query: &HistoryQuery) -> Vec<Commit> {
    let limit = format!("-n{limit}");
    let (text, author) = (format!("--grep={}", query.text), format!("--author={}", query.author));
    let mut args = vec!["log", limit.as_str(), "--format=%H%x1f%h%x1f%an%x1f%at%x1f%s%x1f%D%x1f%P%x1e"];
    if !query.text.is_empty() {
        args.extend([text.as_str(), "-i", "--fixed-strings"]);
    }
    if !query.author.is_empty() {
        args.push(author.as_str());
    }
    if !query.rev.is_empty() {
        args.push(query.rev.as_str());
    }
    args.push("--");
    if !query.path.is_empty() {
        args.push(query.path.as_str());
    }
    let out = git(root, &args).unwrap_or_default();
    out.split('\x1e')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split('\x1f');
            Some(Commit {
                hash: fields.next().filter(|h| !h.is_empty())?.to_string(),
                short: fields.next()?.to_string(),
                author: fields.next()?.to_string(),
                time: fields.next()?.trim().parse().unwrap_or(0),
                date: String::new(),
                subject: fields.next().unwrap_or_default().to_string(),
                // HEAD's own arrow says nothing the list does not.
                refs: fields.next().unwrap_or_default().split(", ").map(|name| name.trim_start_matches("HEAD -> ")).filter(|name| !name.is_empty() && *name != "HEAD" && !name.ends_with("/HEAD")).collect::<Vec<_>>().join(", "),
                merge: fields.next().is_some_and(|parents| parents.split_whitespace().count() > 1),
            })
            .map(Commit::dated)
        })
        .collect()
}

/// A commit of the graph of all branches, with its parents.
#[derive(Clone, Debug)]
pub struct GraphCommit {
    pub commit: Commit,
    pub parents: Vec<String>,
}

/// What the graph leaves out, kept in the repository's own config (so its
/// worktrees share it): branches by name pattern (`tenant/*`), and with
/// `own_only` those with no commit of their own but merges.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GraphFilter {
    pub hide: Vec<String>,
    pub own_only: bool,
}

pub fn graph_filter(root: &Path) -> GraphFilter {
    let hide = git(root, &["config", "--get", "ideae.graphHide"]).unwrap_or_default();
    GraphFilter {
        hide: hide.split([',', ' ']).map(str::trim).filter(|g| !g.is_empty()).map(str::to_string).collect(),
        own_only: git(root, &["config", "--get", "ideae.graphOwnOnly"]).is_some_and(|v| v.trim() == "true"),
    }
}

pub fn set_graph_filter(root: &Path, filter: &GraphFilter) {
    let _ = git(root, &["config", "--local", "ideae.graphHide", &filter.hide.join(", ")]);
    let _ = git(root, &["config", "--local", "ideae.graphOwnOnly", if filter.own_only { "true" } else { "false" }]);
}

/// The branches and where they point, as one line each: what tells that the
/// graph is to be read again.
pub fn refs_stamp(root: &Path) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let out = git(root, &["for-each-ref", "--format=%(objectname) %(refname)", "refs/heads", "refs/remotes"]).unwrap_or_default();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    out.hash(&mut hasher);
    hasher.finish()
}

/// Which branches of the remotes have commits of their own (not merges)
/// that the base has not; `known` keeps the answers by branch and commit, so a reload asks
/// only of the branches that moved.
pub(super) fn branches_with_work(root: &Path, known: &mut std::collections::HashMap<(String, String), bool>) -> Vec<(String, bool)> {
    let base = git(root, &["rev-parse", "--abbrev-ref", "origin/HEAD"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s != "origin/HEAD");
    // The remotes' branches only: one's own are never noise.
    let refs = git(root, &["for-each-ref", "--format=%(refname:short)%09%(objectname)%09%(refname)", "refs/remotes"]).unwrap_or_default();
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in refs.lines() {
        let mut parts = line.split('\t');
        let (Some(name), Some(oid), Some(full)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if full.ends_with("/HEAD") || Some(name) == base.as_deref() {
            continue;
        }
        let key = (name.to_string(), oid.to_string());
        seen.insert(key.clone());
        let has = *known.entry(key).or_insert_with(|| match &base {
            Some(base) => git(root, &["rev-list", "--count", "--no-merges", &format!("{base}..{oid}")]).is_some_and(|n| n.trim() != "0"),
            None => true,
        });
        found.push((full.to_string(), has));
    }
    known.retain(|key, _| seen.contains(key));
    found
}

/// The branches, local and of the remotes, whose history holds `hash`.
pub fn branches_containing(root: &Path, hash: &str) -> Vec<String> {
    git(root, &["for-each-ref", "--contains", hash, "--format=%(refname:short)%09%(refname)", "refs/heads", "refs/remotes"])
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, full)| !full.ends_with("/HEAD"))
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Prefixes under which a remote has many branches (`tenant/`, with how
/// many): families of branches the graph may be asked to leave out.
pub fn branch_families(root: &Path, at_least: usize) -> Vec<(String, usize)> {
    let refs = git(root, &["for-each-ref", "--format=%(refname:lstrip=3)", "refs/remotes"]).unwrap_or_default();
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for name in refs.lines() {
        if let Some((prefix, _)) = name.split_once('/') {
            *counts.entry(prefix).or_default() += 1;
        }
    }
    let mut families: Vec<(String, usize)> = counts.into_iter().filter(|(_, n)| *n >= at_least).map(|(p, n)| (format!("{p}/*"), n)).collect();
    families.sort_by(|a, b| b.1.cmp(&a.1));
    families
}

/// The newest `limit` commits of every branch, local and of the remotes
/// (tags only as names on them), newest first, with their parents.
pub fn graph(root: &Path, limit: usize, filter: &GraphFilter, known: &mut std::collections::HashMap<(String, String), bool>) -> Vec<GraphCommit> {
    let limit = format!("-n{limit}");
    let mut args: Vec<String> = vec!["log".into(), limit, "--date-order".into(), "--format=%H%x1f%h%x1f%an%x1f%at%x1f%s%x1f%D%x1f%P%x1e".into()];
    // Branches without work of their own, left out one by one.
    let idle: Vec<String> = if filter.own_only { branches_with_work(root, known).into_iter().filter(|(_, has)| !has).map(|(full, _)| full).collect() } else { Vec::new() };
    // An exclusion holds for the next --branches or --remotes only.
    for (kind, prefix) in [("--branches", "refs/heads/"), ("--remotes", "refs/remotes/")] {
        for glob in &filter.hide {
            args.push(format!("--exclude={}", if kind == "--remotes" { format!("*/{glob}") } else { glob.clone() }));
        }
        args.extend(idle.iter().filter_map(|full| full.strip_prefix(prefix)).map(|name| format!("--exclude={name}")));
        args.push(kind.into());
    }
    // Nor their names on the commits that are listed for other branches.
    for glob in &filter.hide {
        args.push(format!("--decorate-refs-exclude=refs/heads/{glob}"));
        args.push(format!("--decorate-refs-exclude=refs/remotes/*/{glob}"));
    }
    args.extend(idle.iter().map(|full| format!("--decorate-refs-exclude={full}")));
    args.extend(["HEAD".into(), "--".into()]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = git(root, &args).unwrap_or_default();
    out.split('\x1e')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split('\x1f');
            let commit = Commit {
                hash: fields.next().filter(|h| !h.is_empty())?.to_string(),
                short: fields.next()?.to_string(),
                author: fields.next()?.to_string(),
                time: fields.next()?.trim().parse().unwrap_or(0),
                date: String::new(),
                subject: fields.next().unwrap_or_default().to_string(),
                refs: fields.next().unwrap_or_default().split(", ").map(|name| name.trim_start_matches("HEAD -> ")).filter(|name| !name.is_empty() && *name != "HEAD" && !name.ends_with("/HEAD")).collect::<Vec<_>>().join(", "),
                merge: false,
            };
            let parents: Vec<String> = fields.next().unwrap_or_default().split_whitespace().map(str::to_string).collect();
            let commit = Commit { merge: parents.len() > 1, ..commit }.dated();
            Some(GraphCommit { commit, parents })
        })
        .collect()
}

/// The patch a commit introduced, against its first parent.
/// A commit's message past its subject, trailing blank lines left out.
pub fn commit_body(root: &Path, hash: &str) -> String {
    git(root, &["show", "-s", "--format=%b", hash, "--"]).map(|b| b.trim_end().to_string()).unwrap_or_default()
}

pub fn commit_patch(root: &Path, hash: &str) -> String {
    let mut args = vec!["show", "--format=", "--patch", "--first-parent", "-m"];
    args.extend(diff_args());
    args.extend_from_slice(&[hash, "--"]);
    git(root, &args).unwrap_or_default()
}

/// A file as a commit left it, or as it is now, not committed.
#[derive(Clone, Debug)]
pub struct FileVersion {
    /// None: what the worktree has that HEAD has not.
    pub commit: Option<Commit>,
    /// Its name then, and the one it had before that change.
    pub path: String,
    pub before: String,
}

/// A file's versions as far back as asked.
#[derive(Default)]
pub struct FileVersions {
    pub list: Vec<FileVersion>,
    /// There may be older ones.
    pub more: bool,
}

/// The versions of the file at `path` (from the worktree's root), newest
/// first, through its renames: what is not committed, then those of the
/// latest `limit` commits. None when git did not answer.
pub fn file_versions(root: &Path, path: &str, limit: usize) -> Option<FileVersions> {
    if git(root, &["rev-parse", "--verify", "-q", "HEAD"])?.is_empty() {
        // No commit yet.
        let list = vec![FileVersion { commit: None, path: path.to_string(), before: path.to_string() }];
        return Some(FileVersions { list, more: false });
    }
    let mut list = Vec::new();
    let mut before = name_before(&git(root, &["diff", "HEAD", "--name-status", "--find-renames", "-z"])?, path);
    if before.is_none() && !git(root, &["--literal-pathspecs", "ls-files", "--others", "-z", "--", path])?.is_empty() {
        // Renamed with no word to git: a file gone and a new one, told to be one when both are staged.
        let gone = !git(root, &["ls-files", "--deleted", "-z"])?.is_empty();
        let renamed = gone
            .then(|| worktree_snapshot(root, true))
            .flatten()
            .and_then(|now| git(root, &["diff", "HEAD", &now, "--name-status", "--find-renames", "-z"]))
            .and_then(|changed| name_before(&changed, path));
        before = Some(renamed.unwrap_or_else(|| path.to_string()));
    }
    let name = before.clone().unwrap_or_else(|| path.to_string());
    if let Some(before) = before {
        list.push(FileVersion { commit: None, path: path.to_string(), before });
    }
    let count = format!("-n{limit}");
    let out = git(root, &["--literal-pathspecs", "log", "--follow", count.as_str(), "--name-status", "-z", VERSION_FORMAT, "--", &name])?;
    let mut read = 0;
    let (mut names, mut whole) = (vec![name], true);
    for (commit, _, changed) in out.split('\x1e').skip(1).filter_map(version_record) {
        read += 1;
        let mut changed = changed.trim_start_matches(['\0', '\n']).split('\0').filter(|n| !n.is_empty());
        let (Some(status), Some(first)) = (changed.next(), changed.next()) else { continue };
        let path = changed.next().unwrap_or(first).to_string();
        // A copy of a file that goes on as it was: what came before is that one's. Of one the same commit
        // rewrote or took away, it is the file moved, with something left in its place.
        let copied = status.starts_with('C') && git(root, &["--literal-pathspecs", "diff-tree", "--root", "-r", "--no-commit-id", "--name-only", &commit.hash, "--", first])?.is_empty();
        let before = if copied { path.clone() } else { first.to_string() };
        if !copied && !names.contains(&before) {
            names.push(before.clone());
        }
        list.push(FileVersion { commit: Some(commit), path, before });
        if copied {
            whole = false;
            break;
        }
    }
    let more = whole && read >= limit;
    let (merges, order) = merged_versions(root, &names)?;
    if !merges.is_empty() {
        // Each where git lists it, a child before its parents; one git does not list, after the one it was after.
        let place = |version: &FileVersion| version.commit.as_ref().and_then(|c| order.get(&c.hash)).copied();
        let mut last = 0;
        let mut placed: Vec<(usize, FileVersion)> = list
            .into_iter()
            .map(|version| {
                last = if version.commit.is_some() { place(&version).map_or(last, |at| at + 1) } else { 0 };
                (last, version)
            })
            .collect();
        // Past the oldest read, or the copy, a merge is of what is not listed.
        let oldest = if more || !whole { placed.iter().map(|(at, _)| *at).max().unwrap_or(0) } else { usize::MAX };
        placed.extend(merges.into_iter().filter_map(|version| Some((place(&version)? + 1, version))).filter(|(at, _)| *at <= oldest));
        placed.sort_by_key(|(at, _)| *at);
        list = placed.into_iter().map(|(_, version)| version).collect();
    }
    Some(FileVersions { list, more })
}

const VERSION_FORMAT: &str = "--format=%x1e%H%x1f%h%x1f%an%x1f%at%x1f%s%x1f%P%x1f";

/// A record of `VERSION_FORMAT`: the commit, its parents, and what git says
/// after it.
fn version_record(record: &str) -> Option<(Commit, Vec<&str>, &str)> {
    let fields: Vec<&str> = record.splitn(7, '\x1f').collect();
    let &[hash, short, author, time, subject, parents, rest] = fields.as_slice() else { return None };
    let parents: Vec<&str> = parents.split_whitespace().collect();
    let commit = Commit {
        hash: hash.to_string(),
        short: short.to_string(),
        author: author.to_string(),
        time: time.trim().parse().unwrap_or(0),
        date: String::new(),
        subject: subject.to_string(),
        refs: String::new(),
        merge: parents.len() > 1,
    }
    .dated();
    Some((commit, parents, rest))
}

/// The merges that left the file as none of their parents had it (a
/// conflict resolved), by the names it has had, the latest first; and the
/// place of each commit of those names in git's order. Asked apart:
/// `--follow` passes merges over, or lists every one there is.
fn merged_versions(root: &Path, names: &[String]) -> Option<(Vec<FileVersion>, std::collections::HashMap<String, usize>)> {
    let mut args = vec!["--literal-pathspecs", "log", "--full-history", "--date-order", "-z", VERSION_FORMAT, "HEAD", "--"];
    args.extend(names.iter().map(String::as_str));
    let out = git(root, &args)?;
    let mut order = std::collections::HashMap::new();
    let mut merges = Vec::new();
    for (commit, parents, _) in out.split('\x1e').skip(1).filter_map(version_record) {
        order.insert(commit.hash.clone(), order.len());
        if commit.merge {
            merges.push((commit, parents));
        }
    }
    // The file in each merge and its parents, by every name it has had: asked in one go.
    let mut asked = String::new();
    for (commit, parents) in &merges {
        for rev in std::iter::once(commit.hash.as_str()).chain(parents.iter().copied()) {
            for name in names {
                asked += &format!("{rev}:{name}\n");
            }
        }
    }
    if asked.is_empty() {
        return Some((Vec::new(), order));
    }
    let told = Git::new(root, &["cat-file", "--batch-check"]).read_only().input(asked.as_bytes()).text().ok()?;
    let mut told = told.lines();
    let mut found = Vec::new();
    for (commit, parents) in merges {
        // The latest of its names that is there, and its text's hash.
        let mut sides = (0..=parents.len()).map(|_| {
            let there: Vec<&str> = told.by_ref().take(names.len()).collect();
            names.iter().zip(there).find(|(_, line)| line.split(' ').nth(1) == Some("blob")).map(|(name, line)| (name.clone(), line.split(' ').next().unwrap_or_default().to_string()))
        });
        let merged = sides.next().flatten();
        let had: Vec<_> = sides.collect();
        let Some((path, _)) = merged.filter(|(_, blob)| !had.iter().flatten().any(|(_, was)| was == blob)) else { continue };
        let before = had.into_iter().next().flatten().map_or_else(|| path.clone(), |(name, _)| name);
        found.push(FileVersion { commit: Some(commit), path, before });
    }
    Some((found, order))
}

/// What the file at `path` was called before the changes of a
/// `--name-status -z`; None when it is not among them.
fn name_before(changed: &str, path: &str) -> Option<String> {
    let mut names = changed.split('\0');
    while let Some(status) = names.next().filter(|s| !s.is_empty()) {
        let before = names.next()?;
        let now = if status.starts_with(['R', 'C']) { names.next()? } else { before };
        if now == path {
            return Some(before.to_string());
        }
    }
    None
}

/// What a version changed in the file, with all of the file around it
/// unless it is too large for that; empty when only its name changed. None
/// when git did not answer.
pub fn file_version_patch(root: &Path, version: &FileVersion) -> Option<String> {
    let from = match &version.commit {
        Some(commit) => parent_of(root, &commit.hash)?,
        None => commit_or_none(root, "HEAD")?,
    };
    sides_patch(root, (&from, &version.before), version.commit.as_ref().map(|c| c.hash.as_str()), &version.path)
}

/// The file from one of its versions to a later one: `together`, from
/// before the older one; else the two against each other.
pub fn file_span_patch(root: &Path, older: &FileVersion, newer: &FileVersion, together: bool) -> Option<String> {
    let Some(from) = &older.commit else { return Some(String::new()) };
    let (from, before) = if together { (parent_of(root, &from.hash)?, &older.before) } else { (from.hash.clone(), &older.path) };
    sides_patch(root, (&from, before), newer.commit.as_ref().map(|c| c.hash.as_str()), &newer.path)
}

/// What the diff of versions taken together has otherwise than chosen: those
/// of parallel branches are listed by date, not by what came of what.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Misses {
    /// Chosen, and not in it.
    pub left_out: usize,
    /// Not chosen, and in it.
    pub beside: usize,
    /// Taken back by it: before the oldest, and not in the newest.
    pub undone: usize,
}

/// `Misses` of the versions `taken`, the first the newest, among the `others` listed.
pub fn span_misses(root: &Path, taken: &[FileVersion], others: &[FileVersion]) -> Option<Misses> {
    let hashes = |versions: &[FileVersion]| versions.iter().filter_map(|v| v.commit.as_ref().map(|c| c.hash.clone())).collect::<Vec<_>>();
    let taken_hashes = hashes(taken);
    let Some(oldest) = taken_hashes.last() else { return Some(Misses::default()) };
    let newest = taken.first().and_then(|v| v.commit.as_ref()).map_or("HEAD", |c| c.hash.as_str());
    let parent = parent_of(root, oldest)?;
    let first = parent == EMPTY_TREE;
    let reached = |from: &str, but: &str| -> Option<std::collections::HashSet<String>> {
        let not = format!("^{but}");
        let mut args = vec!["rev-list", from];
        if but != EMPTY_TREE {
            args.push(&not);
        }
        args.push("--");
        Some(git(root, &args)?.lines().map(str::to_string).collect())
    };
    let there = reached(newest, &parent)?;
    let gone = if first { Default::default() } else { reached(&parent, newest)? };
    let others = hashes(others);
    Some(Misses {
        left_out: taken_hashes.iter().filter(|hash| !there.contains(*hash)).count(),
        beside: others.iter().filter(|hash| there.contains(*hash)).count(),
        undone: others.iter().chain(&taken_hashes).filter(|hash| gone.contains(*hash)).count(),
    })
}

/// The commit before `hash`, the first of a merge's; the empty tree before the first of all.
fn parent_of(root: &Path, hash: &str) -> Option<String> {
    commit_or_none(root, &format!("{hash}^"))
}

fn commit_or_none(root: &Path, rev: &str) -> Option<String> {
    let found = git(root, &["rev-parse", "--verify", "-q", rev])?;
    Some(if found.trim().is_empty() { EMPTY_TREE.to_string() } else { found.trim().to_string() })
}

/// A file at `from` by one name against the same file by another, at `to`
/// or in the worktree. The two texts themselves: whatever else has either
/// name, and whether git follows the file or ignores it, does not matter.
fn sides_patch(root: &Path, (from, before): (&str, &str), to: Option<&str>, path: &str) -> Option<String> {
    // Its size, and whether it is a submodule; none: not there.
    let entry = |rev: &str, path: &str| -> Option<Option<(u64, bool)>> {
        let out = git(root, &["ls-tree", "-l", "-z", rev, "--", path])?;
        let fields: Vec<&str> = out.split('\t').next().unwrap_or_default().split_whitespace().collect();
        Some((fields.len() > 1).then(|| (fields.last().and_then(|n| n.parse().ok()).unwrap_or(0), fields[1] == "commit")))
    };
    let there = entry(from, before)?;
    let here = match to {
        Some(to) => entry(to, path)?,
        None => match crate::hostfs::stat(&root.join(path)) {
            Ok(stat) => Some((stat.len, false)),
            // A folder it was in may be a file now.
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => None,
            Err(_) => return None,
        },
    };
    let module = there.is_some_and(|(_, module)| module) || here.is_some_and(|(_, module)| module);
    let mut args = vec!["--literal-pathspecs", "diff"];
    args.extend(diff_args());
    if there.max(here).map_or(0, |(size, _)| size) <= WHOLE_FILE_BYTES {
        // After the usual three: the last one counts.
        args.push("--unified=100000000");
    }
    let old = format!("{from}:{before}");
    let new = to.map(|to| format!("{to}:{path}"));
    match (there, here, to) {
        (None, None, _) => return Some(String::new()),
        // Its texts are commits of another repository: git tells which, by the path.
        _ if module => {
            args.push(from);
            args.extend(to);
            args.extend(["--", before]);
            if before != path {
                args.push(path);
            }
        }
        (None, Some(_), None) if git(root, &["--literal-pathspecs", "ls-files", "-z", "--", path])?.is_empty() => {
            let mut patch = String::new();
            new_file_patch(root, path, true, &mut patch);
            return Some(patch);
        }
        (Some(_), Some(_), Some(_)) => args.extend([old.as_str(), new.as_deref().unwrap_or_default()]),
        (Some(_), Some(_), None) => args.extend([old.as_str(), "--", path]),
        // On one side alone: against nothing, not against another file that has its name there.
        (None, Some(_), to) => {
            args.push(EMPTY_TREE);
            args.extend(to);
            args.extend(["--", path]);
        }
        (Some(_), None, _) => args.extend([from, EMPTY_TREE, "--", before]),
    }
    git(root, &args)
}
