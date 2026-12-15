//! Archived tasks: what a task is when it is done, in one file, and what
//! brings it back. A task is a goal, its branch a carrier: archiving keeps
//! the goal (title, prompt, PR, what the agent said), the agent's sessions
//! and whatever work exists nowhere else, then the worktree and the local
//! branch go. Restoring makes a new worktree and lets the agent go on with
//! the same conversation.
//!
//! One `.tar.zst` per task (`.tar.gz` of before read as well), in `<state dir>/archive/<project>-<hash>/`:
//! - `task.json`, first, so a list reads only that (`Meta`);
//! - `sessions/<n>/<file>`: the files of the task's n-th agent session,
//!   relative to where its adapter keeps them (`Adapter::session_base`);
//! - `work/unpushed.bundle`: commits on no remote and no other branch;
//! - `work/uncommitted.patch`: changes not committed, new files too, binary-safe;
//! - `chat.jsonl`: a chat agent's conversation as the app kept it (src/acp);
//! - `chat-children/<file>`: what its subagents said and did, beside it;
//! - `out/<file>`: the task's results, its `.ideae/out/` (not in git);
//! - `in/<file>`: what the user gave its agent, its `.ideae/in/` (not in git).
//!
//! A deferred task is an archive the clean-up leaves, with perhaps a day
//! it comes back on: `deferred.json` in the archive folder says which, so
//! deferring and changing one's day write no archive again.
//!
//! zstd and not gzip: an agent's transcripts run to tens of megabytes, which
//! zstd packs some fifteen times faster and to half the size; read back
//! whole to check it, its frames' own checksum checked as well. Builds
//! compile C for every target already (SQLite). An archive on another
//! machine is made there by its `tar`, gzip still: zstd may not be there.

use std::{
    fs::File,
    io::{BufReader, BufWriter, Read as _, Write as _},
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::agents::{Kind, Profile};

pub const FORMAT: u32 = 1;
const EXT: &str = ".tar.zst";
/// Archives written before zstd, and those made on another machine.
const GZ_EXT: &str = ".tar.gz";
const META: &str = "task.json";
const BUNDLE: &str = "work/unpushed.bundle";
const PATCH: &str = "work/uncommitted.patch";
const CHAT: &str = "chat.jsonl";
/// Its subagents' sessions, under this.
const CHAT_CHILDREN: &str = "chat-children";
/// The task's `.ideae/out/`, under this.
const OUT: &str = "out";
/// The task's `.ideae/in/`, under this.
const IN: &str = "in";
/// A chat's own files (its folder but git's and ideae's), under this: a
/// chat is archived without a bundle or a patch, its files are its work.
const FILES: &str = "files";
/// Results larger than this, each, or past this in all, are not kept.
const OUT_FILE_MOST: u64 = 64 << 20;
const OUT_MOST: u64 = 256 << 20;
const DEFERRED: &str = "deferred.json";
/// Notes written on archived tasks, by file name as `deferred.json`: the
/// archive itself is not written again for a line of text.
const MEMOS: &str = "memos.json";
/// A remote task's archive is on its host; here only this, its facts and where it is.
const STUB_EXT: &str = ".remote.json";

/// What an archive says of its task.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Meta {
    pub format: u32,
    /// The version of ideae that wrote it.
    pub ideae: String,
    pub title: String,
    pub prompt: String,
    /// The project's main checkout, and the worktree the task had.
    pub project: PathBuf,
    pub worktree: PathBuf,
    pub branch: String,
    /// The commit the task's branch left its base at, and its last.
    pub base: String,
    pub head: String,
    pub pr: Option<PrMeta>,
    /// Review comments not sent to the agent.
    pub review: Vec<crate::state::ReviewNote>,
    /// What the agent said last.
    pub said: Option<String>,
    pub sessions: Vec<SessionMeta>,
    /// The agent chosen when it was made, by profile id.
    pub agent: String,
    /// What its agent alone was told, when it was a variant.
    pub note: String,
    /// Unix seconds.
    pub created: u64,
    pub archived: u64,
    /// The branch's commits since its base, newest first (at most 50).
    pub commits: Vec<CommitLine>,
    /// Of those, the ones on no remote and no other branch: in the bundle.
    pub unpushed: Vec<CommitLine>,
    /// The files with changes not committed: in the patch.
    pub uncommitted: Vec<String>,
    /// Its tickets, request and addresses (`TaskState::links`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<crate::state::TaskLink>,
    /// A review of a colleague's work (`TaskState::review`): restored one,
    /// its Push still asks first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reviewing: bool,
    /// A chat of no project (workspace/chats.rs): no commits or patch of
    /// its own kept, its files as they are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chat: bool,
    /// Its tabs shown in the sidebar (`TaskSession::kept`): as they were, those taken away not back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<crate::state::Kept>,
    /// The user's note on it (`TaskRecord::memo`) when it was archived; one
    /// written since is in `memos.json`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub memo: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct PrMeta {
    pub number: u64,
    pub url: String,
    /// open, draft, merged or closed, when it was archived.
    pub state: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SessionMeta {
    pub profile: String,
    /// The profile's name and kind then: it may be gone by the restore.
    pub name: String,
    pub kind: Kind,
    pub id: Option<String>,
    pub started: u64,
    /// Relative to the adapter's base, with `/`.
    pub files: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct CommitLine {
    pub sha: String,
    pub subject: String,
}

impl CommitLine {
    pub fn short(&self) -> &str {
        prefix(&self.sha, 8)
    }
}

/// The first `n` characters, whatever an archive holds.
pub fn prefix(text: &str, n: usize) -> &str {
    text.char_indices().nth(n).map_or(text, |(at, _)| &text[..at])
}

/// Where archives are: `IDEAE_ARCHIVE_DIR`, else next to the state (so a
/// scratch `IDEAE_STATE` has scratch archives, and ideae-dev its own).
pub fn root() -> PathBuf {
    std::env::var_os("IDEAE_ARCHIVE_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::state::state_dir().join("archive"))
}

/// A name for a file or folder, of letters, digits, `.`, `_` and `-`.
fn clean(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' }).take(60).collect();
    let cleaned = cleaned.trim_matches(|c| c == '-' || c == '.').to_string();
    if cleaned.is_empty() { "task".into() } else { cleaned }
}

/// The folder of a project's archives: its name and a hash of its path.
pub fn project_dir(root: &Path, project: &Path) -> PathBuf {
    use sha2::{Digest as _, Sha256};
    let name = project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let hash = Sha256::digest(project.to_string_lossy().as_bytes());
    let hex: String = hash.iter().take(4).map(|b| format!("{b:02x}")).collect();
    root.join(format!("{}-{hex}", clean(&name)))
}

/// A new key for a task's archive: its branch and when.
pub fn new_key(branch: &str, now: u64) -> String {
    format!("{}-{now}", clean(branch))
}

pub fn file_of(root: &Path, project: &Path, key: &str) -> PathBuf {
    project_dir(root, project).join(format!("{key}{EXT}"))
}

/// The key of an archive file, its name without the extension.
pub fn key_of(file: &Path) -> String {
    file.file_name().map(|n| n.to_string_lossy().trim_end_matches(EXT).trim_end_matches(GZ_EXT).trim_end_matches(STUB_EXT).to_string()).unwrap_or_default()
}

/// A day as `2026-11-17`, UTC.
pub fn date(secs: u64) -> String {
    ideae_core::time::day(secs as i64)
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    crate::git::git_ok(root, args)
}

/// Commits of `git log` with these arguments, as sha and subject.
fn commit_lines(root: &Path, args: &[&str]) -> Vec<CommitLine> {
    let mut all = vec!["log", "--format=%H%x00%s"];
    all.extend_from_slice(args);
    git(root, &all)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (sha, subject) = line.split_once('\0')?;
            Some(CommitLine { sha: sha.to_string(), subject: subject.to_string() })
        })
        .collect()
}

/// The commits of `root`'s HEAD that are on no remote and no other local
/// branch: what deleting its branch would lose. Merges are left out.
#[cfg(all(test, unix))]
pub fn unpushed(root: &Path) -> Vec<CommitLine> {
    unpushed_of(root, "")
}

/// The same, `own` (the task's branch, which goes with it) not counted as
/// another branch either, though the worktree be on none or another.
fn unpushed_of(root: &Path, own: &str) -> Vec<CommitLine> {
    let mut args = vec!["--no-merges".to_string(), "HEAD".into(), "--not".into(), "--remotes".into()];
    args.extend(going_with(root, own));
    args.push("--branches".into());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    commit_lines(root, &args)
}

/// `--exclude`s for the branches that go with the task: the one checked
/// out and its own.
fn going_with(root: &Path, own: &str) -> Vec<String> {
    let here = git(root, &["symbolic-ref", "--short", "-q", "HEAD"]).map(|b| b.trim().to_string()).unwrap_or_default();
    let mut names = vec![here];
    if !own.is_empty() && !own.starts_with('(') && !names.iter().any(|n| n == own) {
        names.push(own.to_string());
    }
    names.into_iter().filter(|n| !n.is_empty()).map(|n| format!("--exclude={n}")).collect()
}

/// Everything not committed in `root`, new files not ignored too, as one
/// binary-safe patch against HEAD, with the names of its files. The
/// worktree's own index is not touched: a copy of it is, whose stat data
/// spares git reading every file again (an empty index has it hash them all).
fn uncommitted_patch(root: &Path, scratch_index: &Path, out: &Path) -> Result<Vec<String>, String> {
    let with_index = |args: &[&str]| -> Result<std::process::Output, String> {
        crate::procs::command("git")
            .env("GIT_INDEX_FILE", scratch_index)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["-c", "core.quotePath=false", "-C"])
            .arg(root)
            .args(args)
            .output()
            .map_err(|e| format!("git: {e}"))
            .and_then(|o| if o.status.success() { Ok(o) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) })
    };
    // Asked without GIT_INDEX_FILE, which `--git-path index` would name.
    let own = git(root, &["rev-parse", "--path-format=absolute", "--git-path", "index"]).ok().map(|o| PathBuf::from(o.trim()));
    let copied = own.is_some_and(|own| std::fs::copy(own, scratch_index).is_ok());
    // An entry marked assume-unchanged (a lowercase tag) or skip-worktree (S)
    // is not looked at by `add -A`: its changes would be left out, then gone
    // with the worktree. Such an index is not taken: HEAD's is.
    let flagged = || with_index(&["ls-files", "-v"]).map_or(true, |o| o.stdout.split(|b| *b == b'\n').any(|l| l.first().is_some_and(|t| t.is_ascii_lowercase() || *t == b'S')));
    if !copied || flagged() {
        with_index(&["read-tree", "HEAD"])?;
    }
    with_index(&["add", "-A"])?;
    let names = with_index(&["diff", "--cached", "--name-only", "-z", "HEAD"])?;
    let names: Vec<String> = String::from_utf8_lossy(&names.stdout).split('\0').filter(|n| !n.is_empty()).map(str::to_string).collect();
    if names.is_empty() {
        return Ok(names);
    }
    let file = File::create(out).map_err(|e| e.to_string())?;
    let status = crate::procs::command("git")
        .env("GIT_INDEX_FILE", scratch_index)
        .args(["-C"])
        .arg(root)
        .args(["diff", "--cached", "--binary", "--no-color", "--no-ext-diff", "--no-textconv", "HEAD"])
        .stdout(file)
        .status()
        .map_err(|e| format!("git: {e}"))?;
    if !status.success() {
        return Err("git diff of the uncommitted changes failed".into());
    }
    Ok(names)
}

/// What the app hands over to archive a task: its facts, and the profile
/// of each of its sessions (none: removed since).
pub struct Job {
    pub meta: Meta,
    pub profiles: Vec<Option<Profile>>,
    pub dest: PathBuf,
}

/// A folder removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes the archive of the task at `job.meta.worktree` to `job.dest`
/// and reads it back. Nothing of the worktree changes; on any error no
/// archive is left. Returns what was written. Not for the UI thread.
pub fn write(job: Job) -> Result<Meta, String> {
    if crate::hosts::is_remote(&job.meta.worktree) {
        return write_remote(job);
    }
    let Job { mut meta, profiles, dest } = job;
    let root = meta.worktree.clone();
    let dir = dest.parent().ok_or("no folder for the archive")?.to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = dest.file_name().ok_or("no name for the archive")?.to_string_lossy().into_owned();
    let scratch = Scratch(dir.join(format!(".{name}.work{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&scratch.0);
    std::fs::create_dir_all(&scratch.0).map_err(|e| e.to_string())?;

    // Three parts that wait on none of the others, at once: what git tells
    // of the commits (and their bundle), the uncommitted changes, the
    // agents' sessions.
    let (meta_ref, profiles_ref, root_ref, scratch_ref) = (&meta, &profiles, &root, &scratch);
    let (commits, uncommitted, found) = std::thread::scope(|scope| {
        let (meta, profiles, root, scratch) = (meta_ref, profiles_ref, root_ref, scratch_ref);
        let commits = scope.spawn(move || -> Result<(Meta, Option<PathBuf>), String> {
            let mut meta = meta.clone();
            fill(&mut meta, root)?;
            if meta.chat {
                meta.unpushed.clear();
            }
            if meta.unpushed.is_empty() {
                return Ok((meta, None));
            }
            let bundle = scratch.0.join("unpushed.bundle");
            let bundle_s = bundle.to_string_lossy().into_owned();
            let mut args = vec!["bundle", "create", "-q", &bundle_s, "HEAD", "--not", "--remotes"];
            let going = going_with(root, &meta.branch);
            args.extend(going.iter().map(String::as_str));
            args.push("--branches");
            git(root, &args).map_err(|e| format!("the bundle of unpushed commits: {e}"))?;
            Ok((meta, Some(bundle)))
        });
        let patch = scratch.0.join("uncommitted.patch");
        let chat = meta.chat;
        let uncommitted = scope.spawn(move || match chat {
            true => Ok((Vec::new(), patch.clone())),
            false => uncommitted_patch(root, &scratch.0.join("index"), &patch).map(|names| (names, patch.clone())).map_err(|e| format!("the uncommitted changes: {e}")),
        });
        let found = scope.spawn(move || {
            let mut sessions = meta.sessions.clone();
            let mut files: Vec<(PathBuf, String)> = Vec::new();
            for (n, (session, profile)) in sessions.iter_mut().zip(profiles).enumerate() {
                let Some(profile) = profile else { continue };
                let Some(found) = profile.adapter().session_files(profile, root, session.id.as_deref()) else { continue };
                if session.id.is_none() {
                    session.id = found.id.clone();
                }
                for rel in found.files {
                    let Some(name) = archive_name(&rel) else { continue };
                    let from = found.base.join(&rel);
                    // A session of before whose file is gone is found as the latest: that one goes once.
                    if files.iter().any(|(f, _)| *f == from) {
                        continue;
                    }
                    files.push((from, format!("sessions/{n}/{name}")));
                    session.files.push(name);
                }
            }
            let said = meta.said.clone().or_else(|| {
                let last = sessions.iter().zip(profiles).rev().find_map(|(s, p)| Some((s, p.as_ref()?)));
                last.and_then(|(s, p)| p.adapter().last_answer(&p.adapter().transcript(p, &root, s.id.as_deref())?))
            });
            (sessions, files, said)
        });
        let joined = |e: Box<dyn std::any::Any + Send>| e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_else(|| "a part of the archive failed".into());
        (commits.join().map_err(joined).and_then(|r| r), uncommitted.join().map_err(joined).and_then(|r| r), found.join().map_err(joined))
    });
    let (filled, bundle) = commits?;
    let (names, patch) = uncommitted?;
    let (sessions_meta, sessions, said) = found?;
    meta = Meta { sessions: sessions_meta, said, uncommitted: names, ..filled };

    // What exists nowhere else: in files of the scratch folder first.
    let mut work: Vec<(PathBuf, &str)> = Vec::new();
    if let Some(bundle) = bundle {
        work.push((bundle, BUNDLE));
    }
    if !meta.uncommitted.is_empty() {
        work.push((patch, PATCH));
    }
    let chat = crate::acp::journal_found(&root, None);
    let mut outs = out_files(&root);
    if chat.is_file() {
        outs.extend(files_under(&ideae_core::acp::children_dir(&chat), CHAT_CHILDREN, &[]).0);
        work.push((chat, CHAT));
    }
    if meta.chat {
        // A chat's folder is removed after: what would not fit stops the archive, never lost unsaid.
        let (files, left) = files_under(&root, FILES, &[".git", ".ideae"]);
        if !left.is_empty() {
            let shown: Vec<&str> = left.iter().take(5).map(String::as_str).collect();
            let more = if left.len() > shown.len() { format!(" and {} more", left.len() - shown.len()) } else { String::new() };
            return Err(format!(
                "Not archived: the chat's {}{more} would not be kept (a file over {} MB, all over {} MB, or a link). Move or delete them, then archive again.",
                shown.join(", "),
                OUT_FILE_MOST >> 20,
                OUT_MOST >> 20
            ));
        }
        outs.extend(files);
    }

    let tmp = dir.join(format!(".{name}.tmp{}", std::process::id()));
    let written = (|| -> Result<Vec<(String, u64)>, String> {
        let file = File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let mut zstd = zstd::stream::write::Encoder::new(BufWriter::new(file), 3).map_err(|e| e.to_string())?;
        zstd.include_checksum(true).map_err(|e| e.to_string())?;
        let mut tar = tar::Builder::new(zstd);
        let mut expected = Vec::new();
        let json = serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?;
        let mut header = tar::Header::new_gnu();
        header.set_size(json.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(meta.archived);
        header.set_cksum();
        tar.append_data(&mut header, META, json.as_slice()).map_err(|e| e.to_string())?;
        expected.push((META.to_string(), json.len() as u64));
        for (from, name) in sessions.iter().chain(&outs).map(|(f, n)| (f, n.as_str())).chain(work.iter().map(|(f, n)| (f, *n))) {
            let mut source = File::open(from).map_err(|e| format!("{}: {e}", from.display()))?;
            let size = source.metadata().map_err(|e| e.to_string())?.len();
            let mut header = tar::Header::new_gnu();
            header.set_size(size);
            header.set_mode(0o644);
            header.set_mtime(meta.archived);
            header.set_cksum();
            // A transcript may still grow: what it had when looked at is what goes in.
            tar.append_data(&mut header, name, (&mut source).take(size)).map_err(|e| format!("{}: {e}", from.display()))?;
            expected.push((name.to_string(), size));
        }
        let zstd = tar.into_inner().map_err(|e| e.to_string())?;
        let file = zstd.finish().map_err(|e| e.to_string())?.into_inner().map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        Ok(expected)
    })();
    let verified = written.and_then(|expected| {
        let found = entries(&tmp)?;
        if found != expected {
            return Err("the archive read back is not what was written".into());
        }
        Ok(())
    });
    if let Err(e) = verified.and_then(|()| std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    // Archived again in the place of one of before zstd: that one is this one now.
    let before = dest.with_file_name(format!("{}{GZ_EXT}", key_of(&dest)));
    if before != dest {
        let _ = std::fs::remove_file(before);
    }
    Ok(meta)
}

/// The files of the task's `.ideae/out/` and `.ideae/in/` and their names
/// in the archive, links not followed, within the bounds.
fn out_files(root: &Path) -> Vec<(PathBuf, String)> {
    let mut files = files_under(&root.join(ideae_core::out::OUT), OUT, &[]).0;
    files.extend(files_under(&root.join(ideae_core::out::IN), IN, &[]).0);
    files
}

/// The files under `base` and their names in the archive under `prefix`,
/// links not followed, within the bounds; `skip`: names of `base` left out.
/// Then those that were not taken: too large, over the bounds, links.
fn files_under(base: &Path, prefix: &str, skip: &[&str]) -> (Vec<(PathBuf, String)>, Vec<String>) {
    let base = base.to_path_buf();
    let mut found = Vec::new();
    let mut left = Vec::new();
    let mut total = 0;
    let mut dirs = vec![base.clone()];
    while let Some(dir) = dirs.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        let mut entries: Vec<_> = read.flatten().filter(|e| dir != base || !skip.iter().any(|s| e.file_name() == *s)).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_file() {
                let size = entry.metadata().map_or(u64::MAX, |m| m.len());
                let Some(name) = path.strip_prefix(&base).ok().and_then(archive_name) else { continue };
                if size <= OUT_FILE_MOST && total + size <= OUT_MOST {
                    total += size;
                    found.push((path, format!("{prefix}/{name}")));
                } else {
                    left.push(name);
                }
            } else if kind.is_symlink() {
                left.extend(path.strip_prefix(&base).ok().and_then(archive_name));
            }
        }
    }
    (found, left)
}

/// What git tells of the task for its archive: where it is, what it made,
/// what is nowhere else.
fn fill(meta: &mut Meta, root: &Path) -> Result<(), String> {
    meta.format = FORMAT;
    meta.ideae = env!("CARGO_PKG_VERSION").to_string();
    meta.archived = crate::state::now();
    meta.head = git(root, &["rev-parse", "HEAD"]).map(|h| h.trim().to_string()).map_err(|e| format!("{}: {e}", root.display()))?;
    if meta.base.is_empty() {
        meta.base = crate::git::fork_point(root).unwrap_or_default();
    }
    if !meta.base.is_empty() && meta.base != meta.head {
        meta.commits = commit_lines(root, &["-n", "50", &format!("{}..HEAD", meta.base)]);
    }
    meta.unpushed = unpushed_of(root, &meta.branch);
    Ok(())
}

// ------------------------------------------------------------ on another machine

/// What is kept here of a remote task's archive.
#[derive(Serialize, Deserialize)]
struct Stub {
    meta: Meta,
    /// The archive, keyed on its host ([`crate::hosts`]).
    there: PathBuf,
    size: u64,
}

pub fn is_stub(file: &Path) -> bool {
    file.to_string_lossy().ends_with(STUB_EXT)
}

/// Where the stub of an archive at `file` (as [`file_of`] names it) is.
pub fn stub_of(file: &Path) -> PathBuf {
    file.with_file_name(format!("{}{STUB_EXT}", key_of(file)))
}

fn read_stub(file: &Path) -> Result<Stub, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// `line` in a shell on `root`'s machine, in it, with `args` as `$1`…:
/// what it printed.
fn sh(root: &Path, line: &str, args: &[&str], input: Option<&[u8]>) -> Result<String, String> {
    let mut all = vec!["-c", line, "sh"];
    all.extend_from_slice(args);
    let out = crate::hostfs::run(root, "sh", &all, &[], input).map_err(|e| e.to_string())?;
    if out.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(out.stderr.trim().to_string()) }
}

/// A remote task's archive, made and kept on its host: there the work
/// nowhere else (unpushed commits, the uncommitted changes) is packed
/// with its facts; here only a stub at `job.dest` tells of it. Its chat's
/// conversation goes in it too (its task's goes with it); a terminal
/// agent's stays where the agent keeps it there.
fn write_remote(job: Job) -> Result<Meta, String> {
    let Job { mut meta, dest, .. } = job;
    let root = meta.worktree.clone();
    let (host, _) = crate::hosts::split(&root).ok_or("not a remote task")?;
    fill(&mut meta, &root)?;
    let home = sh(&root, "printf %s \"$HOME\"", &[], None)?;
    let project = project_dir(Path::new(""), &meta.project);
    let dir = Path::new(&home).join(".local/share").join(crate::state::APP_ID).join("archive").join(&project);
    let key = key_of(&dest);
    let file = dir.join(format!("{key}{GZ_EXT}"));
    let scratch = dir.join(format!(".{key}.work"));
    let (file_s, scratch_s) = (file.display().to_string(), scratch.display().to_string());

    // The work, into the scratch folder there; the names of the files not committed back.
    let mut args = vec![scratch_s.as_str(), if meta.unpushed.is_empty() { "0" } else { "1" }];
    let going = going_with(&root, &meta.branch);
    args.extend(going.iter().map(String::as_str));
    let gather = r#"set -e; s=$1; bundle=$2; shift 2
rm -rf "$s"; mkdir -p "$s/work"
if [ "$bundle" = 1 ]; then git bundle create -q "$s/work/unpushed.bundle" HEAD --not --remotes "$@" --branches; fi
own=$(git rev-parse --path-format=absolute --git-path index 2>/dev/null) || own=
export GIT_INDEX_FILE="$s/index"
if ! { [ -n "$own" ] && cp "$own" "$s/index" 2>/dev/null; } || git ls-files -v | grep -q '^[a-zS]'; then git read-tree HEAD; fi
git add -A
git -c core.quotePath=false diff --cached --name-only -z HEAD
git diff --cached --binary --no-color --no-ext-diff --no-textconv HEAD > "$s/work/uncommitted.patch"
rm -f "$s/index""#;
    let cleanup = |e: String| {
        let _ = sh(&root, r#"rm -rf "$1""#, &[&scratch_s], None);
        e
    };
    let names = sh(&root, gather, &args, None).map_err(|e| cleanup(format!("the work to keep: {e}")))?;
    meta.uncommitted = names.split('\0').filter(|n| !n.is_empty()).map(str::to_string).collect();

    // Packed there with its facts, read back, and put in place.
    let mut entries = vec![META];
    if !meta.unpushed.is_empty() {
        entries.push(BUNDLE);
    }
    if !meta.uncommitted.is_empty() {
        entries.push(PATCH);
    }
    let chat_there = crate::hosts::there(&crate::acp::journal_found(&root, None)).display().to_string();
    let kept_chat = sh(&root, r#"if [ -f "$1" ]; then cp "$1" "$2/$3" && echo kept; fi"#, &[&chat_there, &scratch_s, CHAT], None).map_err(|e| cleanup(format!("the chat: {e}")))?;
    if kept_chat.trim() == "kept" {
        entries.push(CHAT);
        let children = crate::hosts::there(&ideae_core::acp::children_dir(&crate::acp::journal_found(&root, None))).display().to_string();
        let kept = sh(&root, r#"if [ -d "$1" ]; then cp -R "$1" "$2/$3" && echo kept; fi"#, &[&children, &scratch_s, CHAT_CHILDREN], None).map_err(|e| cleanup(format!("the chat's subagents: {e}")))?;
        if kept.trim() == "kept" {
            entries.push(CHAT_CHILDREN);
        }
    }
    // Within the bounds a local archive keeps, links not followed.
    let (file_most, all_most) = (OUT_FILE_MOST.to_string(), OUT_MOST.to_string());
    let keep_out = r#"[ -d "$1" ] || exit 0
find "$1" -type f | LC_ALL=C sort | {
  total=0; kept=
  while IFS= read -r f; do
    size=$(wc -c < "$f" | tr -d ' ') || continue
    [ "$size" -le "$4" ] && [ $((total + size)) -le "$5" ] || continue
    rel=${f#"$1"/}
    mkdir -p "$2/$3/$(dirname "$rel")" && cp "$f" "$2/$3/$rel" && total=$((total + size)) && kept=1
  done
  if [ -n "$kept" ]; then echo kept; fi
}"#;
    for (dir, name) in [(ideae_core::out::OUT, OUT), (ideae_core::out::IN, IN)] {
        let kept = sh(&root, keep_out, &[dir, &scratch_s, name, &file_most, &all_most], None).map_err(|e| cleanup(format!("the task's {dir}: {e}")))?;
        if kept.trim() == "kept" {
            entries.push(name);
        }
    }
    let json = serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?;
    let mut args = vec![scratch_s.as_str(), file_s.as_str()];
    args.extend(entries.iter().copied());
    let pack = r#"set -e; s=$1; d=$2; shift 2
cat > "$s/task.json"
tar czf "$d.tmp" -C "$s" "$@"
tar tzf "$d.tmp" > /dev/null
mv -f "$d.tmp" "$d"; rm -rf "$s"
wc -c < "$d""#;
    let size = sh(&root, pack, &args, Some(&json)).map_err(|e| cleanup(format!("the archive there: {e}")))?;
    let stub = Stub { meta: meta.clone(), there: crate::hosts::join(&host, &file), size: size.trim().parse().unwrap_or(0) };
    let dir_here = dest.parent().ok_or("no folder for the archive")?;
    std::fs::create_dir_all(dir_here).map_err(|e| format!("{}: {e}", dir_here.display()))?;
    let kept = ideae_core::fsx::write_atomic(&dest, &serde_json::to_vec_pretty(&stub).map_err(|e| e.to_string())?);
    if let Err(e) = kept {
        // Nothing here would find it: not left there either.
        let _ = sh(&root, r#"rm -f "$1""#, &[&file_s], None);
        return Err(format!("{}: {e}", dest.display()));
    }
    Ok(meta)
}

/// Deletes an archive: a remote one's there too (not while its host cannot be asked: its stub stays).
pub fn delete(file: &Path) -> Result<(), String> {
    if is_stub(file) {
        let stub = read_stub(file)?;
        let there = crate::hosts::there(&stub.there).display().to_string();
        sh(&stub.there.parent().unwrap_or(&stub.there).to_path_buf(), r#"rm -f "$1""#, &[&there], None)?;
    }
    std::fs::remove_file(file).map_err(|e| e.to_string())
}

/// A relative path as an archive names it: only plain parts, with `/`.
fn archive_name(rel: &Path) -> Option<String> {
    let parts: Option<Vec<String>> = rel.components().map(|c| if let Component::Normal(part) = c { Some(part.to_string_lossy().into_owned()) } else { None }).collect();
    parts.filter(|p| !p.is_empty()).map(|p| p.join("/"))
}

/// A name from an archive as a relative path, refused when it would leave
/// the folder it is put in.
fn safe_rel(name: &str) -> Option<PathBuf> {
    let rel = PathBuf::from(name);
    rel.components().all(|c| matches!(c, Component::Normal(_))).then_some(rel)
}

/// An archive's own file, not a stub's.
fn is_archive_name(name: &str) -> bool {
    name.ends_with(EXT) || name.ends_with(GZ_EXT)
}

/// An archive opened by what it starts with, zstd or gzip, whatever its name.
fn open(file: &Path) -> Result<tar::Archive<Box<dyn std::io::Read>>, String> {
    let mut f = BufReader::new(File::open(file).map_err(|e| format!("{}: {e}", file.display()))?);
    let zstd = std::io::BufRead::fill_buf(&mut f).map_err(|e| format!("{}: {e}", file.display()))?.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]);
    let read: Box<dyn std::io::Read> =
        if zstd { Box::new(zstd::stream::read::Decoder::with_buffer(f).map_err(|e| format!("{}: {e}", file.display()))?) } else { Box::new(flate2::read::GzDecoder::new(f)) };
    Ok(tar::Archive::new(read))
}

/// Every entry of an archive with its size, all of it read (the checksum
/// of its compression is checked at its end).
pub fn entries(file: &Path) -> Result<Vec<(String, u64)>, String> {
    let mut archive = open(file)?;
    let mut found = Vec::new();
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let name = entry.path().map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        let read = std::io::copy(&mut entry, &mut std::io::sink()).map_err(|e| e.to_string())?;
        found.push((name, read));
    }
    let mut rest = archive.into_inner();
    std::io::copy(&mut rest, &mut std::io::sink()).map_err(|e| e.to_string())?;
    Ok(found)
}

/// What an archive says of its task: only its first entry is read.
pub fn read_meta(file: &Path) -> Result<Meta, String> {
    if is_stub(file) {
        return read_stub(file).map(|stub| stub.meta);
    }
    let mut archive = open(file)?;
    let mut entries = archive.entries().map_err(|e| e.to_string())?;
    let mut first = entries.next().ok_or("an empty archive")?.map_err(|e| e.to_string())?;
    if first.path().map_err(|e| e.to_string())?.to_string_lossy() != META {
        return Err("not an archive of a task".into());
    }
    let mut json = String::new();
    first.read_to_string(&mut json).map_err(|e| e.to_string())?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
}

/// The sessions' files of an archive (`sessions/<n>/…`) and its chat
/// (`chat.jsonl`), taken out into `into` as they are named there: for
/// reading them where the agent's own are gone. Their names. Not for the
/// UI thread.
pub fn extract_sessions(file: &Path, into: &Path) -> Result<Vec<String>, String> {
    if is_stub(file) {
        return Err("an archive on another machine".into());
    }
    let mut archive = open(file)?;
    let mut names = Vec::new();
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let name = entry.path().map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        if !(name.starts_with("sessions/") || name == CHAT) {
            continue;
        }
        let Some(rel) = safe_rel(&name) else { continue };
        let to = into.join(rel);
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        names.push(name);
    }
    Ok(names)
}

/// An archive on disk.
#[derive(Clone, Debug)]
pub struct Archived {
    pub file: PathBuf,
    pub size: u64,
    pub meta: std::sync::Arc<Meta>,
    /// Deferred: kept until it comes back, not cleaned up.
    pub deferred: Option<Deferred>,
    /// The user's note on it: written since it was archived, else its own.
    pub memo: String,
}

/// A deferred task: when it was put off, and the day it comes back on,
/// if one was said.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Deferred {
    pub since: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
}

impl Deferred {
    pub fn due(&self, now: u64) -> bool {
        self.until.is_some_and(|until| until <= now)
    }

    /// "deferred till Mon 1 Dec, 09:00", "deferred, no day set".
    pub fn told(&self) -> String {
        match self.until {
            Some(until) => format!("deferred till {}", crate::local_time::day_and_hour(until, crate::state::now())),
            None => "deferred, no day set".into(),
        }
    }
}

/// One at a time: a read, a change and a write of `deferred.json`.
static DEFERRING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The deferred archives, by file name under `root` (`<project>/<key>.tar.zst`).
fn read_deferred(root: &Path) -> std::collections::BTreeMap<String, Deferred> {
    std::fs::read_to_string(root.join(DEFERRED)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn deferred_name(root: &Path, file: &Path) -> Option<String> {
    Some(file.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/"))
}

/// Defers an archive, or with None makes it an archive like the others
/// again, whose age counts from now: the clean-up does not take it at once.
pub fn set_deferred(root: &Path, file: &Path, deferred: Option<Deferred>) -> Result<(), String> {
    let _one = DEFERRING.lock().unwrap_or_else(|e| e.into_inner());
    let name = deferred_name(root, file).ok_or("not an archive of this folder")?;
    let mut all = read_deferred(root);
    match deferred {
        Some(deferred) => {
            all.insert(name, deferred);
        }
        None => {
            if all.remove(&name).is_none() {
                return Ok(());
            }
            let _ = File::options().write(true).open(file).and_then(|f| f.set_modified(std::time::SystemTime::now()));
        }
    }
    write_deferred(root, &all)
}

fn write_deferred(root: &Path, all: &std::collections::BTreeMap<String, Deferred>) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    ideae_core::fsx::write_atomic(&root.join(DEFERRED), serde_json::to_string_pretty(all).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())
}

fn read_memos(root: &Path) -> std::collections::BTreeMap<String, String> {
    std::fs::read_to_string(root.join(MEMOS)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn write_memos(root: &Path, all: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    ideae_core::fsx::write_atomic(&root.join(MEMOS), serde_json::to_string_pretty(all).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())
}

/// The note of an archived task, written over its own; None leaves it its
/// own (an archive just written has the task's).
pub fn set_memo(root: &Path, file: &Path, memo: Option<&str>) -> Result<(), String> {
    let _one = DEFERRING.lock().unwrap_or_else(|e| e.into_inner());
    let name = deferred_name(root, file).ok_or("not an archive of this folder")?;
    let mut all = read_memos(root);
    let changed = match memo {
        Some(memo) => all.insert(name, memo.to_string()).as_deref() != Some(memo),
        None => all.remove(&name).is_some(),
    };
    if !changed {
        return Ok(());
    }
    write_memos(root, &all)
}

/// A project's deferred tasks become archives like the others: it is
/// gone from the list, and they no longer come back.
pub fn undefer_project(root: &Path, project: &Path) {
    let dir = project_dir(root, project);
    for item in list(root).into_iter().filter(|a| a.deferred.is_some() && a.file.starts_with(&dir)) {
        let _ = set_deferred(root, &item.file, None);
    }
}

impl Archived {
    pub fn key(&self) -> String {
        key_of(&self.file)
    }

    /// What a search looks in, by fields; `project`, its name.
    pub fn fields(&self, project: &str) -> crate::found::Fields {
        let m = &self.meta;
        let mut f = crate::found::Fields::new();
        let lead = |text: &str| text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string();
        f.add("title", &*m.title).add("lead", lead(&m.prompt)).add("note lead", lead(&self.memo)).add("project", project).add("branch", &*m.branch).add("archived", date(m.archived));
        f.add("note", &*self.memo);
        if let Some(pr) = &m.pr {
            f.add("PR", format!("PR #{} {} {}", pr.number, pr.state, pr.url));
        }
        for l in &m.links {
            let what = if l.is_ticket() { "ticket" } else { "link" };
            f.add(what, [&l.key, &l.title, &l.url].into_iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" "));
        }
        f.add("prompt", &*m.prompt);
        f.add("agent said", m.said.clone().unwrap_or_default());
        for c in &m.commits {
            f.add("commit", format!("{} {}", c.short(), c.subject));
        }
        f
    }
}

/// Every archive under `root`, newest first.
/// Each with its meta read once: Recent tasks lists them at every opening.
/// Kept by file, size and time written; what is gone from disk leaves it.
pub fn list(root: &Path) -> Vec<Archived> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    type Seen = HashMap<PathBuf, (u64, Option<std::time::SystemTime>, Arc<Meta>)>;
    static READ: Mutex<Option<Seen>> = Mutex::new(None);
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    let before = read.take().unwrap_or_default();
    let mut now: Seen = HashMap::new();
    let mut all = Vec::new();
    for dir in std::fs::read_dir(root).into_iter().flatten().flatten() {
        for entry in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let file = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !(is_archive_name(&name) || name.ends_with(STUB_EXT)) {
                continue;
            }
            let stat = entry.metadata().ok();
            let size = stat.as_ref().map_or(0, |m| m.len());
            let size = if name.ends_with(STUB_EXT) { read_stub(&file).map_or(0, |stub| stub.size) } else { size };
            let written = stat.and_then(|m| m.modified().ok());
            let meta = match before.get(&file) {
                Some((s, w, meta)) if *s == size && *w == written => meta.clone(),
                _ => match read_meta(&file) {
                    Ok(meta) => Arc::new(meta),
                    Err(_) => continue,
                },
            };
            now.insert(file.clone(), (size, written, meta.clone()));
            all.push(Archived { file, size, meta, deferred: None, memo: String::new() });
        }
    }
    *read = Some(now);
    drop(read);
    let deferred = {
        let _one = DEFERRING.lock().unwrap_or_else(|e| e.into_inner());
        let mut deferred = read_deferred(root);
        // What is gone from disk leaves the list.
        let before = deferred.len();
        deferred.retain(|name, _| root.join(name).is_file());
        if deferred.len() != before {
            let _ = write_deferred(root, &deferred);
        }
        deferred
    };
    let memos = {
        let _one = DEFERRING.lock().unwrap_or_else(|e| e.into_inner());
        let mut memos = read_memos(root);
        let before = memos.len();
        memos.retain(|name, _| root.join(name).is_file());
        if memos.len() != before {
            let _ = write_memos(root, &memos);
        }
        memos
    };
    for item in &mut all {
        let name = deferred_name(root, &item.file);
        item.deferred = name.as_ref().and_then(|name| deferred.get(name).copied());
        item.memo = name.and_then(|name| memos.get(&name).cloned()).unwrap_or_else(|| item.meta.memo.clone());
    }
    all.sort_by(|a, b| b.meta.archived.cmp(&a.meta.archived));
    all
}

/// Deletes the archives older than `max_age` seconds (by when they were
/// written), deferred ones not, and what an archive left half-made a day
/// ago. Returns how many archives went.
pub fn clean_up(root: &Path, max_age: u64, now: u64) -> usize {
    let _one = DEFERRING.lock().unwrap_or_else(|e| e.into_inner());
    let deferred = read_deferred(root);
    let kept = |file: &Path| deferred_name(root, file).is_some_and(|name| deferred.contains_key(&name));
    let mut removed = 0;
    let age = |entry: &std::fs::DirEntry| {
        let written = entry.metadata().and_then(|m| m.modified()).ok()?;
        let secs = written.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        Some(now.saturating_sub(secs))
    };
    for dir in std::fs::read_dir(root).into_iter().flatten().flatten() {
        for entry in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(age) = age(&entry) else { continue };
            if name.starts_with('.') && age > 86_400 {
                let path = entry.path();
                let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            } else if !name.starts_with('.') && is_archive_name(&name) && max_age > 0 && age > max_age && !kept(&entry.path()) && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            } else if !name.starts_with('.') && name.ends_with(STUB_EXT) && max_age > 0 && age > max_age && !kept(&entry.path()) && crate::hostfs::reachable(&read_stub(&entry.path()).map(|s| s.there).unwrap_or_default()) && delete(&entry.path()).is_ok() {
                removed += 1;
            }
        }
        let _ = std::fs::remove_dir(dir.path());
    }
    removed
}

// ------------------------------------------------------------ restore

/// A PR as it is when the task is restored.
#[derive(Clone, Debug, PartialEq)]
pub struct PrNow {
    pub state: crate::pr::PrState,
    /// The branch it is of.
    pub head: String,
}

/// Where a restored task starts.
#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    /// A new branch from origin's default one, as new tasks are made.
    Origin,
    /// The open PR's branch, fetched: its work is not in main yet.
    PrBranch(String),
}

/// How the agent goes on.
#[derive(Clone, Debug, PartialEq)]
pub enum Conversation {
    /// The same session, resumed by its id under the same profile.
    Resume { profile: Profile, session: usize, id: String },
    /// A new session, told the story so far.
    Summary { profile: Option<Profile>, why: String },
}

/// What a restore can do, before it is asked to.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub start: Start,
    /// The PR's branch to go on with, when the PR is open.
    pub pr_branch: Option<String>,
    pub commits: usize,
    pub changes: usize,
    pub conversation: Conversation,
}

/// What a restore can do: from origin, unless the PR is still open; the
/// work kept, if any; the conversation resumed when its profile is still
/// there and can resume, and a summary is not what is wanted.
pub fn offer(meta: &Meta, pr: Option<&PrNow>, profiles: &[Profile], fallback: Option<&Profile>, summary: bool) -> Offer {
    use crate::pr::PrState;
    let pr_branch = pr.filter(|pr| matches!(pr.state, PrState::Open | PrState::Draft) && !pr.head.is_empty()).map(|pr| pr.head.clone());
    let start = pr_branch.clone().map_or(Start::Origin, Start::PrBranch);
    let last = meta.sessions.iter().enumerate().rev().find(|(_, s)| s.id.is_some());
    let same = last.and_then(|(n, s)| Some((n, s, profiles.iter().find(|p| p.id == s.profile)?)));
    let conversation = match (same, last) {
        (Some((n, s, profile)), _) if !summary && profile.adapter().resumes() => {
            Conversation::Resume { profile: profile.clone(), session: n, id: s.id.clone().unwrap_or_default() }
        }
        (Some((_, _, profile)), _) => {
            let why = if summary { "Settings say a summary only".to_string() } else { format!("{} cannot resume a session", profile.name) };
            Conversation::Summary { profile: Some(profile.clone()), why }
        }
        (None, Some((_, s))) => Conversation::Summary { profile: fallback.cloned(), why: format!("its agent ({}) is no longer set up", if s.name.is_empty() { &s.profile } else { &s.name }) },
        (None, None) => Conversation::Summary { profile: fallback.cloned(), why: "no session of its agent was kept".into() },
    };
    Offer { start, pr_branch, commits: meta.unpushed.len(), changes: meta.uncommitted.len(), conversation }
}

/// What was asked of a restore.
#[derive(Clone, Debug)]
pub struct Plan {
    pub start: Start,
    /// The new branch, for a start from origin.
    pub branch: String,
    pub commits: bool,
    pub changes: bool,
    /// The profile of each archived session; none, its files stay out.
    pub profiles: Vec<Option<Profile>>,
    pub copy_env: bool,
}

/// How bringing back a piece of work went.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Applied {
    /// There was none.
    #[default]
    None,
    Done,
    /// Not asked for: it stays in the archive.
    Left,
    /// It did not apply; where it is kept instead.
    Failed { why: String, kept: String },
}

#[derive(Clone, Debug, Default)]
pub struct Restored {
    pub path: PathBuf,
    pub branch: String,
    /// The commit it starts from.
    pub base: String,
    pub start_word: String,
    pub commits: Applied,
    pub changes: Applied,
    /// Session files put back for the agent.
    pub placed: usize,
}

impl Restored {
    /// Something of the archive is not in the restored task: the archive
    /// stays when the task is archived again.
    pub fn left_something(&self) -> bool {
        !matches!(self.commits, Applied::None | Applied::Done) || !matches!(self.changes, Applied::None | Applied::Done)
    }
}

/// Makes the restored task's worktree, brings back the work asked for and
/// puts the sessions' files where their agents look for them in it. The
/// archive itself is not changed. Not for the UI thread.
pub fn restore(repo: &Path, archive: &Path, meta: &Meta, plan: &Plan) -> Result<Restored, String> {
    if is_stub(archive) {
        return restore_remote(repo, archive, meta, plan);
    }
    let path = match &plan.start {
        Start::Origin => crate::git::create_task_worktree(repo, &plan.branch, "", plan.copy_env && crate::project_config::resolve(repo).config.task.copy.is_none())?,
        Start::PrBranch(branch) => crate::git::remote_branch_worktree(repo, branch, plan.copy_env && crate::project_config::resolve(repo).config.task.copy.is_none())?,
    };
    // Whatever goes wrong from here takes the worktree and its branch with it:
    // left, they would come back as a plain task.
    let filled = (|| -> Result<Restored, String> {
        if let Some(copy) = crate::project_config::resolve(repo).config.task.copy {
            crate::project_config::copy_ignored(repo, &path, &copy);
        }
        crate::project_config::clone_folders(repo, &[&path]);
        let branch = match &plan.start {
            Start::Origin => plan.branch.clone(),
            Start::PrBranch(branch) => branch.clone(),
        };
        let start_word = match &plan.start {
            Start::Origin => crate::git::base_ref(&path).unwrap_or_else(|| "the main branch".into()),
            Start::PrBranch(branch) => format!("the PR's branch {branch}"),
        };
        let base = git(&path, &["rev-parse", "HEAD"]).map(|h| h.trim().to_string()).unwrap_or_default();
        let mut restored = Restored { path: path.clone(), branch, base, start_word, ..Default::default() };
        let git_path = |name: &str| -> PathBuf {
            git(&path, &["rev-parse", "--path-format=absolute", "--git-path", name]).map(|p| PathBuf::from(p.trim())).unwrap_or_else(|_| path.join(name))
        };

        // One pass through the archive: the work to a place of the worktree's
        // own git folder, the sessions where their agents look.
        let bundle = git_path("ideae-unpushed.bundle");
        let patch = git_path("ideae-uncommitted.patch");
        let bases: Vec<Option<PathBuf>> = plan.profiles.iter().map(|p| p.as_ref().and_then(|p| p.adapter().session_base(p, &path))).collect();
        let mut archive_file = open(archive)?;
        for entry in archive_file.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            let name = entry.path().map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
            let target = match name.as_str() {
                BUNDLE if plan.commits => Some(bundle.clone()),
                PATCH if plan.changes => Some(patch.clone()),
                CHAT => Some(crate::acp::journal_path(&path)),
                _ if name.starts_with("chat-children/") => {
                    name.strip_prefix("chat-children/").and_then(safe_rel).map(|rel| ideae_core::acp::children_dir(&crate::acp::journal_path(&path)).join(rel))
                }
                _ if name.starts_with("out/") => {
                    ideae_core::out::ensure_excluded(&path);
                    name.strip_prefix("out/").and_then(safe_rel).map(|rel| path.join(ideae_core::out::OUT).join(rel))
                }
                _ if name.starts_with("in/") => {
                    ideae_core::out::ensure_excluded(&path);
                    name.strip_prefix("in/").and_then(safe_rel).map(|rel| path.join(ideae_core::out::IN).join(rel))
                }
                // A chat's files, back in its folder.
                _ if meta.chat && name.starts_with("files/") => name.strip_prefix("files/").and_then(safe_rel).map(|rel| path.join(rel)).filter(|t| !t.exists()),
                _ => name.strip_prefix("sessions/").and_then(|rest| {
                    let (n, rel) = rest.split_once('/')?;
                    let base = bases.get(n.parse::<usize>().ok()?)?.as_ref()?;
                    Some(base.join(safe_rel(rel)?)).filter(|t| !t.exists())
                }),
            };
            let Some(target) = target else { continue };
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            let mut out = File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| format!("{}: {e}", target.display()))?;
            out.flush().map_err(|e| e.to_string())?;
            // As old as it was: a result of before is not taken for one its agent just made (task/kept.rs).
            if let Ok(at) = entry.header().mtime() {
                let _ = out.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at));
            }
            if name.starts_with("sessions/") {
                restored.placed += 1;
            }
        }

        let (commits, changes) = bring_back(&path, meta, plan, &key_of(archive), &bundle.to_string_lossy(), &patch.to_string_lossy(), &|file| {
            let _ = std::fs::remove_file(file);
        });
        (restored.commits, restored.changes) = (commits, changes);
        Ok(restored)
    })();
    if filled.is_err() {
        let branch = match &plan.start {
            Start::Origin => plan.branch.as_str(),
            Start::PrBranch(branch) => branch.as_str(),
        };
        let _ = crate::git::remove_task_worktree(repo, &path, branch, false);
    }
    filled
}

/// A remote task back on its host, from its archive there: its worktree
/// made there (beside the repository, named as a local task's folder), the
/// work taken out of the archive there and brought in as here, its chat's
/// conversation put back. A terminal agent's is where it was.
fn restore_remote(repo: &Path, archive: &Path, meta: &Meta, plan: &Plan) -> Result<Restored, String> {
    let stub = read_stub(archive)?;
    let (host, repo_there) = crate::hosts::split(repo).ok_or("not a remote project")?;
    let branch = match &plan.start {
        Start::Origin => plan.branch.clone(),
        Start::PrBranch(branch) => branch.clone(),
    };
    let dir = PathBuf::from(format!("{}.worktrees", repo_there.display())).join(branch.replace('/', "-"));
    let dir_s = dir.display().to_string();
    let made = match &plan.start {
        Start::Origin => sh(repo, r#"{ git fetch -q origin 2>/dev/null || true; }; git worktree add -q -b "$1" "$2" "$(git symbolic-ref -q --short refs/remotes/origin/HEAD || echo HEAD)""#, &[&branch, &dir_s], None),
        Start::PrBranch(_) => sh(repo, r#"git fetch -q origin "$1" && git worktree add -q -B "$1" "$2" "origin/$1""#, &[&branch, &dir_s], None),
    };
    made.map_err(|e| format!("its worktree there: {e}"))?;
    let path = crate::hosts::join(&host, &dir);
    // Its .env files, as a new task's. A remote project's .ideae.toml is not read yet: no [task] copy.
    if plan.copy_env {
        crate::git::copy_env_files(repo, &path);
    }
    let filled = (|| -> Result<Restored, String> {
        let start_word = match &plan.start {
            Start::Origin => crate::git::base_ref(&path).unwrap_or_else(|| "the main branch".into()),
            Start::PrBranch(branch) => format!("the PR's branch {branch}"),
        };
        let base = git(&path, &["rev-parse", "HEAD"]).map(|h| h.trim().to_string()).unwrap_or_default();
        let mut restored = Restored { path: path.clone(), branch: branch.clone(), base, start_word, ..Default::default() };
        let git_path = |name: &str| git(&path, &["rev-parse", "--path-format=absolute", "--git-path", name]).map(|p| p.trim().to_string());
        let (bundle, patch) = (git_path("ideae-unpushed.bundle")?, git_path("ideae-uncommitted.patch")?);
        let there = crate::hosts::there(&stub.there).display().to_string();
        let take = r#"tar xzf "$1" -O "$2" > "$3""#;
        if plan.commits && !meta.unpushed.is_empty() {
            sh(&path, take, &[&there, BUNDLE, &bundle], None).map_err(|e| format!("the unpushed commits from the archive there: {e}"))?;
        }
        if plan.changes && !meta.uncommitted.is_empty() {
            sh(&path, take, &[&there, PATCH, &patch], None).map_err(|e| format!("the uncommitted changes from the archive there: {e}"))?;
        }
        // Its chat, if the archive has one: where the new worktree's agent finds it.
        let chat = crate::hosts::there(&crate::acp::journal_path(&path)).display().to_string();
        let _ = sh(&path, r#"tar tzf "$1" "$2" >/dev/null 2>&1 || exit 0; mkdir -p "$(dirname "$3")"; tar xzf "$1" -O "$2" > "$3""#, &[&there, CHAT, &chat], None);
        let children = crate::hosts::there(&ideae_core::acp::children_dir(&crate::acp::journal_path(&path))).display().to_string();
        let _ = sh(&path, r#"tar tzf "$1" "$2" >/dev/null 2>&1 || exit 0; mkdir -p "$3"; tar xzf "$1" -C "$3" --strip-components=1 "$2""#, &[&there, CHAT_CHILDREN, &children], None);
        // Its results and what it was given, into `.ideae/out/` and `.ideae/in/` (kept out of git there by its agent's tools).
        for name in [OUT, IN] {
            let _ = sh(&path, r#"tar tzf "$1" "$2" >/dev/null 2>&1 || exit 0; mkdir -p .ideae; tar xzf "$1" -C .ideae "$2""#, &[&there, name], None);
        }
        let (commits, changes) = bring_back(&path, meta, plan, &key_of(archive), &bundle, &patch, &|file| {
            let _ = sh(&path, r#"rm -f "$1""#, &[file], None);
        });
        (restored.commits, restored.changes) = (commits, changes);
        Ok(restored)
    })();
    if filled.is_err() {
        let _ = crate::git::remove_task_worktree(repo, &path, &branch, false);
    }
    filled
}

/// The archived work brought into the restored worktree at `path`, from
/// the bundle and patch put at `bundle` and `patch` (paths as its git
/// names them; `remove` takes them away once applied).
fn bring_back(path: &Path, meta: &Meta, plan: &Plan, archive_key: &str, bundle: &str, patch: &str, remove: &dyn Fn(&str)) -> (Applied, Applied) {
    let commits = match (meta.unpushed.is_empty(), plan.commits) {
        (true, _) => Applied::None,
        (false, false) => Applied::Left,
        (false, true) => {
            let keep = format!("refs/ideae/restored/{archive_key}");
            let bundle_s = bundle.to_string();
            let fetched = git(path, &["fetch", "-q", &bundle_s, &format!("HEAD:{keep}")]);
            let picked = fetched.and_then(|_| {
                let mut args = vec!["cherry-pick".to_string(), "--allow-empty".into()];
                args.extend(meta.unpushed.iter().rev().map(|c| c.sha.clone()));
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                git(path, &args).inspect_err(|_| {
                    let _ = git(path, &["cherry-pick", "--abort"]);
                })
            });
            match picked {
                Ok(_) => {
                    let _ = git(path, &["update-ref", "-d", &keep]);
                    remove(bundle);
                    Applied::Done
                }
                Err(why) => {
                    let kept = if git(path, &["rev-parse", "--verify", "-q", &keep]).is_ok() { keep } else { bundle_s };
                    Applied::Failed { why: first_line(&why), kept }
                }
            }
        }
    };
    let changes = match (meta.uncommitted.is_empty(), plan.changes) {
        (true, _) => Applied::None,
        (false, false) => Applied::Left,
        (false, true) => {
            let patch_s = patch.to_string();
            let applied = git(path, &["apply", "--check", "--binary", &patch_s]).and_then(|_| git(path, &["apply", "--binary", &patch_s]));
            match applied {
                Ok(_) => {
                    remove(patch);
                    Applied::Done
                }
                Err(why) => Applied::Failed { why: first_line(&why), kept: patch_s },
            }
        }
    };
    (commits, changes)
}

fn first_line(text: &str) -> String {
    text.lines().find(|l| !l.trim().is_empty()).unwrap_or("it did not apply").trim().to_string()
}

/// What the agent of a restored task is told first: when it was archived,
/// what became of its PR, that the code moved on, what it had done, and
/// what came back. What the user wants comes next.
pub fn note(meta: &Meta, pr: Option<&PrNow>, restored: &Restored) -> String {
    use crate::pr::PrState;
    let mut text = format!(
        "This task was archived on {} and has just been restored, in a new worktree at {} on the branch {}, made from {}. The worktree you worked in before ({}) is gone.",
        date(meta.archived),
        restored.path.display(),
        restored.branch,
        restored.start_word,
        meta.worktree.display()
    );
    let state = pr.map(|p| p.state).or_else(|| meta.pr.as_ref().and_then(|p| PrState::from_word(&p.state)));
    match (&meta.pr, state) {
        (Some(p), Some(PrState::Merged)) => text.push_str(&format!("\nIts work went to PR #{} ({}), which is merged.", p.number, p.url)),
        (Some(p), Some(PrState::Open | PrState::Draft)) => text.push_str(&format!("\nIts work went to PR #{} ({}), which is still open.", p.number, p.url)),
        (Some(p), Some(PrState::Closed)) => text.push_str(&format!("\nIts work went to PR #{} ({}), which was closed without being merged.", p.number, p.url)),
        (Some(p), None) => text.push_str(&format!("\nIts work went to PR #{} ({}).", p.number, p.url)),
        (None, _) => text.push_str("\nIts work had no pull request."),
    }
    text.push_str("\nThe main branch has moved on since then: re-check the current code before relying on what you remember of it.");
    if !meta.commits.is_empty() {
        text.push_str("\nYour commits then:");
        for c in meta.commits.iter().take(10) {
            text.push_str(&format!("\n- {} {}", c.short(), c.subject));
        }
        if meta.commits.len() > 10 {
            text.push_str(&format!("\n- and {} more", meta.commits.len() - 10));
        }
    }
    let n = meta.unpushed.len();
    let commits = format!("The {n} commit{} that {} on no remote", if n == 1 { "" } else { "s" }, if n == 1 { "was" } else { "were" });
    match &restored.commits {
        Applied::None => {}
        Applied::Done => text.push_str(&format!("\n{commits} {} been applied again on this branch.", if n == 1 { "has" } else { "have" })),
        Applied::Left => text.push_str(&format!("\n{commits} {} not brought back.", if n == 1 { "was" } else { "were" })),
        Applied::Failed { why, kept } => text.push_str(&format!("\n{commits} did not apply cleanly here ({why}); they are kept at {kept}: cherry-pick them if they are still wanted.")),
    }
    match &restored.changes {
        Applied::None => {}
        Applied::Done => text.push_str("\nThe changes that were not committed then are back, not committed."),
        Applied::Left => text.push_str("\nThe changes that were not committed then were not brought back."),
        Applied::Failed { why, kept } => text.push_str(&format!("\nThe changes that were not committed then did not apply cleanly ({why}); the patch is at {kept}.")),
    }
    text.push_str("\nWhat I want next comes in my next message; until then, only say in a line that you are ready.");
    text
}

/// For an agent that starts afresh: the task, what was said last, the
/// review notes left, then the note.
pub fn summary(meta: &Meta, pr: Option<&PrNow>, restored: &Restored) -> String {
    let mut text = format!("You are taking up a task an agent worked on before it was archived; its conversation is not available to you.\n\nThe task: {}\n", meta.title);
    if !meta.prompt.trim().is_empty() && meta.prompt.trim() != meta.title.trim() {
        text.push_str(&format!("\nAs it was given:\n<task>\n{}\n</task>\n", meta.prompt.trim()));
    }
    if let Some(said) = meta.said.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        text.push_str(&format!("\nWhat the agent said last:\n<previous>\n{said}\n</previous>\n"));
    }
    if !meta.review.is_empty() {
        text.push_str("\nReview comments that were not sent to it:\n");
        for note in &meta.review {
            text.push_str(&format!("- {}: {}\n", note.location, note.text.trim()));
        }
    }
    text.push('\n');
    text.push_str(&note(meta, pr, restored).replace("Your commits then:", "Its commits then:"));
    text
}

#[cfg(test)]
mod tests;

