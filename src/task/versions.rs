//! File history: a file's versions through its renames, and what the one
//! chosen changed in that file alone; the whole commit is a click away.

use super::*;
use gpui_kit::component::scroll::Scrollbar;

/// The versions read at first, and four times as many with each "older".
const FIRST: usize = 500;

pub(crate) struct VersionsView {
    root: PathBuf,
    /// The file's name now, from the worktree's root.
    pub(super) path: String,
    task: WeakEntity<TaskView>,
    versions: Rc<Vec<git::FileVersion>>,
    /// The versions' rows; what is not committed is one too.
    pub(super) rows: Rc<Vec<git::Commit>>,
    pub(super) selected: Option<usize>,
    /// Another one chosen with it: the diff is of both.
    pub(super) span: Option<Span>,
    /// What there is to say in place of a diff, or beside it.
    pub(super) told: Option<SharedString>,
    /// The diff was not read, git did not answer: asked again at the next refresh.
    unread: bool,
    pub(super) diff: Entity<DiffState>,
    scroll: UniformListScrollHandle,
    limit: usize,
    /// HEAD and the file on the disk as last seen: other ones read it again.
    known: Option<Seen>,
    /// Read when drawn: a tab behind another costs nothing.
    stale: bool,
    loaded: bool,
    /// There may be versions older than those read.
    more: bool,
    /// Git did not answer: asked again at the next refresh.
    failed: bool,
    _load: Task<()>,
    _show: Task<()>,
    _whitespace: Subscription,
}

/// The other end of what is chosen, from `selected`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Span {
    pub(super) at: usize,
    /// All the versions from one to the other, what they changed summed up; else the two, one against the other.
    pub(super) together: bool,
}

/// HEAD, and the file's time and size (none: it is gone).
type Seen = (String, Option<(u128, u64)>);

impl VersionsView {
    fn new(root: PathBuf, path: String, task: WeakEntity<TaskView>, cx: &mut Context<Self>) -> Self {
        let mode = if crate::state::with_settings(|s| s.diff_unified) { DiffMode::Unified } else { DiffMode::Split };
        let diff = cx.new(|cx| DiffState::new([], cx).with_mode(mode).with_file_frames(crate::style::look().plates));
        cx.observe(&diff, |_, _, cx| cx.notify()).detach();
        let _whitespace = cx.observe_global::<DiffWhitespace>(|this: &mut Self, cx| {
            this.show(cx);
        });
        Self {
            root,
            path,
            task,
            versions: Rc::default(),
            rows: Rc::default(),
            selected: None,
            span: None,
            told: None,
            unread: false,
            diff,
            scroll: UniformListScrollHandle::new(),
            limit: FIRST,
            known: None,
            stale: true,
            loaded: false,
            more: false,
            failed: false,
            _load: Task::ready(()),
            _show: Task::ready(()),
            _whitespace,
        }
    }

    fn sync(&mut self, seen: Seen, cx: &mut Context<Self>) {
        if self.failed || self.known.as_ref() != Some(&seen) {
            self.known = Some(seen);
            self.stale = true;
            cx.notify();
        } else if self.unread {
            self.show(cx);
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        // Not failed while it is asked again: a slow answer is waited for, not asked for anew at each refresh.
        (self.stale, self.failed) = (false, false);
        let (root, path, limit) = (self.root.clone(), self.path.clone(), self.limit);
        self._load = cx.spawn(async move |this, cx| {
            let versions = cx.background_spawn(async move { git::file_versions(&root, &path, limit) }).await;
            let _ = this.update(cx, |this, cx| match versions {
                Some(versions) => this.set_versions(versions, cx),
                // What was read before stays.
                None => {
                    this.failed = true;
                    cx.notify();
                }
            });
        });
    }

    fn set_versions(&mut self, git::FileVersions { list: versions, more }: git::FileVersions, cx: &mut Context<Self>) {
        (self.more, self.failed) = (more, false);
        let hash = |v: &git::FileVersion| v.commit.as_ref().map(|c| c.hash.clone());
        // The one read stays the one shown.
        let shown = self.selected.and_then(|ix| self.versions.get(ix)).map(hash);
        let other = self.span.and_then(|span| Some((hash(self.versions.get(span.at)?), span.together)));
        self.rows = Rc::new(versions.iter().map(|v| v.commit.clone().unwrap_or_else(not_committed)).collect());
        self.versions = Rc::new(versions);
        self.loaded = true;
        let find = |wanted: &Option<String>| self.versions.iter().position(|v| hash(v) == *wanted);
        let kept = shown.as_ref().and_then(find);
        let span = other.as_ref().filter(|_| kept.is_some()).and_then(|(other, together)| Some(Span { at: find(other)?, together: *together }));
        let whole = kept.is_some() && span.is_some() == other.is_some();
        self.selected = kept.or((!self.versions.is_empty()).then_some(0));
        self.span = span;
        // Commits' diffs do not change; the worktree's does.
        let of_worktree = [self.selected, span.map(|s| s.at)].into_iter().flatten().any(|ix| self.versions[ix].commit.is_none());
        if self.selected.is_none() {
            self.diff.update(cx, |d, cx| d.set_files(Vec::new(), cx));
        } else if !whole || of_worktree {
            self.show(cx);
        }
        cx.notify();
    }

    /// A click: that version alone. With Shift, all from the one chosen before to it, summed up; with Cmd (Ctrl),
    /// the two against each other.
    fn choose(&mut self, ix: usize, together: bool, pair: bool, cx: &mut Context<Self>) {
        let chosen = match self.selected {
            Some(first) if together || pair => (Some(first), (first != ix).then_some(Span { at: ix, together })),
            _ => (Some(ix), None),
        };
        if (self.selected, self.span) != chosen {
            (self.selected, self.span) = chosen;
            self.show(cx);
            cx.notify();
        }
    }

    /// The older and the newer of the two ends chosen: the list is newest first.
    fn ends(&self) -> Option<(&git::FileVersion, &git::FileVersion, Span)> {
        let (first, span) = (self.selected?, self.span?);
        Some((self.versions.get(first.max(span.at))?, self.versions.get(first.min(span.at))?, span))
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        let ends = self.ends().map(|(older, newer, span)| (older.clone(), newer.clone(), span.together));
        let Some(version) = ends.as_ref().map(|(_, newer, _)| newer.clone()).or_else(|| self.versions.get(self.selected?).cloned()) else { return };
        // Versions of parallel branches may not all be in the diff of the two ends: counted, to be told.
        let taken = ends.as_ref().filter(|(.., together)| *together).and_then(|_| {
            let (first, at) = (self.selected?, self.span?.at);
            Some((self.versions.clone(), first.min(at)..first.max(at) + 1))
        });
        let taken = taken.map(|(all, range)| (all[range.clone()].to_vec(), all[..range.start].iter().chain(&all[range.end..]).cloned().collect::<Vec<_>>()));
        let renamed = match &ends {
            Some((older, newer, together)) => (if *together { &older.before } else { &older.path }) != &newer.path,
            None => version.before != version.path,
        };
        self.unread = false;
        let root = self.root.clone();
        self._show = cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let patch = match &ends {
                        Some((older, newer, together)) => git::file_span_patch(&root, older, newer, *together)?,
                        None => git::file_version_patch(&root, &version)?,
                    };
                    let aside = match &taken {
                        Some((taken, others)) => git::span_misses(&root, taken, others)?,
                        None => git::Misses::default(),
                    };
                    Some((with_languages(DiffFile::parse(&patch).unwrap_or_default(), &root), aside))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let (files, told) = match read {
                    Some((files, aside)) => {
                        let told = match files.is_empty() {
                            true if renamed => Some("Only its name differs.".into()),
                            true => Some("Nothing differs.".into()),
                            false => beside(aside),
                        };
                        (files, told)
                    }
                    None => {
                        this.unread = true;
                        (Vec::new(), Some("Not read: git did not answer.".into()))
                    }
                };
                this.told = told;
                this.diff.update(cx, |d, cx| d.set_files(files, cx));
                cx.notify();
            });
        });
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (rows, selected, span, owner) = (self.rows.clone(), self.selected, self.span, cx.weak_entity());
        let commits = self.versions.iter().filter(|v| v.commit.is_some()).count();
        v_flex()
            .w(relative(0.35))
            .min_w(px(200.))
            .max_w(px(340.))
            .h_full()
            .flex_none()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .justify_between()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(match commits {
                        _ if self.failed => "Not read: git did not answer".to_string(),
                        _ if !self.loaded => "Reading…".to_string(),
                        0 => "No commits of this file".to_string(),
                        1 => "1 commit".to_string(),
                        n => format!("{n} commits"),
                    })
                    .when(self.more, |row| {
                        row.child(Button::new("older-versions").xsmall().ghost().label("older…").tooltip("Reads further back").on_click(cx.listener(|this, _, _, cx| {
                            this.limit *= 4;
                            this.stale = true;
                            cx.notify();
                        })))
                    }),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list("versions", rows.len(), move |range, _, cx| {
                            range
                                .map(|ix| {
                                    let (commit, owner) = (&rows[ix], owner.clone());
                                    let row = crate::history::commit_row(ix, commit, chosen(ix, selected, span), move |event, cx| {
                                        let keys = event.modifiers();
                                        let (together, pair) = (keys.shift, keys.secondary(cx));
                                        let _ = owner.update(cx, |this, cx| this.choose(ix, together, pair, cx));
                                    }, cx);
                                    let row = if commit.hash.is_empty() { row } else { crate::history::commit_menu(ix, commit, row) };
                                    div().id(("version", ix)).test_support().w_full().child(row).into_any_element()
                                })
                                .collect()
                        })
                        .size_full()
                        .track_scroll(&self.scroll),
                    )
                    .child(Scrollbar::vertical(&self.scroll)),
            )
            .when(self.versions.len() > 1, |list| {
                let pair = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
                list.child(
                    div()
                        .px_3()
                        .py_1()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("Shift+click: several versions together. {pair}+click: compare two.")),
                )
            })
    }

    fn render_head(&self, version: &git::FileVersion, cx: &mut Context<Self>) -> AnyElement {
        let mode = self.diff.read(cx).mode();
        let muted = cx.theme().muted_foreground;
        let ends = self.ends();
        let (subject, meta) = if let Some((older, newer, span)) = ends {
            let name = |v: &git::FileVersion| v.commit.as_ref().map_or("not committed".to_string(), |c| c.short.clone());
            let told = format!("{} → {}", name(older), name(newer));
            if span.together {
                let count = self.selected.unwrap_or(0).abs_diff(span.at) + 1;
                (format!("{told} · {count} versions together"), "The file before the oldest of them against the file after the newest".to_string())
            } else {
                (told, "The older version against the newer".to_string())
            }
        } else {
            match &version.commit {
                Some(c) => (c.subject.clone(), format!("{} · {} · {} · {}", c.short, c.author, c.date, c.when())),
                None => ("Not committed".to_string(), "What the file has that the last commit has not".to_string()),
            }
        };
        let (before, path) = match ends {
            Some((older, newer, span)) => (if span.together { &older.before } else { &older.path }, &newer.path),
            None => (&version.before, &version.path),
        };
        let named = if before != path {
            Some(format!("{before} → {path}"))
        } else {
            (*path != self.path).then(|| format!("then {path}"))
        };
        v_flex()
            .px_3()
            .py_2()
            .gap_0p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().font_semibold().child(crate::copying::text("version-subject", subject)))
            .child(div().min_w_0().truncate().text_xs().text_color(muted).child(crate::copying::text("version-meta", meta)))
            .children(named.map(|named| div().min_w_0().truncate().text_xs().text_color(muted).child(crate::copying::text("version-name", named))))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_1()
                    .ml(px(-6.))
                    .when_some(version.commit.as_ref().filter(|_| ends.is_none()), |row, commit| {
                        let (task, hash) = (self.task.clone(), commit.hash.clone());
                        row.child(Button::new("version-commit").xsmall().ghost().label("Show commit").tooltip("All that this commit changed, in History").on_click(move |_, window, cx| {
                            let _ = task.update(cx, |t, cx| t.show_commit(&hash, window, cx));
                        }))
                        // By another name then, git has nothing of it to compare the file with.
                        .when(version.path == self.path, |row| {
                            let (task, hash, path) = (self.task.clone(), commit.hash.clone(), self.path.clone());
                            row.child(Button::new("version-compare").xsmall().ghost().label("Compare with now").tooltip("This version against the file as it is").on_click(move |_, window, cx| {
                                let _ = task.update(cx, |t, cx| t.compare_with(hash.clone(), Some(path.clone()), window, cx));
                            }))
                        })
                    })
                    .children([("version-split", "Split", DiffMode::Split), ("version-unified", "Unified", DiffMode::Unified)].map(|(id, label, to)| {
                        let diff = self.diff.clone();
                        Button::new(id).xsmall().ghost().label(label).selected(mode == to).on_click(move |_, _, cx| {
                            // The one choice of mode, as the Changes tab's buttons make it.
                            let mut settings = crate::state::settings();
                            settings.diff_unified = to == DiffMode::Unified;
                            crate::state::set_settings(settings);
                            diff.update(cx, |d, cx| d.set_mode(to, cx));
                        })
                    }))
                    .child(whitespace_button("version-whitespace").xsmall()),
            )
            .into_any_element()
    }
}

/// Versions together, made on parallel branches: what the diff has otherwise than chosen.
fn beside(git::Misses { left_out, beside, undone }: git::Misses) -> Option<SharedString> {
    let versions = |n: usize| if n == 1 { "1 version".to_string() } else { format!("{n} versions") };
    let told: Vec<String> = [(left_out, "chosen but not in this diff"), (beside, "in it but not chosen"), (undone, "taken back by it")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{} {what}", versions(n)))
        .collect();
    (!told.is_empty()).then(|| format!("Made on parallel branches: {}.", told.join(", ")).into())
}

/// Whether the row at `ix` is one of those chosen.
fn chosen(ix: usize, selected: Option<usize>, span: Option<Span>) -> bool {
    match (selected, span) {
        (Some(first), Some(Span { at, together: true })) => (first.min(at)..=first.max(at)).contains(&ix),
        (Some(first), Some(Span { at, .. })) => ix == first || ix == at,
        (first, _) => first == Some(ix),
    }
}

/// The row of what is not committed, of a commit's height.
fn not_committed() -> git::Commit {
    git::Commit {
        hash: String::new(),
        short: String::new(),
        author: "in the worktree".into(),
        date: String::new(),
        time: 0,
        subject: "Not committed".into(),
        refs: String::new(),
        merge: false,
    }
}

impl Render for VersionsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.stale {
            self.load(cx);
        }
        let version = self.selected.and_then(|ix| self.versions.get(ix)).cloned();
        // What is not committed is on the disk, not in git.
        let on_disk = self.ends().map(|(_, newer, _)| newer).or(version.as_ref()).is_some_and(|v| v.commit.is_none());
        let told = self.told.clone().filter(|_| version.is_some());
        let root = self.root.clone();
        h_flex().size_full().child(self.render_list(cx)).child(
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .children(version.map(|version| self.render_head(&version, cx)))
                .when_some(told, |view, told| view.child(div().id("versions-told").test_support().px_3().py_2().text_sm().text_color(cx.theme().muted_foreground).child(told)))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .when(crate::style::look().plates, |diff| diff.bg(crate::theme::air_ground(cx)).px(px(12.)).pt(px(8.)))
                        .child(
                            marked(Diff::new(&self.diff))
                                .binary_content(move |file, split, window, cx| crate::image_diff::render(file, split, &root, on_disk, window, cx))
                                .line_number(true)
                                .soft_wrap(true)
                                .code_font_size(crate::zoom::size(crate::zoom::Kind::Changes, cx)),
                        ),
                ),
        )
    }
}

impl TaskView {
    /// The versions of the file in the editor.
    pub fn open_file_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(TabKind::File(file)) = self.focused_ix().map(|ix| &self.tabs[ix].kind) else { return };
        let Some(path) = self.rel(&file.read(cx).path) else {
            return window.push_notification(Notification::info("The file is outside this task's worktree: there is no history of it here."), cx);
        };
        self.show_file_history(path, window, cx)
    }

    /// The versions of the file at `path` (from the worktree's root), in a tab: the one it has, or a new one.
    pub(super) fn show_file_history(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(&t.kind, TabKind::Versions(view) if view.read(cx).path == path)) {
            return self.activate(ix, window, cx);
        }
        let label = format!("{} · history", path.rsplit('/').next().unwrap_or(&path));
        let (root, task) = (self.root.clone(), cx.weak_entity());
        let view = cx.new(|cx| VersionsView::new(root, path, task, cx));
        self.place_tab(TabItem::new(label, TabKind::Versions(view)), OpenAs::Kept, window, cx);
    }

    /// The histories open, each with its file.
    pub(super) fn versions_open(&self, cx: &App) -> (Vec<WeakEntity<VersionsView>>, Vec<PathBuf>) {
        self.tabs
            .iter()
            .filter_map(|tab| match &tab.kind {
                TabKind::Versions(view) => Some((view.downgrade(), self.root.join(&view.read(cx).path))),
                _ => None,
            })
            .unzip()
    }

    /// At each refresh git answered: a history whose file or HEAD is another one now is read again.
    pub(super) fn sync_versions(&mut self, open: Vec<WeakEntity<VersionsView>>, stats: Vec<Option<(u128, u64)>>, cx: &mut Context<Self>) {
        for (view, stat) in open.iter().zip(stats) {
            let seen = (self.branch_info.last_hash.clone(), stat);
            let _ = view.update(cx, |view, cx| view.sync(seen, cx));
        }
    }
}
