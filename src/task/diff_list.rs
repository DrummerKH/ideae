//! Diffs as the panels show them: a patch parsed off the UI thread, the changed files' list beside a diff and
//! its order, marks and colors of a change, a diff in a tab or a dialog.

use super::*;

/// A `git diff` as the panels need it, made off the UI thread.
pub(super) struct ParsedPatch {
    pub(super) files: Vec<DiffFile>,
    pub(super) first_lines: HashMap<String, u32>,
    pub(super) hashes: HashMap<String, u64>,
    pub(super) hunks: Vec<git::Hunk>,
    /// Files with a conflict left in them, and its line.
    pub(super) marked: Vec<(String, u32)>,
    /// The rules its files were told tests' and translations' by: others by
    /// the time it is applied (a team's file read meanwhile), they are told again.
    pub(super) tests: std::sync::Arc<crate::file_kinds::FileKinds>,
}

/// Lines down a tree's rows, one for each folder a row is in, at the middle of that folder's chevron: how deep a row
/// is, seen. `first` is the first chevron's middle from the row's left, `step` a level's indent; `top` and `bottom` how
/// far the row's own room reaches past the element the lines are put in.
pub(super) fn tree_guides(depth: usize, first: f32, step: f32, top: Pixels, bottom: Pixels, cx: &App) -> impl Iterator<Item = Div> {
    // Of the text's brightness, faint: there to follow, not to read.
    let color = cx.theme().muted_foreground.opacity(0.22);
    (0..depth).map(move |level| div().absolute().left(px(first + step * level as f32)).top(-top).bottom(-bottom).w(px(1.)).bg(color))
}

pub(super) fn text_hash(text: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Parses `patch` unless it is the one seen last (`seen`, its hash).
pub(super) fn parse_patch(patch: String, seen: &mut u64, root: &std::path::Path) -> Option<ParsedPatch> {
    let hash = text_hash(&patch);
    if std::mem::replace(seen, hash) == hash {
        return None;
    }
    let files = DiffFile::parse(&patch).inspect_err(|error| eprintln!("diff parse: {error}")).ok()?;
    let tests = crate::file_kinds::of_root(root);
    Some(ParsedPatch {
        first_lines: git::first_changed_lines(&patch),
        hashes: file_patch_hashes(&patch),
        hunks: git::hunks(&patch),
        marked: git::conflict_marked(&patch),
        files: marked_by(files, &tests),
        tests,
    })
}

/// Each file's part of a `git diff`, hashed, by its path after the change.
pub(super) fn file_patch_hashes(patch: &str) -> HashMap<String, u64> {
    use std::hash::{Hash as _, Hasher as _};
    let mut out = HashMap::new();
    let mut current: Option<(String, std::collections::hash_map::DefaultHasher)> = None;
    for line in patch.lines() {
        if let Some(header) = line.strip_prefix("diff --git ") {
            if let Some((path, hasher)) = current.take() {
                out.insert(path, hasher.finish());
            }
            // "a/x b/x": the path after " b/".
            let path = header.rsplit_once(" b/").map_or(header, |(_, b)| b).to_string();
            current = Some((path, std::collections::hash_map::DefaultHasher::new()));
        } else if let Some((_, hasher)) = current.as_mut() {
            line.hash(hasher);
        }
    }
    if let Some((path, hasher)) = current {
        out.insert(path, hasher.finish());
    }
    out
}

/// A glyph and its color for the agent status, if it has one to show.
pub fn status_glyph(status: &crate::agent::AgentStatus, cx: &App) -> Option<(&'static str, Hsla)> {
    use crate::agent::AgentStatus::*;
    let signals = crate::theme::signals(cx);
    let color = match status {
        Unknown => return None,
        Idle | Exited => signals.idle,
        Working => signals.working,
        NeedsInput(_) => signals.asks,
        Done => signals.good,
    };
    Some((status_sign(status)?, color))
}

/// The sign of an agent's status, without its color.
pub fn status_sign(status: &crate::agent::AgentStatus) -> Option<&'static str> {
    use crate::agent::AgentStatus::*;
    Some(match status {
        Unknown => return None,
        Idle => "○",
        Working => "●",
        NeedsInput(_) => "!",
        Done => "✓",
        Exited => "×",
    })
}

/// Highlights diffs with the editor's language table, which knows more
/// (Kotlin aliases, XML, Gradle, properties) than the diff's own detection.
/// Diffs leave whitespace out, or not: set, and every diff on screen is read again.
pub struct DiffWhitespace;

impl gpui::Global for DiffWhitespace {}

pub fn set_ignore_whitespace(on: bool, cx: &mut App) {
    let mut settings = crate::state::settings();
    settings.diff_ignore_whitespace = on;
    crate::state::set_settings(settings);
    cx.set_global(DiffWhitespace);
}

/// The switch next to Split and Unified, one choice for every diff.
pub fn whitespace_button(id: &'static str) -> Button {
    let on = crate::state::with_settings(|s| s.diff_ignore_whitespace);
    Button::new(id)
        .small()
        .ghost()
        .label("Ignore whitespace")
        .tooltip("Leave out changes of spaces, tabs, line endings and blank lines")
        .selected(on)
        .on_click(move |_, _, cx| set_ignore_whitespace(!on, cx))
}

/// The colors changes are marked in: by the editor's line numbers, and by a
/// diff's.
pub const CHANGE_ADDED: Hsla = Hsla { h: 0.33, s: 0.6, l: 0.45, a: 1. };

pub const CHANGE_CHANGED: Hsla = Hsla { h: 0.58, s: 0.7, l: 0.55, a: 1. };

pub const CHANGE_REMOVED: Hsla = Hsla { h: 0.0, s: 0.7, l: 0.55, a: 1. };

/// Air: the tint of a diff's added lines and words, a deeper and duller green
/// than their mark's: #2A352F on a dark gray ground at the usual 12 %, #294436
/// for the words changed.
pub const CHANGE_ADDED_FILL: Hsla = Hsla { h: 0.409, s: 0.57, l: 0.316, a: 1. };

/// Air: the tint of removed lines and words, a red as deep and dull.
pub const CHANGE_REMOVED_FILL: Hsla = Hsla { h: 0.0, s: 0.57, l: 0.316, a: 1. };

/// A diff's changed lines tinted as strongly as Settings says. Air marks them as the editor does too, a bar
/// of their color by the line numbers, and tints them deeper.
pub fn marked(diff: Diff) -> Diff {
    use gpui_kit::component::diff::DiffChangeIndicator;
    let fill = crate::state::with_settings(|s| s.diff_fill);
    let diff = diff
        .change_background(fill > 0)
        .change_tint(fill as f32 / 100.)
        // A test file's mark after its name, as in the list of files.
        .render_header_title_suffix(|file, _, cx| h_flex().children(kind_mark(kind_of(file), cx.theme().muted_foreground)));
    match crate::style::look().change_bars {
        true => diff.change_indicator(DiffChangeIndicator::Bars).change_colors(CHANGE_ADDED, CHANGE_REMOVED).change_fills(CHANGE_ADDED_FILL, CHANGE_REMOVED_FILL),
        false => diff,
    }
}

/// The switch for the column of a diff's files, one choice for every diff.
pub fn files_button(id: &'static str) -> Button {
    let on = crate::state::with_settings(|s| s.diff_files);
    Button::new(id).small().ghost().icon(gpui_kit::assets::IconName::PanelLeft).tooltip("The changed files beside the diff; a click goes to one").selected(on).on_click(move |_, _, cx| {
        let mut settings = crate::state::settings();
        settings.diff_files = !on;
        crate::state::set_settings(settings);
        cx.refresh_windows();
    })
}

thread_local! {
    /// The tree of each list's files, made again when its diff gets other files.
    static FILE_TREES: std::cell::RefCell<HashMap<&'static str, (usize, Rc<Vec<ChangeNode>>)>> = std::cell::RefCell::default();
    /// Folders folded, by list and path; a few at most.
    static FOLDED: std::cell::RefCell<HashSet<(&'static str, String)>> = std::cell::RefCell::default();
    /// Each list's scroll, following the file read in its diff; dropped with the diff.
    static FOLLOWED: std::cell::RefCell<HashMap<(&'static str, EntityId), Followed>> = std::cell::RefCell::default();
}

/// A file list's scroll and the file it last followed.
struct Followed {
    list: UniformListScrollHandle,
    diff: WeakEntity<DiffState>,
    top: Option<SharedString>,
    /// When a row was clicked: the file it brings is in view already.
    picked: Option<std::time::Instant>,
}

/// The height of a row of the file list.
const FILE_ROW: f32 = 24.;

/// The row of the file being read is kept in the middle third of the list:
/// once out of it, the rows to put above it so it is on that third's edge;
/// `None` while it is in it, or when the list has no scroll.
pub(super) fn rows_above(ix: usize, count: usize, scroll_top: f32, view: f32, row: f32) -> Option<usize> {
    if view <= 0. || row <= 0. || count as f32 * row <= view {
        return None;
    }
    let y = ix as f32 * row - scroll_top;
    let (lo, hi) = (view / 3., view * 2. / 3.);
    if y < lo {
        Some((lo / row).ceil() as usize)
    } else if y + row > hi {
        Some(((hi - row) / row).floor().max(0.) as usize)
    } else {
        None
    }
}

/// The diff, with its files as a tree in a column beside it when that is
/// on: folders that fold, each file with its counts; the one being read lit
/// (the cursor's, else the one at the top of the view), a click goes to it. The column's width is dragged.
pub fn with_file_list(diff: &Entity<DiffState>, id: &'static str, body: impl IntoElement, cx: &App) -> AnyElement {
    if !crate::state::with_settings(|s| s.diff_files) {
        return body.into_any_element();
    }
    let state = diff.read(cx);
    let files = state.files();
    let (flat, apart) = shown_settings();
    let print = files.as_ptr() as usize ^ files.len() ^ (usize::from(flat) << 1) ^ (apart.bits() << 2);
    let tree = FILE_TREES.with_borrow_mut(|trees| match trees.get(id) {
        Some((seen, tree)) if *seen == print => tree.clone(),
        _ => {
            let paths: Vec<Shown> = files.iter().enumerate().map(|(ix, f)| (ix, f.path().as_ref(), kind_of(f))).collect();
            let tree = Rc::new(changes_shown(&paths));
            trees.insert(id, (print, tree.clone()));
            tree
        }
    });
    // Each node's group: the kind of the heading above it.
    let groups: Rc<Vec<Kind>> = Rc::new(
        tree.iter()
            .scan(Kind::Code, |group, node| {
                if let ChangeNode::Apart { kind, .. } = node {
                    *group = *kind;
                }
                Some(*group)
            })
            .collect(),
    );
    let rows: Rc<Vec<usize>> = Rc::new(FOLDED.with_borrow(|folded| {
        let mut hidden: Option<String> = None;
        // Under a folded heading, every row to the next one; a folder is folded in its group alone.
        let (mut under_folded, mut group) = (false, Kind::Code);
        (0..tree.len())
            .filter(|&i| {
                let path = match &tree[i] {
                    ChangeNode::Dir { path, .. } => path.as_str(),
                    ChangeNode::File { ix, .. } => files.get(*ix).map_or("", |f| f.path().as_ref()),
                    ChangeNode::Apart { kind, .. } => {
                        (under_folded, group, hidden) = (apart_folded(*kind), *kind, None);
                        return true;
                    }
                };
                if under_folded {
                    return false;
                }
                if hidden.as_deref().is_some_and(|dir| path.starts_with(dir) && path[dir.len()..].starts_with('/')) {
                    return false;
                }
                hidden = None;
                if let ChangeNode::Dir { path, .. } = &tree[i]
                    && folded.contains(&(id, folded_key(group, path)))
                {
                    hidden = Some(path.clone());
                }
                true
            })
            .collect()
    }));
    // The cursor's file while it is in view, else the one at the top.
    let top = state.file_at_hand();
    // The file read is kept in view as the diff scrolls; a click on a row moves nothing here.
    let scroll = FOLLOWED.with_borrow_mut(|all| {
        let key = (id, diff.entity_id());
        if !all.contains_key(&key) {
            all.retain(|_, f| f.diff.upgrade().is_some());
        }
        let f = all.entry(key).or_insert_with(|| Followed { list: UniformListScrollHandle::new(), diff: diff.downgrade(), top: None, picked: None });
        if f.top != top {
            f.top = top.clone();
            let by_hand = f.picked.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500));
            let row = top.as_ref().and_then(|top| rows.iter().position(|&i| matches!(&tree[i], ChangeNode::File { ix, .. } if files.get(*ix).is_some_and(|f| f.path() == top))));
            if let (false, Some(row)) = (by_hand, row) {
                let base = f.list.0.borrow().base_handle.clone();
                let view = f32::from(base.bounds().size.height);
                if let Some(above) = rows_above(row, rows.len(), -f32::from(base.offset().y), view, FILE_ROW) {
                    f.list.scroll_to_item_strict_with_offset(row, ScrollStrategy::Top, above);
                }
            }
        }
        f.list.clone()
    });
    let (muted, accent, green, red) = (cx.theme().muted_foreground, cx.theme().accent, cx.theme().green, cx.theme().red);
    let list = {
        let diff = diff.clone();
        uniform_list(id, rows.len(), move |range, _, cx| {
            let files = diff.read(cx).files();
            range
                .filter_map(|r| rows.get(r).map(|&i| (r, &tree[i])))
                .map(|(r, node)| {
                    let row = h_flex().id(r).w_full().overflow_hidden().px_2().h(px(FILE_ROW)).gap_1().text_sm().cursor_pointer().hover(|row| row.bg(accent.opacity(0.6)));
                    match node {
                        ChangeNode::Apart { kind, count } => {
                            let kind = *kind;
                            row.child(apart_heading(kind, *count, muted))
                                .on_click(move |_, _, cx| {
                                    toggle_apart_folded(kind);
                                    cx.refresh_windows();
                                })
                                .into_any_element()
                        }
                        ChangeNode::Dir { path, label, depth } => {
                            let group = rows.get(r).and_then(|&i| groups.get(i)).copied().unwrap_or_default();
                            let key = (id, folded_key(group, path));
                            let folded = FOLDED.with_borrow(|f| f.contains(&key));
                            row.pl(px(8. + 12. * *depth as f32))
                                .text_color(muted)
                                .child(div().flex_shrink_0().w(px(10.)).child(if folded { "▸" } else { "▾" }))
                                .child(div().min_w_0().truncate().child(label.clone()))
                                .on_click(move |_, window, _| {
                                    FOLDED.with_borrow_mut(|f| {
                                        if !f.remove(&key) {
                                            f.insert(key.clone());
                                        }
                                    });
                                    window.refresh();
                                })
                                .into_any_element()
                        }
                        ChangeNode::File { ix, depth } => {
                            let Some(file) = files.get(*ix) else { return div().into_any_element() };
                            let path = file.path().clone();
                            let name = path.rsplit('/').next().unwrap_or_default().to_string();
                            let target = diff.clone();
                            row.test_support()
                                .pl(px(8. + 12. * *depth as f32 + 11.))
                                .when(top.as_ref() == Some(&path), |row| row.bg(accent))
                                .child(div().min_w_0().flex_shrink_0().max_w_full().truncate().child(name))
                                .children(kind_mark(kind_of(file), muted))
                                .child(div().min_w_0().flex_1().truncate().text_xs().text_color(muted).children(folder_shown(&path)))
                                .child(div().flex_shrink_0().text_xs().text_color(green).child(format!("+{}", file.additions())))
                                .child(div().flex_shrink_0().text_xs().text_color(red).child(format!("−{}", file.deletions())))
                                .on_click(move |_, _, cx| {
                                    FOLLOWED.with_borrow_mut(|all| {
                                        if let Some(f) = all.get_mut(&(id, target.entity_id())) {
                                            f.picked = Some(std::time::Instant::now());
                                        }
                                    });
                                    target.update(cx, |d, cx| d.scroll_to_file(&path, cx))
                                })
                                .into_any_element()
                        }
                    }
                })
                .collect()
        })
        .size_full()
        .track_scroll(&scroll)
    };
    let width = px(crate::state::with_settings(|s| s.diff_files_width).clamp(120., 600.));
    gpui_kit::component::resizable::h_resizable(SharedString::from(format!("{id}-split")))
        .on_resize(|state, _, cx| {
            let Some(width) = state.read(cx).sizes().first().copied() else { return };
            let mut settings = crate::state::settings();
            settings.diff_files_width = f32::from(width);
            crate::state::set_settings(settings);
        })
        .child(
            gpui_kit::component::resizable::resizable_panel()
                .size(width)
                .size_range(px(120.)..px(600.))
                .fixed()
                // Where the list is, and how much of it is above and below.
                .child(div().relative().size_full().overflow_hidden().child(list).child(gpui_kit::component::scroll::Scrollbar::vertical(&scroll))),
        )
        .child(gpui_kit::component::resizable::resizable_panel().child(div().size_full().min_w_0().child(body)))
        .into_any_element()
}

/// Collapse all and Expand all, as the Changes tab has them.
pub fn fold_buttons(diff: &Entity<DiffState>, prefix: &'static str, cx: &App) -> [Button; 2] {
    [("collapse-all", "Collapse all", FOLD_MARKS[0], true, "Every file to its header"), ("expand-all", "Expand all", FOLD_MARKS[1], false, "Every file open")].map(|(id, label, mark, folded, tip)| {
        let diff = diff.clone();
        marked_button(Button::new(SharedString::from(format!("{prefix}-{id}"))).small().ghost(), label, mark, tip, cx).on_click(move |_, _, cx| {
            diff.update(cx, |d, cx| d.set_all_files_collapsed(folded, cx));
        })
    })
}

/// The marks of Collapse all and Expand all.
pub const FOLD_MARKS: [&str; 2] = ["side-icons/chevrons-down-up.svg", "side-icons/chevrons-up-down.svg"];

/// A button that has a mark: the mark where the style shows icons, its word in the tooltip; else the word.
pub fn marked_button(button: Button, label: &str, mark: &'static str, tip: &str, cx: &App) -> Button {
    match crate::style::look().icons {
        true => button.child(svg().path(mark).size(px(14.)).text_color(crate::theme::air_ink(cx))).tooltip(format!("{label}: {}", lower_first(tip))),
        false => button.label(label.to_string()).tooltip(tip.to_string()),
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_lowercase().chain(chars).collect()).unwrap_or_default()
}

/// What a diff tab shows, read again when whitespace is shown or left out:
/// the title, then the patch.
pub type DiffSource = std::sync::Arc<dyn Fn() -> (String, String) + Send + Sync>;

/// A diff of its own in a tab: the worktree against a commit or a branch, a stash.
pub struct DiffTab {
    what: SharedString,
    /// The repository: an image's versions are read from it.
    root: PathBuf,
    pub(super) diff: Entity<DiffState>,
    source: DiffSource,
    _reload: Option<Task<()>>,
    /// Held: a global's observer is dropped only when the global changes next.
    _whitespace: gpui_kit::Subscription,
}

impl DiffTab {
    pub fn reorder_handle(&self) -> Option<Entity<DiffState>> {
        Some(self.diff.clone())
    }

    pub fn new(what: String, root: PathBuf, files: Vec<DiffFile>, source: DiffSource, cx: &mut Context<Self>) -> Self {
        // As the Changes tab shows diffs: in the mode chosen there.
        let mode = if crate::state::with_settings(|s| s.diff_unified) { DiffMode::Unified } else { DiffMode::Split };
        let _whitespace = cx.observe_global::<DiffWhitespace>(|this, cx| this.reload(cx));
        let plates = crate::style::look().plates;
        Self { what: what.into(), root, diff: cx.new(|cx| DiffState::new(files, cx).with_mode(mode).with_file_marks(true).with_file_frames(plates)), source, _reload: None, _whitespace }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        self._reload = Some(cx.spawn(async move |this, cx| {
            let root = this.read_with(cx, |this, _| this.root.clone()).unwrap_or_default();
            let (what, files) = cx.background_spawn(async move { read_source(&source, &root) }).await;
            let _ = this.update(cx, |this, cx| {
                this.what = what.into();
                this.diff.update(cx, |d, cx| d.set_files(files, cx));
                cx.notify();
            });
        }));
    }
}

pub fn read_source(source: &DiffSource, root: &std::path::Path) -> (String, Vec<DiffFile>) {
    let (what, patch) = source();
    (what, DiffFile::parse(&patch).map(|files| with_languages(files, root)).unwrap_or_default())
}

impl Render for DiffTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.diff.read(cx).mode();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(files_button("diff-files"))
                    .children([("diff-split", "Split", DiffMode::Split), ("diff-unified", "Unified", DiffMode::Unified)].map(|(id, label, to)| {
                        let diff = self.diff.clone();
                        Button::new(id).small().ghost().label(label).selected(mode == to).on_click(move |_, _, cx| {
                            // The one choice of mode, as the Changes tab's buttons make it.
                            let mut settings = crate::state::settings();
                            settings.diff_unified = to == DiffMode::Unified;
                            crate::state::set_settings(settings);
                            diff.update(cx, |d, cx| d.set_mode(to, cx));
                        })
                    }))
                    .child(whitespace_button("diff-whitespace"))
                    .children(fold_buttons(&self.diff, "diff", cx))
                    .child(div().pl_2().min_w_0().truncate().text_sm().text_color(cx.theme().muted_foreground).child(self.what.clone())),
            )
            // Wrapped: unwrapped, the two sides share the longest line's width.
            // Air: as Changes, the files' frames on the darker ground, off its edges.
            .child(div().flex_1().min_h_0().when(crate::style::look().plates, |diff| diff.bg(crate::theme::air_ground(cx)).px(px(16.)).pt(px(10.))).child(with_file_list(
                &self.diff,
                "diff-file-list",
                marked(Diff::new(&self.diff)).line_number(true).soft_wrap(true).code_font_size(crate::zoom::size(crate::zoom::Kind::Changes, cx)).binary_content({
                    // Against the working tree: an after side git has no blob of is the file there.
                    let root = self.root.clone();
                    move |file, split, window, cx| crate::image_diff::render(file, split, &root, true, window, cx)
                }),
                cx,
            )))
    }
}

/// A diff of its own in a dialog: two variants against each other.
pub fn show_diff_dialog(title: String, files: Vec<DiffFile>, window: &mut Window, cx: &mut App) {
    if files.is_empty() {
        return window.push_notification(Notification::info(format!("{title}: nothing differs.")), cx);
    }
    // As the Changes tab shows diffs: in the mode chosen there.
    let mode = if crate::state::with_settings(|s| s.diff_unified) { DiffMode::Unified } else { DiffMode::Split };
    let diff = cx.new(|cx| DiffState::new(files, cx).with_mode(mode));
    let room = window.viewport_size();
    let (width, height) = (room.width * 0.92, room.height * 0.72);
    window.open_dialog(cx, move |dialog, _, _| {
        let diff = diff.clone();
        dialog.title(title.clone()).w(width).content(move |content, _, cx| {
            // Wrapped, as in Changes and History: unwrapped, the two sides share the
            // longest line's width and the right one goes past the dialog's edge.
            let mode = diff.read(cx).mode();
            content
                .child(h_flex().gap_1().pb_1().child(files_button("compare-files")).children([("compare-split", "Split", DiffMode::Split), ("compare-unified", "Unified", DiffMode::Unified)].map(|(id, label, to)| {
                    let diff = diff.clone();
                    Button::new(id).small().ghost().label(label).selected(mode == to).on_click(move |_, _, cx| {
                        // The one choice of mode, as the Changes tab's buttons make it.
                        let mut settings = crate::state::settings();
                        settings.diff_unified = to == DiffMode::Unified;
                        crate::state::set_settings(settings);
                        diff.update(cx, |d, cx| d.set_mode(to, cx));
                    })
                })))
                .child(div().h(height).child(with_file_list(
                    &diff,
                    "compare-file-list",
                    marked(Diff::new(&diff)).line_number(true).soft_wrap(true).code_font_size(crate::zoom::size(crate::zoom::Kind::Changes, cx)),
                    cx,
                )))
        })
    });
}

/// A diff's files with their languages and whether each is a test's or a
/// translation's (by the rules of the project at `root`), in the order shown.
pub fn with_languages(files: Vec<DiffFile>, root: &std::path::Path) -> Vec<DiffFile> {
    marked_by(files, &crate::file_kinds::of_root(root))
}

fn marked_by(files: Vec<DiffFile>, kinds: &crate::file_kinds::FileKinds) -> Vec<DiffFile> {
    in_shown_order(files.into_iter().map(|f| {
        let kind = kinds.kind(f.path());
        marked_as(f, kind)
    }).collect())
}

/// A diff's file with its language and its kind.
fn marked_as(f: DiffFile, kind: Kind) -> DiffFile {
    match lsp::language_for(std::path::Path::new(f.path().as_ref())) {
        "text" => f,
        language => f.with_language(language),
    }
    .with_test(kind == Kind::Test)
    .with_translation(kind == Kind::Translation)
}

/// What a diff's file was told to be.
pub(super) fn kind_of(file: &DiffFile) -> Kind {
    if file.is_test() {
        Kind::Test
    } else if file.is_translation() {
        Kind::Translation
    } else {
        Kind::Code
    }
}

/// A kind's mark and its name: a flask for tests, the languages' sign for translations.
fn kind_look(kind: Kind) -> Option<(&'static str, &'static str, &'static str)> {
    match kind {
        Kind::Code => None,
        Kind::Test => Some(("side-icons/flask-conical.svg", "test", "Tests")),
        Kind::Translation => Some(("side-icons/languages.svg", "translation", "Translations")),
    }
}

/// The mark beside the name of a test's or a translation's file.
pub(super) fn kind_mark(kind: Kind, color: Hsla) -> Option<impl IntoElement> {
    let (icon, id, _) = kind_look(kind)?;
    // Down a little: beside a name in small letters, as high as they are, not as capitals.
    Some(div().id(SharedString::from(format!("{id}-mark"))).test_support().flex_none().pt(px(2.)).child(svg().path(icon).size(px(11.)).text_color(color)))
}

/// The heading of the files of a kind put apart in a list of changes: a click folds them or opens them, in every list.
pub(super) fn apart_heading(kind: Kind, count: usize, color: Hsla) -> impl IntoElement {
    let (icon, id, title) = kind_look(kind).unwrap_or(("side-icons/folder.svg", "code", "Code"));
    let folded = apart_folded(kind);
    h_flex()
        .id(SharedString::from(format!("{id}s-heading")))
        .w_full()
        .gap_1p5()
        .items_center()
        .text_xs()
        .text_color(color)
        .cursor_pointer()
        .child(div().flex_none().w(px(10.)).child(if folded { "▸" } else { "▾" }))
        .child(svg().path(icon).size(px(12.)).flex_none().text_color(color))
        .child(format!("{title} ({count})"))
        .test_support()
}

/// A folder's key among the folded ones of a list: one of the same path in another group is another row.
pub(super) fn folded_key(group: Kind, path: &str) -> String {
    match group {
        Kind::Code => path.to_string(),
        kind => format!("{kind:?}:{path}"),
    }
}

/// A diff's files in the order their list has them: as a tree, a folder's
/// folders before its files; as a list, by name, then by folder; with Tests
/// apart, the tests' after all the rest.
/// Read down, the diff then goes file by file as the list beside it does.
pub fn in_shown_order(files: Vec<DiffFile>) -> Vec<DiffFile> {
    let (flat, apart) = shown_settings();
    let paths: Vec<(&str, Kind)> = files.iter().map(|file| (file.path().as_ref(), kind_of(file))).collect();
    let order = shown_order(&paths, flat, apart);
    let mut files: Vec<Option<DiffFile>> = files.into_iter().map(Some).collect();
    order.into_iter().filter_map(|ix| files.get_mut(ix)?.take()).collect()
}

/// A diff that is on screen for longer than it takes to change how the
/// lists are shown (a tab comparing with a branch, a commit in History):
/// its files are put in the order shown now, when they are not.
pub fn reorder_shown(diff: &Entity<DiffState>, cx: &mut App) {
    let (flat, apart) = shown_settings();
    let order = {
        let files = diff.read(cx).files();
        let paths: Vec<(&str, Kind)> = files.iter().map(|file| (file.path().as_ref(), kind_of(file))).collect();
        shown_order(&paths, flat, apart)
    };
    let count = diff.read(cx).files().len();
    if order.iter().copied().eq(0..count) {
        return;
    }
    diff.update(cx, |state, cx| {
        let mut files: Vec<Option<DiffFile>> = state.files().iter().cloned().map(Some).collect();
        let ordered: Vec<DiffFile> = order.into_iter().filter_map(|ix| files.get_mut(ix)?.take()).collect();
        state.set_files(ordered, cx);
    });
}

/// Where each of `paths` (each with its kind) goes: the indices in the order shown.
pub(super) fn shown_order(paths: &[(&str, Kind)], flat: bool, apart: Apart) -> Vec<usize> {
    let files: Vec<Shown> = paths.iter().enumerate().map(|(ix, &(path, kind))| (ix, path, kind)).collect();
    shown_nodes(&files, flat, apart)
        .into_iter()
        .filter_map(|node| match node {
            ChangeNode::File { ix, .. } => Some(ix),
            _ => None,
        })
        .collect()
}

/// A file name whose extension steps back: the name is what is read.
pub(super) fn file_label(name: SharedString, cx: &App) -> StyledText {
    let extension = name
        .rfind('.')
        .filter(|&dot| dot > 0)
        .map(|dot| (dot..name.len(), HighlightStyle { color: Some(cx.theme().muted_foreground), ..Default::default() }));
    StyledText::new(name).with_highlights(extension)
}

/// "Viewed" in a diff file's header, the mark the Changes list shows too.
/// A click does what V does: viewed, the file folds and the next one not
/// viewed comes to the top, its header where this one's was.
pub(super) fn viewed_checkbox(task: &WeakEntity<TaskView>, changes: &WeakEntity<ChangesView>, file: &DiffFile, cx: &App) -> AnyElement {
    let path = file.path().clone();
    let scope = changes.upgrade().map_or(DiffScope::Uncommitted, |c| c.read(cx).scope);
    let viewed = task.upgrade().is_some_and(|t| t.read(cx).viewed_in(scope, &path));
    let changes = changes.clone();
    gpui_kit::component::checkbox::Checkbox::new(SharedString::from(format!("viewed-{path}")))
        .label("Viewed")
        .checked(viewed)
        .tooltip("Viewed until it changes again: on to the next file not viewed")
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            let _ = changes.update(cx, |c, cx| c.toggle_viewed_of(path.clone(), window, cx));
        })
        .into_any_element()
}

/// "Open" in a diff file's header: the file as it is now, at the first line
/// this diff changes in it (from `first_lines`, built from the patch shown).
pub fn open_file_button(
    root: &PathBuf,
    task: &WeakEntity<TaskView>,
    file: &DiffFile,
    first_lines: &HashMap<String, u32>,
) -> AnyElement {
    if matches!(file.status(), DiffFileStatus::Deleted) {
        return div().into_any_element();
    }
    let path = root.join(file.path().as_ref());
    let task = task.clone();
    let key = file.path().clone();
    let line = first_lines.get(key.as_ref()).copied().unwrap_or(1).saturating_sub(1);
    Button::new(SharedString::from(format!("open-{key}")))
        .xsmall()
        .ghost()
        .label("Open")
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            let path = path.clone();
            let _ = task.update(cx, |t, cx| t.open_file(path, line, window, cx));
        })
        .into_any_element()
}

#[cfg(test)]
#[path = "diff_list/tests/file_list.rs"]
mod file_list_tests;

// They script a repository with bash, which Windows lacks or has as WSL's.
#[cfg(all(test, unix))]
#[path = "diff_list/tests/file_list_window.rs"]
mod file_list_window_tests;
