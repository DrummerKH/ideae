use super::*;

/// More of a file asked for in Changes (`DiffEvent::MoreContext`), with what
/// of Changes it takes: the view is being updated as it asks.
pub(super) struct MoreAsked {
    pub scope: DiffScope,
    pub base: Option<String>,
    /// By commit: the commit shown.
    pub commit: Option<String>,
    pub diff: Entity<DiffState>,
    pub path: SharedString,
    pub line: usize,
    pub how: gpui_kit::component::diff::MoreContext,
}

/// What a scope of Changes shows: its files, the first changed line of
/// each, its single changes, and each file's part of the patch hashed (what
/// tells the diff view which files are as they were).
#[derive(Clone, Default)]
pub(super) struct ScopeDiff {
    pub files: Vec<DiffFile>,
    pub lines: Rc<HashMap<String, u32>>,
    pub hunks: Rc<Vec<git::Hunk>>,
    pub keys: Rc<HashMap<String, u64>>,
}

impl ScopeDiff {
    pub(super) fn of(files: Vec<DiffFile>, lines: HashMap<String, u32>, hashes: impl IntoIterator<Item = (String, u64)>, hunks: Vec<git::Hunk>) -> ScopeDiff {
        // Never 0, which is no key to the diff view.
        let keys = hashes.into_iter().map(|(path, hash)| (path, hash | 1)).collect();
        ScopeDiff { files, lines: Rc::new(lines), hunks: Rc::new(hunks), keys: Rc::new(keys) }
    }
}

impl TaskView {
    /// The task's files watched, here or (a remote task's) by its daemon there, each change a poke of the
    /// refresh; and whether all of its folders are, when they are watched here.
    pub(super) fn watch(root: &std::path::Path, remote: bool, watch_tx: async_channel::Sender<()>) -> (Arc<std::sync::Mutex<Watching>>, Option<Arc<std::sync::atomic::AtomicBool>>) {
        #[cfg(not(unix))]
        let _ = (root, remote);
        // A remote task's files are watched there, by its daemon, which tells of their changes.
        #[cfg(unix)]
        let watching = if remote {
            Watching::there(root, watch_tx)
        } else {
            Watching::Here(ideae_core::watch::Watch::new(move || {
                let _ = watch_tx.try_send(());
            }))
        };
        #[cfg(not(unix))]
        let watching = Watching::Here(ideae_core::watch::Watch::new(move || {
            let _ = watch_tx.try_send(());
        }));
        let watched_here = match &watching {
            Watching::Here(here) => Some(here.whole()),
            #[cfg(unix)]
            Watching::There { .. } => None,
        };
        let watching = Arc::new(std::sync::Mutex::new(watching));
        (watching, watched_here)
    }

    /// Fallback for anything the watcher misses (new directories, remotes).
    /// Out of view a task is looked at once a minute: every open task pays
    /// for its refresh with a handful of git processes. In view, every half
    /// minute where all its folders are watched, every ten seconds where not.
    pub(super) fn refresh_now_and_then(root_tick: PathBuf, watched_here: Option<Arc<std::sync::atomic::AtomicBool>>, tick_tx: async_channel::Sender<()>, cx: &mut Context<Self>) {
    cx.spawn(async move |this, cx| {
        let mut n = 0u32;
        loop {
            cx.background_executor().timer(Duration::from_secs(10)).await;
            n += 1;
            let Ok(visible) = this.read_with(cx, |t, _| t.visible) else { break };
            if n % 6 == 0 {
                let _ = this.update(cx, |t, cx| t.rest_unseen_files(cx));
            }
            // A remote task's daemon tells of its changes: in view, looked at again every half
            // minute alone, should its watching there fail (too many folders for the system);
            // every ten seconds where the daemon there watches nothing.
            let watched = match &watched_here {
                Some(whole) => whole.load(std::sync::atomic::Ordering::Relaxed),
                None => crate::hostfs::watched_there(&root_tick),
            };
            let due = if watched { n % 3 == 0 } else { true };
            if ((visible && due) || n % 6 == 0) && tick_tx.send(()).await.is_err() {
                break;
            }
        }
    })
    .detach();
    }

    /// The refresh: git read in the background at each poke of `refresh_rx`, what it read applied here.
    pub(super) fn refresh_loop(
        poll_root: PathBuf,
        poll_watching: Arc<std::sync::Mutex<Watching>>,
        poll_base: Arc<std::sync::Mutex<Option<String>>>,
        poll_hint: Arc<std::sync::Mutex<Option<String>>>,
        refresh_rx: async_channel::Receiver<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
    cx.spawn_in(window, async move |this, cx| {
        // The patches shown, by hash: only a new one is parsed.
        let mut seen = (text_hash(""), text_hash(""), text_hash(""));
        let mut known = git::Known::default();
        // The commit and the diff's options Since review was read at: it changes with them alone.
        let mut since_at = String::new();
        loop {
            let root = poll_root.clone();
            let picked = poll_base.lock().unwrap().clone();
            known.base_hint = poll_hint.lock().unwrap().clone();
            let Ok((open, open_known)) = this.update(cx, |this, cx| this.open_files_known(cx)) else { break };
            let Ok((versions, versions_of)) = this.update(cx, |this, cx| this.versions_open(cx)) else { break };
            let Ok(light) = this.read_with(cx, |this, _| !this.visible) else { break };
            // A review's diff since it was read to, in view: when HEAD, its base or the mark moved.
            let Ok((review, asked)) = this.update(cx, |this, _| (this.review && !light, this.review && !light && std::mem::take(&mut this.diffs.since_asked))) else { break };
            let Ok(ticks) = this.read_with(cx, |this, _| this.job.ticks) else { break };
            let was_at = since_at.clone();
            // A remote project's main thread: when its team's file there was last changed.
            let Ok(team_file) = this.read_with(cx, |this, _| (this.main_thread && crate::hosts::is_remote(&this.root)).then(|| this.root.join(crate::services::FILE))) else { break };
            let watching = poll_watching.clone();
            let (read, patch, branch, shared, staged, since, on_disk, now_seen, now_known, team_stamp, versions_seen) = cx
                .background_spawn(async move {
                    let mut read = git::refresh(&root, picked, light, &mut known);
                    let base_at = review.then(|| read.info.base.as_deref().and_then(|base| git::commit_of(&root, base))).flatten().unwrap_or_default();
                    let at = format!("{} {} {base_at}", read.info.last_hash, git::ignore_whitespace());
                    // Not read (git did not answer): asked again at the next refresh.
                    let since = (review && (asked || at != was_at)).then(|| match (!read.failed).then(|| git::since_review(&root, read.info.base.as_deref()).ok()).flatten() {
                        Some(Some(since)) => Some((at, Some((since.mark, since.from)), parse_patch(since.patch, &mut seen.2, &root))),
                        Some(None) => {
                            seen.2 = text_hash("");
                            Some((at, None, None))
                        }
                        None => None,
                    });
                    // Here, not on the UI thread: a call for every directory that came or went.
                    watching.lock().unwrap().sync(std::mem::take(&mut read.watch));
                    // None of them when the patches are those of the refresh before.
                    let (patch, branch, shared, staged) = match read.patches.take() {
                        Some(git::Patches { working, branch, staged, partly }) => {
                            // Nothing committed on the branch yet: one patch, parsed
                            // once and kept once (`shared`).
                            let same = branch == working;
                            let patch = parse_patch(working, &mut seen.0, &root);
                            let (branch, shared) = match &patch {
                                Some(_) if same => {
                                    seen.1 = seen.0;
                                    (None, true)
                                }
                                _ => (parse_patch(branch, &mut seen.1, &root), false),
                            };
                            let staged: HashSet<u64> = git::hunks(&staged).iter().map(|hunk| changes::staged_key(&hunk.path, &hunk.changes)).collect();
                            (patch, branch, shared, Some((staged, partly)))
                        }
                        None => (None, None, false, None),
                    };
                    // Made or gone counts as a change; a host that did not answer, as nothing seen.
                    let team_stamp = team_file.and_then(|file| match crate::hostfs::stat(&file) {
                        Ok(stat) => Some(Some(stat.modified)),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
                        Err(_) => None,
                    });
                    let versions_seen: Vec<_> = versions_of.iter().map(|file| crate::hostfs::stat(file).ok().map(|stat| (stat.modified, stat.len))).collect();
                    (read, patch, branch, shared, staged, since, changed_on_disk(open_known), seen, known, team_stamp, versions_seen)
                })
                .await;
            let git::Refreshed { files, ignored, info, states, base, stashes, failed, light, made_of, .. } = read;
            known = now_known;
            seen = now_seen;
            let since = match since {
                Some(Some((at, mark, parsed))) => {
                    since_at = at;
                    Some((mark, parsed))
                }
                Some(None) => {
                    let _ = this.update(cx, |this, _| this.diffs.since_asked = true);
                    None
                }
                None => None,
            };
            let applied = this.update_in(cx, |this, window, cx| {
                // Known before and changed since: read again (the first is read with the project).
                if team_stamp.is_some() && this.team_stamp.is_some() && this.team_stamp != team_stamp {
                    cx.emit(TaskEvent::TeamFile);
                }
                if team_stamp.is_some() {
                    this.team_stamp = team_stamp;
                }
                for (file, change) in open.iter().zip(on_disk) {
                    if let Some(change) = change {
                        let _ = file.update(cx, |f, cx| f.apply_disk(change, window, cx));
                    }
                }
                // Git did not answer: what was read before stays, rather
                // than an empty tree and no changes in its place.
                if failed {
                    return;
                }
                if this.file_states != states {
                    this.file_states = states;
                    if this.mark_tree() {
                        this.files_tree.tree_stale = true;
                        this.fill_tree(cx);
                    }
                    cx.notify();
                }
                // Read before a box was ticked or while git staged it: the next refresh, asked for then, tells.
                if this.job.ticks == ticks {
                    this.ticks_read(cx);
                }
                if this.job.stashes != stashes {
                    this.job.stashes = stashes;
                    cx.notify();
                }
                this.worktree_mark = made_of;
                if let Some(patch) = patch {
                    this.apply_patch(patch, cx);
                }
                if this.light != light {
                    let outdated = light.is_some();
                    this.light = light;
                    this.changes.update(cx, |changes, cx| {
                        if changes.outdated != outdated {
                            changes.outdated = outdated;
                            cx.notify();
                        }
                    });
                    cx.emit(TaskEvent::Changed);
                    cx.notify();
                }
                let (staged, partly) = staged.unzip();
                if let Some(partly) = partly.filter(|partly| this.diffs.partly != *partly) {
                    this.diffs.partly = partly;
                    cx.notify();
                }
                if let Some(staged) = staged.filter(|staged| this.changes.read(cx).staged.as_ref() != staged) {
                    this.changes.update(cx, |changes, cx| {
                        changes.staged = Rc::new(staged);
                        cx.notify();
                    });
                }
                this.apply_branch_patch(base, branch, shared, cx);
                if let Some((mark, parsed)) = since {
                    this.apply_since(mark, parsed, cx);
                }
                this.apply_files(files, cx);
                if let Some(ignored) = ignored {
                    this.apply_ignored(ignored, cx);
                }
                this.apply_branch(info, cx);
                this.sync_versions(versions, versions_seen, cx);
                this.sync_pr_threads(cx);
                // Asked to start its servers before git was read in full: now it knows what changed (or asks again).
                if std::mem::take(&mut this.lsp_warm_pending) {
                    this.warm_language_servers(cx);
                }
            });
            if applied.is_err() {
                break;
            }
            // Wait for a change, then let a burst of events settle. A
            // task out of view (its agent writing away) waits longer,
            // unless it comes into view meanwhile.
            if refresh_rx.recv().await.is_err() {
                break;
            }
            for _ in 0..HIDDEN_REFRESH_WAITS {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                if !matches!(this.read_with(cx, |t, _| t.visible), Ok(false)) {
                    break;
                }
            }
            while refresh_rx.try_recv().is_ok() {}
        }
    })
    }

    pub(super) fn apply_patch(&mut self, parsed: ParsedPatch, cx: &mut Context<Self>) {
        let ParsedPatch { files, first_lines, hashes, hunks, marked, tests } = parsed;
        let retest = self.told_by_old_rules(&tests);
        self.patch_gen += 1;
        if self.diffs.conflict_marked != marked {
            self.diffs.conflict_marked = marked;
            self.diffs.markers_accepted = false;
        }
        self.diffs.files = files
            .iter()
            .map(|f| ChangedFile {
                path: f.path().clone(),
                hash: hashes.get(f.path().as_ref()).copied().unwrap_or(0),
                first_line: first_lines.get(f.path().as_ref()).copied().unwrap_or(1),
                status: f.status(),
                additions: f.additions(),
                deletions: f.deletions(),
                kind: kind_of(f),
            })
            .collect();
        self.diffs.renamed = files.iter().filter_map(|f| Some((f.path().to_string(), f.original_path().filter(|was| *was != f.path() && f.status() == DiffFileStatus::Renamed)?.to_string()))).collect();
        // A file that is no longer changed is no longer viewed either.
        let changed: HashSet<SharedString> = self.diffs.files.iter().map(|f| f.path.clone()).collect();
        self.seen.viewed.retain(|path, _| changed.contains(path.as_str()));
        self.changed_paths = Rc::new(changed);
        self.diffs.uncommitted = ScopeDiff::of(files, first_lines, hashes, hunks);
        self.refresh_scope(DiffScope::Uncommitted, cx);
        if retest {
            self.tests_changed(cx);
        }
        cx.emit(TaskEvent::Changed);
        cx.notify();
    }

    /// Whether files were told tests' by rules the project has no longer.
    fn told_by_old_rules(&self, tests: &std::sync::Arc<crate::file_kinds::FileKinds>) -> bool {
        !std::sync::Arc::ptr_eq(tests, &crate::file_kinds::of_root(&self.root))
    }

    /// The diff against `base`; `parsed` when it is another one than before.
    /// `shared`: the branch has no commit of its own, and its diff is the
    /// uncommitted one just applied, kept once for both.
    pub(super) fn apply_branch_patch(&mut self, base: Option<String>, parsed: Option<ParsedPatch>, shared: bool, cx: &mut Context<Self>) {
        let base_changed = self.changes.read(cx).base != base;
        if parsed.is_none() && !shared && !base_changed {
            return;
        }
        self.steps_view.branch_gen += 1;
        let mut retest = false;
        let paths = |files: &[DiffFile]| Rc::new(files.iter().map(|f| f.path().to_string()).filter(|path| !git::is_lockfile(path)).collect());
        if shared {
            self.diffs.branch_paths = paths(&self.diffs.uncommitted.files);
            self.diffs.branch = self.diffs.uncommitted.clone();
        } else if let Some(parsed) = parsed {
            retest = self.told_by_old_rules(&parsed.tests);
            self.diffs.branch_paths = paths(&parsed.files);
            self.diffs.branch = ScopeDiff::of(parsed.files, parsed.first_lines, parsed.hashes, parsed.hunks);
        }
        // A file the branch no longer changes is no longer viewed in it either.
        let keys = self.diffs.branch.keys.clone();
        self.seen.branch_viewed.retain(|path, _| keys.contains_key(path));
        self.changes.update(cx, |c, _| c.base = base);
        self.refresh_scope(DiffScope::Branch, cx);
        self.sync_commits(cx);
        if retest {
            self.tests_changed(cx);
        }
    }

    /// What a review's branch got since it was read to: the commit marked and
    /// the one its diff is from (None: never marked), and the diff when it is
    /// another one.
    pub(super) fn apply_since(&mut self, marked: Option<(String, String)>, parsed: Option<ParsedPatch>, cx: &mut Context<Self>) {
        let (read_to, from) = marked.unzip();
        self.diffs.since_from = from;
        if self.diffs.read_to != read_to {
            self.diffs.read_to = read_to;
            if self.diffs.read_to.is_none() {
                self.diffs.since = ScopeDiff::default();
            }
        }
        let mut retest = false;
        if let Some(parsed) = parsed.filter(|_| self.diffs.read_to.is_some()) {
            retest = self.told_by_old_rules(&parsed.tests);
            self.diffs.since = ScopeDiff::of(parsed.files, parsed.first_lines, parsed.hashes, parsed.hunks);
        }
        let keys = self.diffs.since.keys.clone();
        self.seen.since_viewed.retain(|path, _| keys.contains_key(path));
        self.show_review_marks(cx);
        // Asked for by Review again, now that what came since is read.
        if self.diffs.read_to.is_some() && std::mem::take(&mut self.diffs.turn_to_since) {
            self.turn_changes_to(DiffScope::Since, cx);
        }
        self.refresh_scope(DiffScope::Since, cx);
        if retest {
            self.tests_changed(cx);
        }
    }

    /// Changes as the task is a review or not: Mark reviewed offered, and
    /// Since review where it was marked; out of a scope that is not there.
    fn show_review_marks(&mut self, cx: &mut Context<Self>) {
        let (review_task, read_to) = (self.review, self.diffs.read_to.as_ref().filter(|_| self.review).map(|mark| mark.chars().take(10).collect::<String>()));
        let differs = {
            let c = self.changes.read(cx);
            c.review_task != review_task || c.read_to != read_to
        };
        if differs {
            self.changes.update(cx, |c, cx| {
                c.review_task = review_task;
                c.read_to = read_to;
                cx.notify();
            });
        }
        if self.changes.read(cx).read_to.is_none() && self.changes.read(cx).scope == DiffScope::Since {
            let back = if self.changes.read(cx).base.is_some() { DiffScope::Branch } else { DiffScope::Uncommitted };
            self.turn_changes_to(back, cx);
        }
    }

    /// Marked a review by hand, or not one any more: Changes offers Mark
    /// reviewed, and what came since is read at the next refresh; unmarked,
    /// neither is shown (the mark stays, for a task marked again).
    pub(crate) fn set_as_review(&mut self, review: bool, cx: &mut Context<Self>) {
        self.review = review;
        if review {
            self.diffs.since_asked = true;
            let _ = self.refresh_tx.try_send(());
        } else {
            self.diffs.turn_to_since = false;
        }
        self.show_review_marks(cx);
        cx.notify();
    }

    /// A file of Changes with all of itself around its changes, for the
    /// lines its patch did not have: read off the UI thread, put in place of
    /// the one shown (its key kept), then the lines asked for opened. Not when
    /// the file changed meanwhile: the lines read are of before; nor when it is
    /// too large to open whole, which is said.
    pub(super) fn more_context(&mut self, asked: MoreAsked, window: &mut Window, cx: &mut Context<Self>) {
        let MoreAsked { scope, base, commit, diff, path, line, how } = asked;
        let Some(shown) = diff.read(cx).files().iter().find(|f| *f.path() == path).cloned() else { return };
        let Some(key) = diff.read(cx).file_key(&path) else { return };
        // A renamed file's patch is of both its names.
        let mut paths = vec![path.to_string()];
        if let Some(old) = shown.original_path().filter(|old| **old != path) {
            paths.insert(0, old.to_string());
        }
        let (root, since_from, wanted, asked_commit) = (self.root.clone(), self.diffs.since_from.clone(), path.clone(), commit.clone());
        cx.spawn_in(window, async move |this, cx| {
            let whole = cx
                .background_spawn(async move {
                    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
                    let whole = match scope {
                        DiffScope::Uncommitted => git::whole_file_patch(&root, &["HEAD"], &paths)?,
                        DiffScope::Branch => git::whole_file_patch(&root, &[git::fork_of(&root, base.as_deref()?)?.as_str()], &paths)?,
                        DiffScope::Since => git::whole_file_patch(&root, &[since_from.as_deref()?, "HEAD"], &paths)?,
                        DiffScope::Commit => git::whole_commit_file_patch(&root, commit.as_deref()?, &paths)?,
                        // A step's newer side is a tree of then, not the worktree.
                        DiffScope::Step => return None,
                    };
                    match whole {
                        git::Whole::Patch(patch) => DiffFile::parse(&patch).ok()?.into_iter().find(|f| *f.path() == wanted).map(Ok),
                        git::Whole::TooLarge(bytes) => Some(Err(bytes)),
                    }
                })
                .await;
            let file = match whole {
                Some(Ok(file)) => file,
                Some(Err(_)) => {
                    // Asked again, the same notice, not one more.
                    struct TooLarge;
                    let _ = this.update_in(cx, |_, window, cx| {
                        let told = format!("{path} is larger than 1 MB, too large to open whole here: the lines around its changes are what the diff shows.");
                        window.push_notification(Notification::info(told).id1::<TooLarge>(path.clone()), cx);
                    });
                    return;
                }
                None => return,
            };
            let _ = this.update(cx, |this, cx| {
                // Another scope turned to meanwhile shows other files.
                if this.changes.read(cx).scope != scope || (scope == DiffScope::Commit && Some(&this.steps_view.commit_shown.tree) != asked_commit.as_ref()) {
                    return;
                }
                diff.update(cx, |d, cx| {
                    if d.replace_file(file, key, cx) {
                        d.expand_context_above(&path, line, how, cx);
                    }
                });
            });
        })
        .detach();
    }

    /// A scope's diff as Changes shows it: its files, the first changed line
    /// of each, its single changes and the files' keys.
    pub(super) fn scope_data(&self, scope: DiffScope) -> ScopeDiff {
        self.scope(scope).clone()
    }

    pub(super) fn scope(&self, scope: DiffScope) -> &ScopeDiff {
        match scope {
            DiffScope::Uncommitted => &self.diffs.uncommitted,
            DiffScope::Branch => &self.diffs.branch,
            DiffScope::Step => &self.steps_view.step_shown.diff,
            DiffScope::Commit => &self.steps_view.commit_shown.diff,
            DiffScope::Since => &self.diffs.since,
        }
    }

    /// Changes turned to `scope` by the task: what `ChangesView::set_scope`
    /// does, the scope's diff handed over, as that one reads it of the task,
    /// which cannot be read while it is being updated.
    pub(super) fn turn_changes_to(&mut self, scope: DiffScope, cx: &mut Context<Self>) {
        if self.changes.read(cx).scope == scope {
            return;
        }
        let scoped = self.scope_data(scope);
        self.changes.update(cx, |c, cx| c.show_scoped(scope, scoped, cx));
        self.seen.folded_viewed.clear();
        let diff = self.changes.read(cx).diff.clone();
        self.fold_viewed(&diff, cx);
    }

    /// New data for `changed`: reload the diff only if that scope is on screen,
    /// so scrolling the other one is not reset.
    pub(super) fn refresh_scope(&mut self, changed: DiffScope, cx: &mut Context<Self>) {
        if self.changes.read(cx).scope == changed {
            self.diffs.diff_stale = true;
            self.show_diff_if_seen(cx);
        }
        let counts = (self.diffs.uncommitted.files.len(), self.diffs.branch.files.len(), self.diffs.since.files.len());
        self.changes.update(cx, |c, cx| {
            if c.counts != counts {
                c.counts = counts;
                cx.notify();
            }
        });
    }

    /// The list of changed files became a tree or a list: the diffs are in
    /// the order of that again, without waiting for a file to change.
    pub(super) fn reorder_diffs(&mut self, cx: &mut Context<Self>) {
        // The diffs kept in tabs of their own, and the commit shown in History.
        self.reorder_kept_diffs(cx);
        let shown = shown_settings();
        // Each in the order shown, and whether it was not: in order already, nothing is laid out again.
        fn ordered<T>(items: &mut Vec<T>, (flat, apart): (bool, Apart), path: impl Fn(&T) -> (&str, Kind)) -> bool {
            let paths: Vec<(&str, Kind)> = items.iter().map(path).collect();
            let order = shown_order(&paths, flat, apart);
            if order.iter().copied().eq(0..paths.len()) {
                return false;
            }
            let mut taken: Vec<Option<T>> = std::mem::take(items).into_iter().map(Some).collect();
            *items = order.into_iter().filter_map(|ix| taken.get_mut(ix)?.take()).collect();
            true
        }
        let diffs = ordered(&mut self.diffs.uncommitted.files, shown, |file| (file.path().as_ref(), kind_of(file)))
            | ordered(&mut self.diffs.branch.files, shown, |file| (file.path().as_ref(), kind_of(file)))
            | ordered(&mut self.diffs.since.files, shown, |file| (file.path().as_ref(), kind_of(file)));
        // The panel's own list is of the same files, and is in the same order.
        let list = ordered(&mut self.diffs.files, shown, |file| (file.path.as_ref(), file.kind));
        if list {
            self.side_selected = 0;
        }
        if diffs {
            self.diffs.diff_stale = true;
            self.show_diff_if_seen(cx);
        }
        if diffs || list {
            cx.notify();
        }
    }

    /// The diffs a task keeps on screen between refreshes: a tab comparing
    /// with a branch, a commit or a stash, and History's commit. Cheap when
    /// they are in order already, which is nearly always.
    pub(super) fn reorder_kept_diffs(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            if let TabKind::Diff(diff) = &tab.kind {
                diff.read(cx).reorder_handle().map(|state| reorder_shown(&state, cx));
            }
        }
        self.history.read(cx).reorder_handle().map(|state| reorder_shown(&state, cx));
    }

    /// The Changes tab gets a new diff when it is looked at: laying one out
    /// and colouring it for a tab that is closed, behind another, or in a
    /// task out of view would be done again on every change an agent makes.
    /// The project's rules of what a test or a translation is changed: the changed files are
    /// marked again by them, and put in order so.
    pub fn tests_changed(&mut self, cx: &mut Context<Self>) {
        let tests = crate::file_kinds::of_root(&self.root);
        let mut changed = false;
        for files in [&mut self.diffs.uncommitted.files, &mut self.diffs.branch.files, &mut self.diffs.since.files] {
            for file in files.iter_mut() {
                let kind = tests.kind(file.path());
                if kind_of(file) != kind {
                    *file = file.clone().with_test(kind == Kind::Test).with_translation(kind == Kind::Translation);
                    changed = true;
                }
            }
        }
        for file in &mut self.diffs.files {
            changed |= std::mem::replace(&mut file.kind, tests.kind(&file.path)) != file.kind;
        }
        if changed {
            self.diffs.diff_stale = true;
            self.reorder_diffs(cx);
            self.show_diff_if_seen(cx);
            cx.notify();
        }
    }

    pub(super) fn show_diff_if_seen(&mut self, cx: &mut Context<Self>) {
        let seen = self.visible
            && self.tabs.iter().any(|t| matches!(t.kind, TabKind::Changes) && self.is_shown(t.id));
        if self.diffs.diff_stale && seen {
            self.diffs.diff_stale = false;
            self.show_scope(cx);
        }
    }

    /// The branch Changes → Branch is compared with, kept with the task.
    pub fn set_base(&mut self, base: String, cx: &mut Context<Self>) {
        *self.base_override.lock().unwrap() = Some(base);
        let _ = self.refresh_tx.try_send(());
        cx.emit(TaskEvent::Changed);
    }

    /// The one picked before, as long as it is there: a branch deleted since
    /// (its task merged) leaves the project's own base. One picked while git
    /// was asked stays.
    pub(super) fn restore_base(&mut self, base: String, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let (there, base) = cx.background_spawn(async move { (git::is_commit(&root, &base), base) }).await;
            if there {
                let _ = this.update(cx, |this, _| {
                    let mut picked = this.base_override.lock().unwrap();
                    if picked.is_none() {
                        *picked = Some(base);
                        let _ = this.refresh_tx.try_send(());
                    }
                });
            }
        })
        .detach();
    }

    /// The task's base as the window knows it: the branch its request goes into, else the one its project's new
    /// tasks start from; none for the remote's default. Read again at once when it changed.
    pub fn set_base_hint(&self, hint: Option<String>) {
        let mut now = self.base_hint.lock().unwrap();
        if *now != hint {
            *now = hint;
            drop(now);
            self.wake_refresh();
        }
    }

    /// The branch picked to compare with, for the task's session.
    pub(super) fn picked_base(&self) -> Option<String> {
        self.base_override.lock().unwrap().clone()
    }

    /// Puts the selected scope's files into the Changes diff.
    pub(super) fn show_scope(&mut self, cx: &mut Context<Self>) {
        let counts = (self.diffs.uncommitted.files.len(), self.diffs.branch.files.len(), self.diffs.since.files.len());
        let ScopeDiff { files, lines, hunks, keys } = self.scope_data(self.changes.read(cx).scope);
        let diff = self.changes.read(cx).diff.clone();
        // The same diff a moment later: it stays where it is read.
        diff.update(cx, |state, cx| {
            let keyed = files.into_iter().map(|file| {
                let key = keys.get(file.path().as_ref()).copied().unwrap_or(0);
                (file, key)
            });
            state.update_files(keyed, cx)
        });
        self.fold_viewed(&diff, cx);
        self.changes.update(cx, |c, cx| {
            // Lines picked in a file that is another patch now are not those lines any more.
            let key_of = |keys: &HashMap<String, u64>, range: &DiffLineRange| keys.get(range.path().as_ref()).copied();
            if c.selection.as_ref().is_some_and(|range| key_of(&c.shown_keys, range) != key_of(&keys, range)) {
                c.selection = None;
                c.selected_code.clear();
            }
            c.shown_keys = keys;
            c.counts = counts;
            c.first_lines = lines;
            c.set_hunks(hunks, cx);
            // Comments the agent's turn was looked at for follow what happens to their code since.
            c.recheck_review(true, cx);
            cx.notify();
        });
    }

    /// The open files and the time each knows its file by, for
    /// `changed_on_disk`. One being saved is left out.
    pub(super) fn open_files_known(&self, cx: &App) -> (Vec<WeakEntity<FileView>>, Vec<(PathBuf, Option<std::time::SystemTime>)>) {
        self.tabs
            .iter()
            .filter_map(|t| match &t.kind {
                TabKind::File(f) => Some((f.downgrade(), f.read(cx).disk_known()?)),
                _ => None,
            })
            .unzip()
    }


    pub(super) fn apply_files(&mut self, files: Arc<Vec<String>>, cx: &mut Context<Self>) {
        // The list read is the one held unless a file came or went: nothing to compare then.
        if Arc::ptr_eq(&files, &self.files_tree.tree_files) || *files == *self.files_tree.tree_files {
            return;
        }
        // One list, shared by the tree, the finder and the lookups off the UI thread.
        *self.files_tree.shared_files.write().unwrap() = files.clone();
        self.find_http_files(&files);
        // Class names for terminal links: `Profit` in output links to Profit.kt.
        gpui_cn::terminal::add_known_names(files.iter().filter_map(|f| {
            let name = f.rsplit('/').next()?;
            let stem = name.split('.').next()?;
            (stem.len() > 2 && stem.chars().next()?.is_ascii_uppercase()).then(|| stem.to_string())
        }));
        self.files_tree.tree_files = files;
        self.check_kept(cx);
        let _ = self.mark_tree();
        self.files_tree.tree_stale = true;
        if crate::workspace::present::on() {
            self.veil_ignored(cx);
        }
        self.fill_tree(cx);
    }

    pub(super) fn apply_branch(&mut self, info: git::BranchInfo, cx: &mut Context<Self>) {
        if info == self.branch_info {
            return;
        }
        if !info.head.is_empty() {
            self.branch = info.head.clone().into();
        }
        // Put on another branch or none, by an agent or in a terminal: the task says so now, not at the next look.
        if (!self.branch_info.head.is_empty() && info.head != self.branch_info.head) || info.plain != self.branch_info.plain {
            cx.emit(TaskEvent::Worktrees);
        }
        self.history.update(cx, |h, cx| h.sync_head(&info.last_hash, cx));
        // A new commit changes who last touched the lines; the first read of
        // the branch (no head known yet) is not one, the files read theirs as
        // they opened. A first commit of a new repository is.
        if info.last_hash != self.branch_info.last_hash && !self.branch_info.head.is_empty() {
            for tab in &self.tabs {
                if let TabKind::File(file) = &tab.kind {
                    file.update(cx, |f, cx| f.load_blame(cx));
                }
            }
        }
        self.branch_info = info;
        self.sync_commits(cx);
        // Pushed meanwhile: what is pushed is not amended.
        if !self.can_amend() {
            self.job.amend = None;
        }
        cx.emit(TaskEvent::Changed);
        cx.notify();
    }
}

/// What the refresh read of the changes: the files, the diffs against the base and since review, their lines,
/// keys and hunks.
#[derive(Default)]
pub(super) struct Diffs {
    pub(super) files: Vec<ChangedFile>,
    /// The names those renamed had: a file and its old name are one row, ticked together.
    pub(super) renamed: HashMap<String, String>,
    /// Those of them staged in part, which are in both of the panel's lists: the lines of each part.
    pub(super) partly: HashMap<String, git::Partly>,
    /// The diffs against HEAD and the base; the Changes tab shows one of the scopes.
    pub(super) uncommitted: ScopeDiff,
    pub(super) branch: ScopeDiff,
    /// What came since the review was read to (`git::since_review`): the
    /// commit marked, the commit its diff is from (the mark with what the
    /// branch took in from its base since), and the diff with its lines, keys
    /// and single changes.
    pub(super) read_to: Option<String>,
    pub(super) since_from: Option<String>,
    pub(super) since: ScopeDiff,
    /// Read again at the next refresh, whatever else changed: marked anew.
    pub(super) since_asked: bool,
    /// Review again's: Changes turns to Since review once that is read.
    pub(super) turn_to_since: bool,
    /// The files the branch changed since its base, lock files aside.
    pub(super) branch_paths: Rc<BTreeSet<String>>,
    /// Files with conflict markers left in them, and whether committing
    /// them as they are was asked for a second time.
    pub(super) conflict_marked: Vec<(String, u32)>,
    pub(super) markers_accepted: bool,
    /// The Changes tab shows an older diff than the one read last.
    pub(super) diff_stale: bool,
}
