//! Patches of the working tree and of commits, hunks staged, applied, taken back; a file discarded and restored.

use super::*;

pub const DIFF_ARGS: &[&str] = &[
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--find-renames",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    // Whatever the user's own git is set to show: the patch is parsed, and
    // its changes are applied back one at a time.
    "--unified=3",
    "--submodule=short",
];

pub(super) const IGNORE_WHITESPACE_ARGS: [&str; 2] = ["--ignore-all-space", "--ignore-blank-lines"];

/// Diffs to look at leave out changes of whitespace and blank lines
/// (Settings, the diffs' "Ignore whitespace").
pub fn ignore_whitespace() -> bool {
    #[cfg(test)]
    return IGNORE_WHITESPACE.get();
    #[cfg(not(test))]
    crate::state::with_settings(|s| s.diff_ignore_whitespace)
}

#[cfg(test)]
thread_local! {
    pub(super) static IGNORE_WHITESPACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `DIFF_ARGS`, and what leaves whitespace out when it is.
pub(super) fn diff_args() -> Vec<&'static str> {
    let mut args = DIFF_ARGS.to_vec();
    if ignore_whitespace() {
        args.extend(IGNORE_WHITESPACE_ARGS);
    }
    args
}

/// One file's patch with all of the file around its changes, for the diff
/// of `revs` (one: against the worktree; two: between them): the lines a
/// diff folds are there to open. `paths`: a renamed file's both.
/// Too large when one side is larger than `WHOLE_FILE_BYTES`; a new file git does not know yet, all of it as added.
pub fn whole_file_patch(root: &Path, revs: &[&str], paths: &[&str]) -> Option<Whole> {
    let (before, now) = (*paths.first()?, *paths.last()?);
    let (from, to) = (*revs.first()?, revs.get(1).copied());
    let size = |rev: &str, path: &str| git(root, &["cat-file", "-s", &format!("{rev}:{path}")]).and_then(|size| size.trim().parse::<u64>().ok());
    let here = match to {
        Some(to) => size(to, now).unwrap_or(0),
        None => crate::hostfs::stat(&root.join(now)).map_or(0, |stat| stat.len),
    };
    let there = size(from, before);
    if here.max(there.unwrap_or(0)) > WHOLE_FILE_BYTES {
        return Some(Whole::TooLarge(here.max(there.unwrap_or(0))));
    }
    // Not at `from`, against the worktree: perhaps not known to git at all.
    let untracked = to.is_none() && there.is_none() && git(root, &["--literal-pathspecs", "ls-files", "--", now])?.trim().is_empty();
    if untracked {
        let mut patch = String::new();
        new_file_patch(root, now, true, &mut patch);
        return Some(Whole::Patch(patch));
    }
    let mut args = vec!["--literal-pathspecs", "diff"];
    args.extend_from_slice(revs);
    args.extend(diff_args());
    // After the usual three: the last one counts.
    args.push("--unified=100000000");
    args.push("--");
    args.extend_from_slice(paths);
    git(root, &args).map(Whole::Patch)
}

/// The same for a commit's diff against its first parent: what the file was
/// on both sides of it, not the worktree.
pub fn whole_commit_file_patch(root: &Path, hash: &str, paths: &[&str]) -> Option<Whole> {
    let (before, now) = (*paths.first()?, *paths.last()?);
    let size = |spec: String| git(root, &["cat-file", "-s", &spec]).and_then(|size| size.trim().parse::<u64>().ok()).unwrap_or(0);
    let larger = size(format!("{hash}^:{before}")).max(size(format!("{hash}:{now}")));
    if larger > WHOLE_FILE_BYTES {
        return Some(Whole::TooLarge(larger));
    }
    // A commit of no parent: against the empty tree.
    let parent = git(root, &["rev-parse", "--verify", "-q", &format!("{hash}^")]).map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).unwrap_or_else(|| EMPTY_TREE.to_string());
    let mut args = vec!["--literal-pathspecs", "diff", parent.as_str(), hash];
    args.extend(diff_args());
    args.push("--unified=100000000");
    args.push("--");
    args.extend_from_slice(paths);
    git(root, &args).map(Whole::Patch)
}

/// The most of a file, on either side of its diff, Changes opens whole: past it (a generated file, a lock file, a
/// bundle), a few lines more would read and draw all of it.
pub const WHOLE_FILE_BYTES: u64 = 1024 * 1024;

/// What `whole_file_patch` read.
pub enum Whole {
    Patch(String),
    /// Too large to open whole: its bytes, the larger side's.
    TooLarge(u64),
}

/// Uncommitted changes against HEAD, untracked files included, as one patch.
pub fn working_patch(root: &Path) -> String {
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
    let untracked: Vec<&str> = untracked.split('\0').filter(|f| !f.is_empty()).collect();
    tracked_patch(root, "HEAD", false) + &new_files_patch(root, &untracked)
}

/// The tracked files of the worktree against `rev`.
pub(super) fn tracked_patch(root: &Path, rev: &str, light: bool) -> String {
    let mut args = light_args(light, &["diff", rev]);
    args.extend(diff_args());
    without_huge_files(git(root, &args).unwrap_or_default())
}

/// The most untracked files a patch shows, the largest of them shown in
/// full, and the most of their text in all: an agent leaves logs, bundles
/// and data files behind, and the patch is read again on every change.
pub(super) const NEW_FILES: usize = 200;
pub(super) const NEW_FILE_BYTES: u64 = 512 * 1024;
pub(super) const NEW_FILES_BYTES: usize = 4 * 1024 * 1024;

/// Untracked files as the patch `git diff` would give were they added,
/// made here: asking git costs a process a file, on every refresh.
pub(super) fn new_files_patch(root: &Path, untracked: &[&str]) -> String {
    let mut patch = String::new();
    for file in untracked.iter().take(NEW_FILES) {
        new_file_patch(root, file, patch.len() < NEW_FILES_BYTES, &mut patch);
    }
    patch
}

pub(super) fn new_file_patch(root: &Path, file: &str, in_full: bool, patch: &mut String) {
    use std::fmt::Write as _;
    let path = root.join(file);
    // Where the task's machine is (crate::hostfs).
    let Ok(meta) = crate::hostfs::stat(&path) else { return };
    let executable = meta.executable;
    let (mode, text) = if meta.link {
        ("120000", std::fs::read_link(&path).ok().map(|to| to.to_string_lossy().into_owned()))
    } else if !meta.file {
        return;
    } else {
        // Too large, or not text (as git tells: a NUL early on): named, not shown.
        let text = (in_full && meta.len <= NEW_FILE_BYTES)
            .then(|| crate::hostfs::read(&path).ok())
            .flatten()
            .filter(|bytes| !bytes[..bytes.len().min(8000)].contains(&0))
            .and_then(|bytes| String::from_utf8(bytes).ok());
        (if executable { "100755" } else { "100644" }, text)
    };
    let _ = write!(patch, "diff --git a/{file} b/{file}\nnew file mode {mode}\n");
    match text {
        None => {
            let _ = writeln!(patch, "Binary files /dev/null and b/{file} differ");
        }
        Some(text) if text.is_empty() => {}
        Some(text) => {
            let lines = text.split_inclusive('\n').count();
            let range = if lines == 1 { "+1".to_string() } else { format!("+1,{lines}") };
            let _ = write!(patch, "--- /dev/null\n+++ b/{file}\n@@ -0,0 {range} @@\n");
            for line in text.split_inclusive('\n') {
                patch.push('+');
                patch.push_str(line);
            }
            if !text.ends_with('\n') {
                patch.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
}

/// One change of a patch, on its own: a run of lines added and removed,
/// enough to take back or to stage without the rest of its file, or of
/// its hunk, where git puts changes a few lines apart together.
#[derive(Clone, Debug, PartialEq)]
pub struct Hunk {
    pub path: String,
    /// The last line it changes: on the new side, or on the old one
    /// (`modified` false) when it only removes.
    pub line: u32,
    pub modified: bool,
    /// Its lines, added and removed: what it is, wherever in the file the
    /// other changes have moved it.
    pub changes: String,
    /// The hunk it is in, kept once for all its changes, and which of the
    /// hunk's lines are this one: its patches are made when asked for. Made
    /// for each change ahead, they were the hunk again for every change in it.
    source: std::sync::Arc<HunkSource>,
    lines: std::ops::Range<usize>,
}

#[derive(Debug, PartialEq)]
pub(super) struct HunkSource {
    /// The file's header.
    header: String,
    /// The first line on the old side and on the new.
    old: u32,
    new: u32,
    lines: Vec<String>,
}

impl Hunk {
    /// The file's header and this change as `git apply -R` takes it from
    /// the file as it is now: the other changes of its hunk are there.
    pub fn patch(&self) -> String {
        self.alone(true)
    }

    /// The same for `git apply` to the file as it was: they are not.
    pub fn stage(&self) -> String {
        self.alone(false)
    }

    /// With `as_it_is` the lines the other changes added are around this
    /// one, and those they removed are not; without, the reverse.
    fn alone(&self, as_it_is: bool) -> String {
        let HunkSource { header, old, new, lines } = &*self.source;
        let (mut body, mut olds, mut news, mut kept) = (String::new(), 0, 0, true);
        for (i, line) in lines.iter().enumerate() {
            let (sign, rest) = line.split_at(1.min(line.len()));
            let here = self.lines.contains(&i);
            let stays = if as_it_is { "+" } else { "-" };
            kept = match sign {
                "\\" => kept,
                "+" | "-" if !here => sign == stays,
                _ => true,
            };
            if !kept {
                continue;
            }
            let sign = if here || !line.starts_with(['+', '-']) { sign } else { " " };
            olds += u32::from(sign == " " || sign == "-");
            news += u32::from(sign == " " || sign == "+");
            body.push_str(sign);
            body.push_str(rest);
        }
        format!("{header}@@ -{old},{olds} +{new},{news} @@\n{body}")
    }
}

/// A one-hunk patch whose context lines differ from `text` in whitespace
/// only, with those lines as `text` has them: `text` is its new side when
/// `new_side` (to apply in reverse), else its old one. None when the lines
/// are not there.
pub(super) fn as_written(patch: &str, text: &str, new_side: bool) -> Option<String> {
    let at = patch.find("\n@@ ").map(|at| at + 1).or_else(|| patch.starts_with("@@ ").then_some(0))?;
    let (header, hunk) = patch.split_at(at);
    let (range, body) = hunk.split_once('\n')?;
    let side = range.split_whitespace().find(|part| part.starts_with(if new_side { '+' } else { '-' }))?;
    let first: usize = side[1..].split(',').next()?.parse().ok()?;
    let own = if new_side { '+' } else { '-' };
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let squeeze = |line: &str| line.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let mut cursor = first.max(1) - 1;
    let mut out = format!("{header}{range}\n");
    for line in body.split_inclusive('\n') {
        let sign = line.chars().next().unwrap_or(' ');
        if sign == ' ' || sign == own {
            let written = lines.get(cursor)?;
            if squeeze(written) != squeeze(&line[1..]) {
                return None;
            }
            out.push(sign);
            out.push_str(written);
            if !written.ends_with('\n') {
                out.push('\n');
            }
            cursor += 1;
        } else {
            out.push_str(line);
        }
    }
    Some(out)
}

/// The changes of a patch `git diff` made. Not those of files that are new
/// or gone: there the file is the change.
pub fn hunks(patch: &str) -> Vec<Hunk> {
    let mut found = Vec::new();
    let (mut header, mut path, mut whole_file) = (String::new(), String::new(), false);
    // (first old line, first new line, lines)
    let mut open: Option<(u32, u32, Vec<&str>)> = None;
    let mut close = |open: &mut Option<(u32, u32, Vec<&str>)>, header: &str, path: &str, whole_file: bool| {
        let Some((old, new, lines)) = open.take() else { return };
        // Nor what was not UTF-8 and is shown with U+FFFD: it would not apply.
        if whole_file || path.is_empty() || lines.iter().any(|line| line.contains('\u{FFFD}')) {
            return;
        }
        let changed = |line: &str| line.starts_with(['+', '-']);
        let mut source = None;
        let mut at = 0;
        while at < lines.len() {
            if !changed(lines[at]) {
                at += 1;
                continue;
            }
            let end = (at..lines.len()).find(|&i| !changed(lines[i]) && !lines[i].starts_with('\\')).unwrap_or(lines.len());
            let (mut old_line, mut new_line, mut last) = (old, new, None);
            for (i, line) in lines.iter().enumerate().take(end) {
                let here = i >= at;
                match line.as_bytes().first() {
                    Some(b'+') => {
                        if here {
                            last = Some((new_line, true));
                        }
                        new_line += 1;
                    }
                    Some(b'-') => {
                        // A line added after it speaks for the change.
                        if here && !last.is_some_and(|(_, modified)| modified) {
                            last = Some((old_line, false));
                        }
                        old_line += 1;
                    }
                    Some(b' ') => {
                        old_line += 1;
                        new_line += 1;
                    }
                    _ => {}
                }
            }
            if let Some((line, modified)) = last {
                let source = source.get_or_insert_with(|| std::sync::Arc::new(HunkSource { header: header.to_string(), old, new, lines: lines.iter().map(|line| line.to_string()).collect() }));
                found.push(Hunk { path: path.to_string(), line, modified, changes: lines[at..end].concat(), source: source.clone(), lines: at..end });
            }
            at = end;
        }
    };
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            close(&mut open, &header, &path, whole_file);
            (header, path, whole_file) = (line.to_string(), String::new(), false);
        } else if let Some(at) = line.strip_prefix("@@ -") {
            close(&mut open, &header, &path, whole_file);
            // "12,3 +14,5 @@ fn name"
            let start = |side: &str| side.split(',').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
            let mut sides = at.split(' ');
            let (old, new) = (start(sides.next().unwrap_or_default()), start(sides.next().unwrap_or_default().trim_start_matches('+')));
            open = Some((old, new, Vec::new()));
        } else if let Some((_, _, lines)) = open.as_mut() {
            lines.push(line);
        } else {
            // A submodule's commit is no line to take back either.
            let submodule = line.strip_prefix("index ").is_some_and(|index| index.trim_end().ends_with(" 160000"));
            if line.starts_with("--- /dev/null") || line.starts_with("+++ /dev/null") || line.starts_with("Binary files") || submodule {
                whole_file = true;
            }
            if let Some(name) = line.strip_prefix("+++ b/") {
                path = name.trim_end().to_string();
                // The header a change is applied with is of the file as it is
                // named now, and of nothing else: with the one git gave, taking
                // one line back would also take back a rename or a mode.
                header = format!("diff --git a/{path} b/{path}\n--- a/{name}+++ b/{name}");
            } else {
                header.push_str(line);
            }
        }
    }
    close(&mut open, &header, &path, whole_file);
    found
}

/// Stages one change of a file, or takes it out of the index again. The
/// change is looked up in what the index has now, so that others of its
/// file staged before it are no obstacle.
pub fn stage_change(root: &Path, change: &Hunk, stage: bool) -> Result<String, String> {
    // The whole of what is staged, not the file's alone: a renamed file
    // would be a new one there, with no change to take out.
    let mut args = if stage { vec!["diff"] } else { vec!["diff", "--cached"] };
    args.extend(diff_args());
    if stage {
        args.extend(["--", change.path.as_str()]);
    }
    let now = hunks(&git(root, &args).unwrap_or_default())
        .into_iter()
        .find(|hunk| hunk.path == change.path && hunk.changes == change.changes)
        .ok_or("the change is no longer there")?;
    if stage { apply_hunk(root, &now.stage(), false, true) } else { apply_hunk(root, &now.patch(), true, true) }
}

/// Applies one hunk: to the worktree (`reverse` takes the change back),
/// or with `cached` to the index (stages it).
pub fn apply_hunk(root: &Path, patch: &str, reverse: bool, cached: bool) -> Result<String, String> {
    let mut args = vec!["apply", "--whitespace=nowarn"];
    // Shown without whitespace, a change has its context lines as the new
    // side has them: they are made what the side it applies to has.
    let exact;
    let patch = if ignore_whitespace() {
        let path = patch.lines().find_map(|l| l.strip_prefix("+++ b/").or_else(|| l.strip_prefix("--- a/"))).unwrap_or_default().trim_end_matches('\t');
        let text = if cached { git(root, &["show", &format!(":{path}")]) } else { std::fs::read_to_string(root.join(path)).ok() };
        exact = text.and_then(|text| as_written(patch, &text, reverse)).ok_or("the change no longer applies")?;
        exact.as_str()
    } else {
        patch
    };
    if reverse {
        args.push("-R");
    }
    if cached {
        args.push("--cached");
    }
    args.push("-");
    let done = Git::new(root, &args).input(patch.as_bytes()).out().map_err(run::failed)?;
    if done.success() {
        Ok(String::new())
    } else {
        Err(done.stderr.lines().next().unwrap_or("the change no longer applies").to_string())
    }
}

/// First line of each file's first hunk on the new side, keyed by path.
pub fn first_changed_lines(patch: &str) -> std::collections::HashMap<String, u32> {
    let mut lines = std::collections::HashMap::new();
    let mut current: Option<String> = None;
    for line in patch.lines() {
        if let Some(path) = line.strip_prefix("+++ ") {
            // Git ends a name that has a space in it with a tab.
            current = path.strip_prefix("b/").map(|path| path.trim_end_matches('\t').to_string());
        } else if line.starts_with("@@ ") {
            if let Some(path) = current.take() {
                let start = line
                    .split_whitespace()
                    .find_map(|part| part.strip_prefix('+'))
                    .and_then(|range| range.split(',').next())
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(1);
                lines.insert(path, start);
            }
        }
    }
    lines
}

/// What the system leaves in folders for itself (Finder's, Explorer's,
/// Dolphin's): not shown among a task's files unless committed. The Changes
/// panel still lists one not ignored, as what a commit of all would take.
pub fn is_junk(path: &str) -> bool {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
    matches!(name, ".DS_Store" | ".localized" | ".Spotlight-V100" | ".Trashes" | ".fseventsd" | "Thumbs.db" | "ehthumbs.db" | "desktop.ini" | "Desktop.ini" | "$RECYCLE.BIN" | ".directory")
        || name.starts_with("._")
}

/// Tracked and untracked-but-not-ignored files, relative to `root`.
#[cfg(all(test, unix))]
pub fn files(root: &Path) -> Vec<String> {
    let out = git(root, &["ls-files", "--cached", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
    let mut files: Vec<String> = out.split('\0').filter(|f| !f.is_empty()).map(str::to_string).collect();
    files.sort();
    files.dedup();
    files
}

/// The name `path` had in HEAD, where git tells it as renamed and nothing is on disk under that name.
fn name_before(root: &Path, path: &str) -> Option<String> {
    let renamed = git(root, &["diff", "HEAD", "--name-status", "-z", "--find-renames", "--diff-filter=R"])?;
    let mut fields = renamed.split('\0');
    while let (Some(_), Some(from), Some(to)) = (fields.next(), fields.next(), fields.next()) {
        if to == path {
            return (!root.join(from).exists()).then(|| from.to_string());
        }
    }
    None
}

/// Throws away every change to `path`: back to HEAD, staged or not; a file
/// HEAD does not have is deleted.
pub fn discard(root: &Path, path: &str) -> Result<String, String> {
    let in_head = git_said(root, &["cat-file", "-e", &format!("HEAD:{path}")]).is_ok();
    if in_head {
        git_said(root, &["restore", "--source=HEAD", "--staged", "--worktree", "--", path])
    } else {
        // Renamed: what HEAD has is under the name before.
        if let Some(before) = name_before(root, path) {
            git_said(root, &["--literal-pathspecs", "restore", "--source=HEAD", "--staged", "--worktree", "--", &before])?;
        }
        let _ = git_said(root, &["rm", "--cached", "-f", "-q", "--ignore-unmatch", "--", path]);
        std::fs::remove_file(root.join(path)).map_err(|e| e.to_string())?;
        Ok(format!("deleted {path}"))
    }
}

/// A file as it was in the worktree and the index, to put back after a
/// discard. The index holds a blob that is in the object store already.
#[derive(Clone, Debug)]
pub struct FileSnapshot {
    pub path: String,
    worktree: Option<Vec<u8>>,
    /// "mode,sha" of its index entry.
    index: Option<String>,
    /// The name it was renamed from, which a discard brings back.
    before: Option<Box<FileSnapshot>>,
}

pub fn snapshot(root: &Path, path: &str) -> FileSnapshot {
    let before = name_before(root, path).map(|before| Box::new(snapshot_one(root, &before)));
    FileSnapshot { before, ..snapshot_one(root, path) }
}

fn snapshot_one(root: &Path, path: &str) -> FileSnapshot {
    let index = git(root, &["ls-files", "-s", "--", path]).and_then(|out| {
        let mut f = out.lines().next()?.split_whitespace();
        Some(format!("{},{}", f.next()?, f.next()?))
    });
    FileSnapshot { path: path.to_string(), worktree: std::fs::read(root.join(path)).ok(), index, before: None }
}

pub fn restore(root: &Path, snap: &FileSnapshot) -> Result<String, String> {
    if let Some(before) = &snap.before {
        restore(root, before)?;
    }
    let path = &snap.path;
    match &snap.index {
        Some(entry) => git_said(root, &["update-index", "--add", "--cacheinfo", &format!("{entry},{path}")])?,
        None => git_said(root, &["rm", "--cached", "-f", "-q", "--ignore-unmatch", "--", path])?,
    };
    let file = root.join(path);
    match &snap.worktree {
        Some(bytes) => {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
        }
        None if file.exists() => std::fs::remove_file(&file).map_err(|e| e.to_string())?,
        None => {}
    }
    Ok(format!("Restored {path}"))
}
