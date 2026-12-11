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

/// What `TaskView::scope_data` hands Changes.
pub(super) struct Scoped {
    pub files: Vec<DiffFile>,
    pub lines: Rc<HashMap<String, u32>>,
    pub hunks: Rc<Vec<git::Hunk>>,
    pub keys: Rc<HashMap<String, u64>>,
}

impl TaskView {
    pub(super) fn apply_patch(&mut self, parsed: ParsedPatch, cx: &mut Context<Self>) {
        let ParsedPatch { files, first_lines, hashes, hunks, marked, tests } = parsed;
        let retest = self.told_by_old_rules(&tests);
        self.patch_gen += 1;
        self.uncommitted_hunks = Rc::new(hunks);
        // Never 0, which is no key to the diff view.
        self.uncommitted_keys = Rc::new(hashes.iter().map(|(path, hash)| (path.clone(), *hash | 1)).collect());
        if self.conflict_marked != marked {
            self.conflict_marked = marked;
            self.markers_accepted = false;
        }
        self.files = files
            .iter()
            .map(|f| ChangedFile {
                path: f.path().clone(),
                hash: hashes.get(f.path().as_ref()).copied().unwrap_or(0),
                first_line: first_lines.get(f.path().as_ref()).copied().unwrap_or(1),
                status: f.status(),
                additions: f.additions(),
                deletions: f.deletions(),
                test: f.is_test(),
            })
            .collect();
        // A file that is no longer changed is no longer viewed either.
        let changed: HashSet<SharedString> = self.files.iter().map(|f| f.path.clone()).collect();
        self.viewed.retain(|path, _| changed.contains(path.as_str()));
        self.changed_paths = Rc::new(changed);
        self.uncommitted_diff = files;
        self.uncommitted_lines = Rc::new(first_lines);
        self.refresh_scope(DiffScope::Uncommitted, cx);
        if retest {
            self.tests_changed(cx);
        }
        cx.emit(TaskEvent::Changed);
        cx.notify();
    }

    /// Whether files were told tests' by rules the project has no longer.
    fn told_by_old_rules(&self, tests: &std::sync::Arc<crate::test_files::TestFiles>) -> bool {
        !std::sync::Arc::ptr_eq(tests, &crate::test_files::of_root(&self.root))
    }

    /// The diff against `base`; `parsed` when it is another one than before.
    /// `shared`: the branch has no commit of its own, and its diff is the
    /// uncommitted one just applied, kept once for both.
    pub(super) fn apply_branch_patch(&mut self, base: Option<String>, parsed: Option<ParsedPatch>, shared: bool, cx: &mut Context<Self>) {
        let base_changed = self.changes.read(cx).base != base;
        if parsed.is_none() && !shared && !base_changed {
            return;
        }
        self.branch_gen += 1;
        let mut retest = false;
        let paths = |files: &[DiffFile]| Rc::new(files.iter().map(|f| f.path().to_string()).filter(|path| !git::is_lockfile(path)).collect());
        if shared {
            self.branch_paths = paths(&self.uncommitted_diff);
            self.branch_diff = self.uncommitted_diff.clone();
            (self.branch_lines, self.branch_hunks, self.branch_keys) = (self.uncommitted_lines.clone(), self.uncommitted_hunks.clone(), self.uncommitted_keys.clone());
        } else if let Some(parsed) = parsed {
            retest = self.told_by_old_rules(&parsed.tests);
            self.branch_paths = paths(&parsed.files);
            self.branch_diff = parsed.files;
            self.branch_lines = Rc::new(parsed.first_lines);
            self.branch_hunks = Rc::new(parsed.hunks);
            self.branch_keys = Rc::new(parsed.hashes.into_iter().map(|(path, hash)| (path, hash | 1)).collect());
        }
        // A file the branch no longer changes is no longer viewed in it either.
        let keys = self.branch_keys.clone();
        self.branch_viewed.retain(|path, _| keys.contains_key(path));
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
        self.since_from = from;
        if self.read_to != read_to {
            self.read_to = read_to;
            if self.read_to.is_none() {
                self.since_diff.clear();
                (self.since_lines, self.since_hunks, self.since_keys) = Default::default();
            }
        }
        let mut retest = false;
        if let Some(parsed) = parsed.filter(|_| self.read_to.is_some()) {
            retest = self.told_by_old_rules(&parsed.tests);
            self.since_diff = parsed.files;
            self.since_lines = Rc::new(parsed.first_lines);
            self.since_hunks = Rc::new(parsed.hunks);
            self.since_keys = Rc::new(parsed.hashes.into_iter().map(|(path, hash)| (path, hash | 1)).collect());
        }
        let keys = self.since_keys.clone();
        self.since_viewed.retain(|path, _| keys.contains_key(path));
        self.show_review_marks(cx);
        // Asked for by Review again, now that what came since is read.
        if self.read_to.is_some() && std::mem::take(&mut self.turn_to_since) {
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
        let (review_task, read_to) = (self.review, self.read_to.as_ref().filter(|_| self.review).map(|mark| mark.chars().take(10).collect::<String>()));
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
            self.since_asked = true;
            let _ = self.refresh_tx.try_send(());
        } else {
            self.turn_to_since = false;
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
        let (root, since_from, wanted, asked_commit) = (self.root.clone(), self.since_from.clone(), path.clone(), commit.clone());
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
                if this.changes.read(cx).scope != scope || (scope == DiffScope::Commit && Some(&this.commit_shown.tree) != asked_commit.as_ref()) {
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
    pub(super) fn scope_data(&self, scope: DiffScope) -> Scoped {
        let (files, lines, hunks, keys) = match scope {
            DiffScope::Uncommitted => (&self.uncommitted_diff, &self.uncommitted_lines, &self.uncommitted_hunks, &self.uncommitted_keys),
            DiffScope::Branch => (&self.branch_diff, &self.branch_lines, &self.branch_hunks, &self.branch_keys),
            DiffScope::Step => (&self.step_shown.files, &self.step_shown.lines, &self.step_shown.hunks, &self.step_shown.keys),
            DiffScope::Commit => (&self.commit_shown.files, &self.commit_shown.lines, &self.commit_shown.hunks, &self.commit_shown.keys),
            DiffScope::Since => (&self.since_diff, &self.since_lines, &self.since_hunks, &self.since_keys),
        };
        Scoped { files: files.clone(), lines: lines.clone(), hunks: hunks.clone(), keys: keys.clone() }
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
        self.folded_viewed.clear();
        let diff = self.changes.read(cx).diff.clone();
        self.fold_viewed(&diff, cx);
    }

    /// New data for `changed`: reload the diff only if that scope is on screen,
    /// so scrolling the other one is not reset.
    pub(super) fn refresh_scope(&mut self, changed: DiffScope, cx: &mut Context<Self>) {
        if self.changes.read(cx).scope == changed {
            self.diff_stale = true;
            self.show_diff_if_seen(cx);
        }
        let counts = (self.uncommitted_diff.len(), self.branch_diff.len(), self.since_diff.len());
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
        let shown = crate::state::with_settings(|s| (s.changes_flat, s.changes_tests_apart));
        // Each in the order shown, and whether it was not: in order already, nothing is laid out again.
        fn ordered<T>(items: &mut Vec<T>, (flat, apart): (bool, bool), path: impl Fn(&T) -> (&str, bool)) -> bool {
            let paths: Vec<(&str, bool)> = items.iter().map(path).collect();
            let order = shown_order(&paths, flat, apart);
            if order.iter().copied().eq(0..paths.len()) {
                return false;
            }
            let mut taken: Vec<Option<T>> = std::mem::take(items).into_iter().map(Some).collect();
            *items = order.into_iter().filter_map(|ix| taken.get_mut(ix)?.take()).collect();
            true
        }
        let diffs = ordered(&mut self.uncommitted_diff, shown, |file| (file.path().as_ref(), file.is_test()))
            | ordered(&mut self.branch_diff, shown, |file| (file.path().as_ref(), file.is_test()))
            | ordered(&mut self.since_diff, shown, |file| (file.path().as_ref(), file.is_test()));
        // The panel's own list is of the same files, and is in the same order.
        let list = ordered(&mut self.files, shown, |file| (file.path.as_ref(), file.test));
        if list {
            self.side_selected = 0;
        }
        if diffs {
            self.diff_stale = true;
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
    /// The project's rules of what a test is changed: the changed files are
    /// marked again by them, and put in order so.
    pub fn tests_changed(&mut self, cx: &mut Context<Self>) {
        let tests = crate::test_files::of_root(&self.root);
        let mut changed = false;
        for files in [&mut self.uncommitted_diff, &mut self.branch_diff, &mut self.since_diff] {
            for file in files.iter_mut() {
                let test = tests.is_test(file.path());
                if file.is_test() != test {
                    *file = file.clone().with_test(test);
                    changed = true;
                }
            }
        }
        for file in &mut self.files {
            changed |= std::mem::replace(&mut file.test, tests.is_test(&file.path)) != file.test;
        }
        if changed {
            self.diff_stale = true;
            self.reorder_diffs(cx);
            self.show_diff_if_seen(cx);
            cx.notify();
        }
    }

    pub(super) fn show_diff_if_seen(&mut self, cx: &mut Context<Self>) {
        let seen = self.visible
            && self.tabs.iter().any(|t| matches!(t.kind, TabKind::Changes) && self.is_shown(t.id));
        if self.diff_stale && seen {
            self.diff_stale = false;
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
        let counts = (self.uncommitted_diff.len(), self.branch_diff.len(), self.since_diff.len());
        let Scoped { files, lines, hunks, keys } = self.scope_data(self.changes.read(cx).scope);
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
        if Arc::ptr_eq(&files, &self.tree_files) || *files == *self.tree_files {
            return;
        }
        // One list, shared by the tree, the finder and the lookups off the UI thread.
        *self.shared_files.write().unwrap() = files.clone();
        self.find_http_files(&files);
        // Class names for terminal links: `Profit` in output links to Profit.kt.
        gpui_cn::terminal::add_known_names(files.iter().filter_map(|f| {
            let name = f.rsplit('/').next()?;
            let stem = name.split('.').next()?;
            (stem.len() > 2 && stem.chars().next()?.is_ascii_uppercase()).then(|| stem.to_string())
        }));
        self.tree_files = files;
        self.check_kept(cx);
        let _ = self.mark_tree();
        self.tree_stale = true;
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
            self.amend = None;
        }
        cx.emit(TaskEvent::Changed);
        cx.notify();
    }
}
