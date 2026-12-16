use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use gpui::{
    App, Context, ElementId, EventEmitter, FocusHandle, Focusable, HighlightStyle, ListAlignment,
    ListOffset, ListState, Pixels, ScrollHandle, SharedString, Size, Subscription, Task, Window,
    WindowId, point, px,
};
use gpui_base::{TextSelection, TextSelectionContentKey, TextSelectionEvent, TextSelectionHandle};

use super::{
    DiffAnnotation, DiffConflictResolution, DiffFile, DiffFileStatus, DiffInlineUnit,
    DiffLinePosition, DiffLineRange, DiffMode, DiffSide,
    conflict::ConflictPart,
    presentation::{
        DiffSyntaxHighlighter, FilePresentation, PresentationOptions, SyntaxHighlighters,
    },
    selection::SelectionGeometry,
};

/// One virtualized row. Every row belongs to exactly one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DisplayRow {
    /// The file header, with any file-level annotations.
    File(usize),
    /// Binary, metadata-only or empty file summary, for a file without source rows.
    Notice(usize),
    Hunk {
        file: usize,
        hunk: usize,
    },
    Fold {
        file: usize,
        pairs: Range<usize>,
    },
    /// The heading of one part of a merge conflict; for a resolved conflict,
    /// the [`ConflictPart::Current`] heading stands for the whole conflict.
    Conflict {
        file: usize,
        conflict: usize,
        part: ConflictPart,
    },
    Code {
        file: usize,
        original: Option<usize>,
        modified: Option<usize>,
        changed: bool,
    },
    /// ideae patch: past the last change, the lines the patch does not
    /// have, asked for below it.
    Tail {
        file: usize,
    },
}

/// ideae patch: a file's frame in the list: its header's row, its last row,
/// the room above its header and whether it is folded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FileFrame {
    pub(crate) header: usize,
    pub(crate) last: usize,
    pub(crate) gap: Pixels,
    pub(crate) collapsed: bool,
}

/// ideae patch: the room above a framed file: the first (none: the room over
/// it is the toolbar's card's), any other (the room between all of Air's
/// cards), a folded one after a folded one (a list of them kept close).
pub(crate) const FRAME_GAP_FIRST: Pixels = px(0.);
pub(crate) const FRAME_GAP: Pixels = px(10.);
pub(crate) const FRAME_GAP_FOLDED: Pixels = px(4.);

/// ideae patch: how many lines an up or down disclosure reveals in every
/// diff, as the application's settings say.
#[derive(Clone, Copy, Debug)]
pub struct DiffExpansionLines(pub usize);
impl gpui::Global for DiffExpansionLines {}

/// ideae patch: the unchanged lines a patch the application reads has around
/// each change (`git diff --unified=3`).
pub(crate) const PATCH_CONTEXT: usize = 3;

impl DisplayRow {
    pub(crate) fn file(&self) -> usize {
        match self {
            Self::File(file) | Self::Notice(file) | Self::Tail { file } => *file,
            Self::Hunk { file, .. }
            | Self::Fold { file, .. }
            | Self::Conflict { file, .. }
            | Self::Code { file, .. } => *file,
        }
    }
}

/// Which part of a collapsed unchanged range a disclosure reveals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FoldExpansion {
    /// The lines just above the following source.
    Up,
    /// The lines just below the preceding source.
    Down,
    All,
}

/// Notifications from the readonly comparison surface.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum DiffEvent {
    /// A pointer gesture began selecting source lines from a line number.
    SelectionStarted(DiffLineRange),
    /// A pointer, gutter or keyboard operation changed the selected source lines.
    SelectionChanged(Option<DiffLineRange>),
    /// A selection gesture finished; the range is ready to act on.
    SelectionEnded(DiffLineRange),
    /// The user expanded a collapsed file from its header.
    FileExpanded(SharedString),
    /// The user collapsed a file from its header.
    FileCollapsed(SharedString),
    /// The user resolved a merge conflict, or undid its resolution; read it
    /// with [`DiffState::conflict_resolution`].
    ConflictResolved(SharedString, usize),
    /// The viewport moved by a wheel scroll. The body's scroll-bounce
    /// wrapper owns the wheel input and moves the list without the state
    /// knowing, so observers that track which lines are visible
    /// ([`DiffState::top_visible_line`]) are told here. Every other scroll
    /// path (scrollbar, keyboard, `scroll_to_line`) notifies observers
    /// already.
    Scrolled,
    /// ideae patch: more of a file's unchanged lines are asked for, above the
    /// hunk beginning at the one-based original `line`, which the patch does
    /// not have: give the file with them ([`DiffState::replace_file`]), then
    /// open them ([`DiffState::expand_context_above`]).
    MoreContext { path: SharedString, line: usize, how: MoreContext },
}

/// ideae patch: which of the unchanged lines above a hunk are asked for: the
/// last ones (just above it), the first (just below the hunk before) or all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoreContext {
    Up,
    Down,
    All,
}

impl From<MoreContext> for FoldExpansion {
    fn from(how: MoreContext) -> Self {
        match how {
            MoreContext::Up => FoldExpansion::Up,
            MoreContext::Down => FoldExpansion::Down,
            MoreContext::All => FoldExpansion::All,
        }
    }
}

/// Inputs that determine row heights and content width.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LayoutKey {
    rem: Pixels,
    font_size: Pixels,
    font_family: SharedString,
    mode: DiffMode,
    line_number: bool,
    marker_lane: bool,
    soft_wrap: bool,
    split_ratio: f32,
}

impl LayoutKey {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        rem: Pixels,
        font_size: Pixels,
        font_family: SharedString,
        mode: DiffMode,
        line_number: bool,
        marker_lane: bool,
        soft_wrap: bool,
        split_ratio: f32,
    ) -> Self {
        Self {
            rem,
            font_size,
            font_family,
            mode,
            line_number,
            marker_lane,
            soft_wrap,
            split_ratio,
        }
    }
}

/// The row showing each source line, or the disclosure hiding it.
#[derive(Default)]
struct FileRows {
    original: Vec<Option<usize>>,
    modified: Vec<Option<usize>>,
}

/// The selected source lines of one file, resolved for membership tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SelectedLines {
    /// Lines numbered `lines` on one side.
    Side {
        file: usize,
        side: DiffSide,
        lines: Range<usize>,
    },
    /// Patch lines in `patch` order, across both sides.
    Patch { file: usize, patch: Range<usize> },
}

impl SelectedLines {
    pub(crate) fn contains(
        &self,
        files: &[DiffFile],
        file: usize,
        side: DiffSide,
        ix: usize,
    ) -> bool {
        match self {
            Self::Side {
                file: selected,
                side: selected_side,
                lines,
            } => {
                *selected == file
                    && *selected_side == side
                    && lines.contains(&files[file].line_number(side, ix))
            }
            Self::Patch {
                file: selected,
                patch,
            } => *selected == file && patch.contains(&files[file].patch_ix(side, ix)),
        }
    }

    /// The last selected line, where a selection's add-annotation button sits.
    pub(crate) fn is_last(
        &self,
        files: &[DiffFile],
        file: usize,
        side: DiffSide,
        ix: usize,
    ) -> bool {
        match self {
            Self::Side {
                file: selected,
                side: selected_side,
                lines,
            } => {
                *selected == file
                    && *selected_side == side
                    && files[file].line_number(side, ix) + 1 == lines.end
            }
            Self::Patch {
                file: selected,
                patch,
            } => *selected == file && files[file].patch_ix(side, ix) + 1 == patch.end,
        }
    }
}

/// ideae patch: a file's place on the scrollbar (`DiffState::file_marks`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileMark {
    /// Where its rows begin and end, as shares of all the rows.
    pub start: f32,
    pub end: f32,
    pub folded: bool,
    /// Marked by the application: viewed.
    pub marked: bool,
}

/// Retained focus, viewport, context expansion and selection for a
/// [`super::Diff`] showing one or more files of a patch.
///
/// Create once in the owning view. Mutations notify observers; the application
/// owns the patch and chooses when to install new files. Syntax and inline
/// emphasis are prepared on a background thread and appear once ready.
pub struct DiffState {
    files: Vec<DiffFile>,
    /// Each path's index in `files`; the first file wins a duplicated path.
    file_ixs: HashMap<SharedString, usize>,
    mode: DiffMode,
    context_lines: Option<usize>,
    expansion_lines: usize,
    // ideae patch: hunk rows offer the lines the patch does not have (`DiffEvent::MoreContext`).
    more_context: bool,
    // ideae patch: each file's start marked on the vertical scrollbar.
    file_marks: bool,
    /// ideae patch: each file in a frame of its own (`FileFrame`).
    file_frames: bool,
    frames: Rc<Vec<FileFrame>>,
    /// ideae patch: files the application marks (viewed), their marks on the
    /// scrollbar of their own color.
    marked_files: HashSet<SharedString>,
    min_collapsed_lines: usize,
    expanded: Vec<Vec<Range<usize>>>,
    collapsed: HashSet<SharedString>,
    resolutions: HashMap<(SharedString, usize), DiffConflictResolution>,
    file_rows: Vec<FileRows>,
    header_rows: Vec<usize>,
    rows: Rc<Vec<DisplayRow>>,
    change_rows: Vec<usize>,
    list: ListState,
    horizontal_scroll: ScrollHandle,
    focus: FocusHandle,
    selection: TextSelectionHandle,
    geometry: Rc<RefCell<SelectionGeometry>>,
    selected_lines: Option<DiffLineRange>,
    /// ideae patch: the change a review by keys is at, marked apart from
    /// the selection.
    current_lines: Option<DiffLineRange>,
    /// ideae patch: the file of the reader's cursor: the one last clicked
    /// in (a line's number or its text) or moved to by keys. A file gone to
    /// from a list of files clears it.
    hand: Option<SharedString>,
    selection_anchor: Option<DiffLinePosition>,
    selection_cursor: Option<DiffLinePosition>,
    selecting: bool,
    presentation_options: PresentationOptions,
    syntax_highlighter: Option<DiffSyntaxHighlighter>,
    /// ideae patch: where a file's declarations come from.
    structure_source: Option<super::DiffStructureSource>,
    presentations: Vec<Option<Arc<FilePresentation>>>,
    /// ideae patch: what each file was given as by `update_files`, 0 for none.
    keys: Vec<u64>,
    viewport: Size<Pixels>,
    layout: Option<LayoutKey>,
    content_width: Pixels,
    row_height: Option<Pixels>,
    /// The pinned header bar's painted height; the header row's own height
    /// also carries the file's annotation cards, which the bar does not.
    pinned_bar: Option<Pixels>,
    /// Where the pinned header overlay last placed, to re-render on a wheel
    /// scroll only when the pin moves.
    last_pin: (Option<usize>, Pixels),
    /// Whether the rendering `Diff` pins file headers; off, scrolling to a
    /// line must not clear a bar that is not there.
    sticky_header: bool,
    /// The list width the row-height hint was last applied at.
    hinted_width: Option<Pixels>,
    annotations: HashSet<(Option<DiffLinePosition>, SharedString, ElementId)>,
    window: Option<WindowId>,
    /// Bumped when files or presentation options change, so a preparation
    /// started for earlier ones never installs its results.
    presentation_generation: usize,
    preparing: Option<usize>,
    _presentation: Task<()>,
    _selection_subscription: Subscription,
}

impl EventEmitter<DiffEvent> for DiffState {}
impl Focusable for DiffState {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DiffState {
    /// Creates a unified viewer with three unchanged lines around each change.
    pub fn new(files: impl IntoIterator<Item = DiffFile>, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let selection = TextSelectionHandle::new("", cx);
        let geometry = Rc::new(RefCell::new(SelectionGeometry::default()));
        let weak = cx.entity().downgrade();
        selection.resolve_content_key_with(
            {
                let weak = weak.clone();
                let geometry = geometry.clone();
                move |point, cx| {
                    let state = weak.upgrade()?;
                    let snapshot = state.read(cx).selection.snapshot(cx);
                    let entity = Some(state.read(cx).selection.entity_id());
                    let snapshot =
                        snapshot.filter(|snapshot| snapshot.anchor().entity_id() == entity);
                    let side = snapshot
                        .and_then(|snapshot| snapshot.anchor().content_key())
                        .map(|key| decode_key(key.value()).1);
                    geometry
                        .borrow()
                        .key_at(point, side)
                        .map(TextSelectionContentKey::new)
                        .or_else(|| {
                            snapshot
                                .filter(|snapshot| snapshot.cursor().entity_id() == entity)
                                .and_then(|snapshot| snapshot.cursor().content_key())
                        })
                }
            },
            cx,
        );
        selection.copy_with(
            {
                let weak = weak.clone();
                move |cx| {
                    weak.upgrade()
                        .map_or_else(String::new, |state| state.read(cx).selected_text(cx))
                }
            },
            cx,
        );
        selection.focus_with(
            {
                let focus = focus.clone();
                move |window, cx| window.focus(&focus, cx)
            },
            cx,
        );
        let _selection_subscription = selection.subscribe(
            move |event, cx| {
                let _ = weak.update(cx, |state, cx| {
                    if !state.selection.has_local_selection(cx) {
                        match event {
                            TextSelectionEvent::SelectionChanged(Some(_)) => {
                                // ideae patch: the file of the text clicked in is the one at hand.
                                let entity = Some(state.selection.entity_id());
                                let file = state
                                    .selection
                                    .snapshot(cx)
                                    .filter(|snapshot| snapshot.cursor().entity_id() == entity)
                                    .and_then(|snapshot| snapshot.cursor().content_key())
                                    .map(|key| decode_key(key.value()).0);
                                if let Some(path) = file.and_then(|file| state.files.get(file)).map(|file| file.path().clone()) {
                                    state.hand = Some(path);
                                }
                                let changed = state.selected_lines.take().is_some();
                                // A new text gesture ends the previous gutter anchor.
                                state.selection_anchor = None;
                                state.selection_cursor = None;
                                if changed {
                                    cx.emit(DiffEvent::SelectionChanged(None));
                                }
                            }
                            TextSelectionEvent::Cleared => {
                                // A replacement gutter gesture has local selection and
                                // skips this branch. Keep its anchor for Shift-click,
                                // but report a clear that leaves no replacement range.
                                if state.selected_lines.take().is_some() {
                                    cx.emit(DiffEvent::SelectionChanged(None));
                                }
                            }
                            _ => {}
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
        let files = files.into_iter().collect::<Vec<_>>();
        // A wheel scroll moves the list without re-rendering the owner, but
        // the pinned file header is placed from the scroll position at render
        // time. Nudge observers once the wheel delta has been applied, and
        // only when the pin would place differently: scrolling within a long
        // file leaves the pin where it is and costs no render. The deferral
        // also waits out the list's internal borrow. Every other scroll path
        // (scrollbar, keyboard, scroll_to) notifies already.
        let list = ListState::new(0, ListAlignment::Top, px(0.));
        list.set_scroll_handler({
            let weak = cx.entity().downgrade();
            move |_, _, cx| {
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |state, cx| {
                        if state.pin_placed_anew() {
                            cx.notify();
                        }
                    });
                });
            }
        });
        let mut state = Self {
            expanded: vec![Vec::new(); files.len()],
            presentations: vec![None; files.len()],
            // ideae patch (diff-review)
            keys: Vec::new(),
            file_ixs: file_ixs(&files),
            files,
            mode: DiffMode::Unified,
            context_lines: Some(3),
            expansion_lines: 20,
            more_context: false,
            file_marks: false,
            file_frames: false,
            frames: Rc::default(),
            marked_files: HashSet::new(),
            min_collapsed_lines: 2,
            collapsed: HashSet::new(),
            resolutions: HashMap::new(),
            file_rows: Vec::new(),
            header_rows: Vec::new(),
            rows: Rc::default(),
            change_rows: Vec::new(),
            list,
            horizontal_scroll: ScrollHandle::new(),
            focus,
            selection,
            geometry,
            selected_lines: None,
            // ideae patch (diff-review)
            current_lines: None,
            hand: None,
            selection_anchor: None,
            selection_cursor: None,
            selecting: false,
            presentation_options: PresentationOptions {
                inline_unit: Some(DiffInlineUnit::Word),
                inline_max_line_length: 1000,
                syntax_max_line_length: 1000,
            },
            syntax_highlighter: None,
            // ideae patch (diff-review)
            structure_source: None,
            viewport: Size::default(),
            layout: None,
            content_width: px(0.),
            row_height: None,
            pinned_bar: None,
            last_pin: (None, px(0.)),
            sticky_header: true,
            hinted_width: None,
            annotations: HashSet::new(),
            window: None,
            presentation_generation: 0,
            preparing: None,
            _presentation: Task::ready(()),
            _selection_subscription,
        };
        state.rebuild(true);
        state
    }

    /// Sets the initial display mode. Default is [`DiffMode::Unified`].
    pub fn with_mode(mut self, mode: DiffMode) -> Self {
        self.mode = mode;
        self.rebuild(true);
        self
    }

    /// Sets the initial unchanged context around each change. Default is
    /// `Some(3)`; `None` shows every supplied patch line.
    pub fn with_context_lines(mut self, lines: Option<usize>) -> Self {
        self.context_lines = lines;
        self.rebuild(true);
        self
    }

    /// Sets how many lines an up or down disclosure reveals. Default is 20.
    pub fn with_expansion_lines(mut self, lines: usize) -> Self {
        self.expansion_lines = lines.max(1);
        self
    }

    /// Sets the shortest unchanged range that collapses; shorter ranges stay
    /// visible. Default is 2.
    pub fn with_min_collapsed_lines(mut self, lines: usize) -> Self {
        self.min_collapsed_lines = lines.max(1);
        self.rebuild(true);
        self
    }

    /// Sets the unit inline changes between paired lines are emphasized in,
    /// or `None` to emphasize whole lines only. Default is [`DiffInlineUnit::Word`].
    pub fn with_inline_unit(mut self, unit: Option<DiffInlineUnit>) -> Self {
        self.presentation_options.inline_unit = unit;
        self.reset_presentation();
        self
    }

    /// Sets the longest line, in bytes, compared for inline changes. Default is 1,000.
    pub fn with_inline_max_line_length(mut self, length: usize) -> Self {
        self.presentation_options.inline_max_line_length = length;
        self.reset_presentation();
        self
    }

    /// Sets the longest line, in bytes, given syntax emphasis. Default is 1,000.
    pub fn with_syntax_max_line_length(mut self, length: usize) -> Self {
        self.presentation_options.syntax_max_line_length = length;
        self.reset_presentation();
        self
    }

    /// Highlights syntax with the application's highlighter instead of GPUI
    /// Kit's. Given a file's [language](DiffFile::language) and the source
    /// text of one side of one hunk, it returns byte ranges into that text
    /// with their styles; a range that splits a character is ignored.
    ///
    /// It runs on the background executor, once for each side of each hunk,
    /// so an unterminated comment in one hunk cannot color the next. Styles
    /// are kept as returned rather than resolved against the theme when a line
    /// paints; set a new highlighter when its colors change.
    pub fn with_syntax_highlighter<F>(mut self, highlighter: F) -> Self
    where
        F: Fn(&str, &str) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync + 'static,
    {
        self.syntax_highlighter = Some(Arc::new(highlighter));
        self.reset_presentation();
        self
    }

    /// Replaces the application's highlighter, preparing syntax again without
    /// resetting selection or scrolling. See [`Self::with_syntax_highlighter`].
    pub fn set_syntax_highlighter<F>(&mut self, highlighter: F, cx: &mut Context<Self>)
    where
        F: Fn(&str, &str) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync + 'static,
    {
        self.replace_syntax_highlighter(Some(Arc::new(highlighter)), cx);
    }

    /// Returns to GPUI Kit's highlighter, preparing syntax again without
    /// resetting selection or scrolling.
    pub fn clear_syntax_highlighter(&mut self, cx: &mut Context<Self>) {
        self.replace_syntax_highlighter(None, cx);
    }

    fn replace_syntax_highlighter(
        &mut self,
        highlighter: Option<DiffSyntaxHighlighter>,
        cx: &mut Context<Self>,
    ) {
        self.syntax_highlighter = highlighter;
        self.reset_presentation();
        self.ensure_presentation(cx);
        cx.notify();
    }

    /// Changes the number of lines each disclosure reveals, preserving selection and scrolling.
    pub fn set_expansion_lines(&mut self, lines: usize, cx: &mut Context<Self>) {
        let lines = lines.max(1);
        if self.expansion_lines == lines {
            return;
        }
        self.expansion_lines = lines;
        cx.notify();
    }

    /// Changes the shortest unchanged range that collapses, preserving selection and scrolling.
    pub fn set_min_collapsed_lines(&mut self, lines: usize, cx: &mut Context<Self>) {
        let lines = lines.max(1);
        if self.min_collapsed_lines == lines {
            return;
        }
        self.min_collapsed_lines = lines;
        self.rebuild_at_anchor();
        cx.notify();
    }

    /// Changes the inline comparison unit without resetting selection or scrolling.
    pub fn set_inline_unit(&mut self, unit: Option<DiffInlineUnit>, cx: &mut Context<Self>) {
        if self.presentation_options.inline_unit == unit {
            return;
        }
        self.presentation_options.inline_unit = unit;
        self.reset_presentation();
        self.ensure_presentation(cx);
        cx.notify();
    }

    /// Changes the inline comparison line limit in bytes without resetting selection or scrolling.
    pub fn set_inline_max_line_length(&mut self, length: usize, cx: &mut Context<Self>) {
        if self.presentation_options.inline_max_line_length == length {
            return;
        }
        self.presentation_options.inline_max_line_length = length;
        self.reset_presentation();
        self.ensure_presentation(cx);
        cx.notify();
    }

    /// Changes the syntax emphasis line limit in bytes without resetting selection or scrolling.
    pub fn set_syntax_max_line_length(&mut self, length: usize, cx: &mut Context<Self>) {
        if self.presentation_options.syntax_max_line_length == length {
            return;
        }
        self.presentation_options.syntax_max_line_length = length;
        self.reset_presentation();
        self.ensure_presentation(cx);
        cx.notify();
    }

    /// The files in patch order.
    pub fn files(&self) -> &[DiffFile] {
        &self.files
    }
    pub fn mode(&self) -> DiffMode {
        self.mode
    }
    pub fn context_lines(&self) -> Option<usize> {
        self.context_lines
    }
    pub fn expansion_lines(&self) -> usize {
        self.expansion_lines
    }
    /// ideae patch: the lines a disclosure reveals: the application's for
    /// every diff (`DiffExpansionLines`), else this one's own.
    pub(crate) fn expansion_lines_in(&self, cx: &App) -> usize {
        cx.try_global::<DiffExpansionLines>().map_or(self.expansion_lines, |lines| lines.0.max(1))
    }
    /// ideae patch: hunk rows offer the unchanged lines above them that the
    /// patch does not have, asked for with [`DiffEvent::MoreContext`].
    pub fn with_more_context(mut self, offered: bool) -> Self {
        self.more_context = offered;
        self
    }
    /// ideae patch: the declarations of each file, asked of `source` on a
    /// background thread with its colours: each gap between its pieces tells
    /// where the next one is (`Class > method()`).
    pub fn with_structure_source(mut self, source: super::DiffStructureSource) -> Self {
        self.structure_source = Some(source);
        self
    }
    /// ideae patch: the declarations holding the one-based `line` of the
    /// newer side of `path`, outermost first, once they are known.
    pub fn breadcrumb(&self, path: &str, line: usize) -> Option<String> {
        let file = self.file_ix(path)?;
        self.presentations.get(file)?.as_ref()?.breadcrumb(line.checked_sub(1)? as u32)
    }
    /// ideae patch: whether the colours of `path` are ready.
    pub fn is_presented(&self, path: &str) -> bool {
        self.file_ix(path).and_then(|file| self.presentations.get(file)).is_some_and(Option::is_some)
    }
    /// ideae patch: whether `path` offers the lines below its last change.
    pub fn offers_more_below(&self, path: &str) -> bool {
        let Some(file) = self.file_ix(path) else { return false };
        self.rows.iter().any(|row| matches!(row, DisplayRow::Tail { file: of } if *of == file))
    }
    pub(crate) fn more_context(&self) -> bool {
        self.more_context
    }

    /// ideae patch: each file's start marked on the vertical scrollbar, a
    /// folded one fainter: how many are above and below, and how long each is.
    pub fn with_file_marks(mut self, shown: bool) -> Self {
        self.file_marks = shown;
        self
    }

    /// ideae patch: where each file's rows begin and end, as shares of all
    /// the rows, whether it is folded and whether the application marks it
    /// (viewed); none when not asked for or one file alone.
    pub fn file_marks(&self) -> Vec<FileMark> {
        if !self.file_marks || self.header_rows.len() < 2 || self.rows.is_empty() {
            return Vec::new();
        }
        let all = self.rows.len() as f32;
        let ends = self.header_rows.iter().skip(1).copied().chain([self.rows.len()]);
        self.header_rows
            .iter()
            .zip(ends)
            .zip(&self.files)
            .map(|((&start, end), file)| FileMark {
                start: start as f32 / all,
                end: end as f32 / all,
                folded: self.collapsed.contains(file.path()),
                marked: self.marked_files.contains(file.path()),
            })
            .collect()
    }

    /// ideae patch: whether the application marks (viewed) every file.
    pub fn all_marked(&self) -> bool {
        !self.files.is_empty() && self.files.iter().all(|file| self.marked_files.contains(file.path()))
    }

    /// ideae patch: the files the application marks (viewed): theirs are
    /// drawn of the accent's color on the scrollbar.
    pub fn set_marked_files(&mut self, paths: HashSet<SharedString>, cx: &mut Context<Self>) {
        if paths != self.marked_files {
            self.marked_files = paths;
            cx.notify();
        }
    }

    /// ideae patch: how many rows of source lines `path` shows now, its
    /// folds closed or opened.
    pub fn shown_code_rows(&self, path: &str) -> usize {
        let Some(file) = self.files.iter().position(|shown| shown.path().as_ref() == path) else { return 0 };
        self.rows.iter().filter(|row| matches!(row, DisplayRow::Code { file: of, .. } if *of == file)).count()
    }

    /// ideae patch: the key `update_files` gave the file at `path`, while it is shown.
    pub fn file_key(&self, path: &str) -> Option<u64> {
        let ix = self.files.iter().position(|shown| shown.path().as_ref() == path)?;
        self.keys.get(ix).copied()
    }

    /// ideae patch: `file` in place of the one at its path, its key kept (an
    /// `update_files` with that key keeps it): the same file with more of its
    /// unchanged lines, folded as the context says. False when it is not shown,
    /// or no longer as it was when `file` was read (its key not `key` any more).
    pub fn replace_file(&mut self, file: DiffFile, key: u64, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.files.iter().position(|shown| shown.path() == file.path()) else { return false };
        if self.keys.get(ix) != Some(&key) {
            return false;
        }
        // ideae patch: the application's mark of the file stays with it.
        let (test, translation) = (self.files[ix].is_test(), self.files[ix].is_translation());
        self.files[ix] = file.into_whole().with_test(test).with_translation(translation);
        self.presentations[ix] = None;
        // A round of colours of its own: the one that coloured the files
        // before is done, and would not come back to this one.
        self.presentation_generation += 1;
        self.preparing = None;
        self.expanded[ix] = Vec::new();
        self.file_ixs = file_ixs(&self.files);
        self.rebuild_at_anchor();
        cx.notify();
        true
    }

    /// ideae patch: opens the fold of `path` that ends just above its
    /// one-based original `line`: its last lines, its first, or all of it.
    pub fn expand_context_above(&mut self, path: &str, line: usize, how: MoreContext, cx: &mut Context<Self>) {
        let Some(file) = self.files.iter().position(|shown| shown.path().as_ref() == path) else { return };
        let document = &self.files[file];
        let originals = document.lines(DiffSide::Original);
        let Some(at) = document.pairs().iter().position(|pair| pair.original().and_then(|ix| originals.get(ix)).is_some_and(|source| source.line_number() == line)) else {
            return;
        };
        // The fold ending above `line`, or, past the last change, the one
        // that begins at it.
        let fold = self.rows.iter().find_map(|row| match row {
            DisplayRow::Fold { file: of, pairs } if *of == file && pairs.end == at => Some(pairs.clone()),
            _ => None,
        });
        let fold = fold.or_else(|| {
            self.rows.iter().find_map(|row| match row {
                DisplayRow::Fold { file: of, pairs } if *of == file && pairs.start == at => Some(pairs.clone()),
                _ => None,
            })
        });
        if let Some(pairs) = fold {
            self.expand_fold(file, pairs, how.into(), cx);
        }
    }
    pub fn min_collapsed_lines(&self) -> usize {
        self.min_collapsed_lines
    }
    pub fn inline_unit(&self) -> Option<DiffInlineUnit> {
        self.presentation_options.inline_unit
    }
    pub fn inline_max_line_length(&self) -> usize {
        self.presentation_options.inline_max_line_length
    }
    pub fn syntax_max_line_length(&self) -> usize {
        self.presentation_options.syntax_max_line_length
    }
    pub fn selected_lines(&self) -> Option<DiffLineRange> {
        self.selected_lines.clone()
    }
    /// ideae patch: the lines marked as the change at hand: a bar beside
    /// them, the selection left as it is.
    pub fn set_current_lines(&mut self, range: Option<DiffLineRange>, cx: &mut Context<Self>) {
        if let Some(range) = &range {
            self.hand = Some(range.path().clone());
        }
        if self.current_lines != range {
            self.current_lines = range;
            cx.notify();
        }
    }
    /// Whether the file at `path` shows only its header.
    pub fn is_file_collapsed(&self, path: &str) -> bool {
        self.collapsed.contains(path)
    }

    /// ideae patch: each file in a frame of its own, a folded one's header
    /// smaller and close to the next folded one.
    pub fn with_file_frames(mut self, framed: bool) -> Self {
        self.file_frames = framed;
        self.rebuild(true);
        self
    }
    /// ideae patch: as `with_file_frames`, on a diff already shown.
    pub fn set_file_frames(&mut self, framed: bool, cx: &mut Context<Self>) {
        if self.file_frames != framed {
            self.file_frames = framed;
            self.rebuild(true);
            cx.notify();
        }
    }
    pub(crate) fn file_frames(&self) -> bool {
        self.file_frames
    }
    pub(crate) fn frames(&self) -> &Rc<Vec<FileFrame>> {
        &self.frames
    }
    /// The frames of the files of rows just projected (`rows` of them).
    fn frames_of(&self, rows: usize) -> Vec<FileFrame> {
        if !self.file_frames {
            return Vec::new();
        }
        let folded = |file: usize| self.files.get(file).is_some_and(|f| self.collapsed.contains(f.path()));
        self.header_rows
            .iter()
            .enumerate()
            .map(|(file, &header)| FileFrame {
                header,
                last: self.header_rows.get(file + 1).map_or(rows, |next| *next).saturating_sub(1),
                gap: match file {
                    0 => FRAME_GAP_FIRST,
                    _ if folded(file) && folded(file - 1) => FRAME_GAP_FOLDED,
                    _ => FRAME_GAP,
                },
                collapsed: folded(file),
            })
            .collect()
    }
    pub(crate) fn rows(&self) -> &Rc<Vec<DisplayRow>> {
        &self.rows
    }
    /// Each file's header row index in [`Self::rows`].
    pub(crate) fn header_rows(&self) -> &[usize] {
        &self.header_rows
    }
    pub(crate) fn list(&self) -> &ListState {
        &self.list
    }
    pub(crate) fn horizontal_scroll(&self) -> &ScrollHandle {
        &self.horizontal_scroll
    }
    pub(crate) fn selection(&self) -> &TextSelectionHandle {
        &self.selection
    }
    pub(crate) fn geometry(&self) -> &Rc<RefCell<SelectionGeometry>> {
        &self.geometry
    }
    pub(crate) fn presentations(&self) -> &[Option<Arc<FilePresentation>>] {
        &self.presentations
    }
    /// The body's size as of the last paint.
    pub(crate) fn viewport(&self) -> Size<Pixels> {
        self.viewport
    }
    /// The width rows need to show their longest line.
    pub(crate) fn content_width(&self) -> Pixels {
        self.content_width
    }
    pub(crate) fn set_content_width(&mut self, width: Pixels) {
        self.content_width = width;
    }
    /// Records the painted body size, widest painted row, and whether the
    /// `Diff` pins file headers. Returns whether a size changed, so the frame
    /// must be laid out again.
    pub(crate) fn record_paint(
        &mut self,
        viewport: Size<Pixels>,
        painted_width: Pixels,
        sticky_header: bool,
    ) -> bool {
        let wider = painted_width > self.content_width;
        if wider {
            self.content_width = painted_width;
        }
        self.sticky_header = sticky_header;
        let resized = self.viewport != viewport;
        self.viewport = viewport;
        wider || resized
    }

    /// Records the pinned header bar's painted height.
    pub(crate) fn record_pinned_bar(&mut self, height: Pixels) {
        self.pinned_bar = Some(height);
    }
    pub(crate) fn pinned_bar_height(&self) -> Option<Pixels> {
        self.pinned_bar
    }

    /// Whether the pinned header overlay would place differently than when
    /// last checked: another file's bar, or a new slide position.
    fn pin_placed_anew(&mut self) -> bool {
        let file = super::pinned_file(
            &self.rows,
            &self.header_rows,
            self.list.logical_scroll_top(),
        );
        let slide = file
            .map(|file| {
                super::pinned_slide(
                    self.header_rows.get(file + 1).copied(),
                    self.pinned_bar,
                    &self.list,
                )
            })
            .unwrap_or_default();
        let placed = (file, slide);
        let moved = self.last_pin != placed;
        self.last_pin = placed;
        moved
    }

    /// Replaces the files and resets expansion, selection and viewport.
    /// Collapsed files stay collapsed when their path is still present.
    pub fn set_files(&mut self, files: impl IntoIterator<Item = DiffFile>, cx: &mut Context<Self>) {
        if let Some(window) = self.window
            && self.selection_is_local(cx)
        {
            TextSelection::clear_for_window(window, cx);
        }
        self.files = files.into_iter().collect();
        // ideae patch (diff-review)
        self.keys.clear();
        self.file_ixs = file_ixs(&self.files);
        self.collapsed
            .retain(|path| self.file_ixs.contains_key(path));
        self.resolutions.clear();
        self.expanded = vec![Vec::new(); self.files.len()];
        self.reset_presentation();
        self.layout = None;
        self.annotations.clear();
        self.selection.set_local_selection(false, cx);
        self.selection.set_fallback_copy_text("", cx);
        self.selected_lines = None;
        self.selection_anchor = None;
        self.selection_cursor = None;
        self.selecting = false;
        self.geometry.borrow_mut().clear();
        self.rebuild(true);
        self.horizontal_scroll.set_offset(point(px(0.), px(0.)));
        self.ensure_presentation(cx);
        cx.notify();
    }

    /// ideae patch: another diff, as `set_files`, its files with their keys
    /// (`update_files`'): the same files a moment later keep what was read of
    /// them, and more of one is read only while its key is the one it had.
    pub fn set_keyed_files(&mut self, files: impl IntoIterator<Item = (DiffFile, u64)>, cx: &mut Context<Self>) {
        let (files, keys): (Vec<_>, Vec<_>) = files.into_iter().unzip();
        self.set_files(files, cx);
        self.keys = keys;
    }

    /// ideae patch: the files again, as they are a moment later, each with
    /// a key (not 0) that is the same while its part of the patch is. A file
    /// with the key it had keeps its colours and what was opened of its
    /// context; the view stays at the line it was at. `set_files` is for
    /// another diff; this one is for the same diff while an agent writes,
    /// which would else jump to the top and lose its colours at every save.
    pub fn update_files(&mut self, files: impl IntoIterator<Item = (DiffFile, u64)>, cx: &mut Context<Self>) {
        if self.files.is_empty() {
            self.set_keyed_files(files, cx);
            return;
        }
        let anchor = self.row_position(self.list.logical_scroll_top().item_ix);
        if let Some(window) = self.window
            && self.selection_is_local(cx)
        {
            TextSelection::clear_for_window(window, cx);
        }
        let mut kept: std::collections::HashMap<SharedString, (u64, DiffFile, Option<Arc<FilePresentation>>, Vec<Range<usize>>)> = self
            .files
            .drain(..)
            .zip(std::mem::take(&mut self.presentations))
            .zip(std::mem::take(&mut self.expanded))
            .enumerate()
            .filter_map(|(ix, ((file, presentation), expanded))| {
                let key = self.keys.get(ix).copied().filter(|key| *key != 0)?;
                Some((file.path().clone(), (key, file, presentation, expanded)))
            })
            .collect();
        self.keys.clear();
        for (file, key) in files {
            match kept.remove(file.path()).filter(|(was, ..)| *was == key) {
                Some((_, same, presentation, expanded)) => {
                    self.files.push(same);
                    self.presentations.push(presentation);
                    self.expanded.push(expanded);
                }
                None => {
                    self.files.push(file);
                    self.presentations.push(None);
                    self.expanded.push(Vec::new());
                }
            }
            self.keys.push(key);
        }
        self.file_ixs = file_ixs(&self.files);
        self.collapsed
            .retain(|path| self.file_ixs.contains_key(path));
        self.resolutions.clear();
        // The files in the making are counted by their place, which may be another now.
        self.presentation_generation += 1;
        self.preparing = None;
        self._presentation = Task::ready(());
        self.layout = None;
        self.annotations.clear();
        self.selection.set_local_selection(false, cx);
        self.selection.set_fallback_copy_text("", cx);
        self.selected_lines = None;
        self.selection_anchor = None;
        self.selection_cursor = None;
        self.selecting = false;
        self.geometry.borrow_mut().clear();
        self.rebuild(false);
        if let Some(anchor) = anchor {
            self.reveal_line(&anchor);
        }
        self.ensure_presentation(cx);
        cx.notify();
    }

    /// Changes the display mode while preserving source-line selection and a
    /// nearby source row.
    pub fn set_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        // A diff shown from its top stays there: the top row's anchor is the
        // file's first line, and revealing it scrolls the header off when
        // rows wrap to heights the list has not measured yet.
        let top = self.list.logical_scroll_top();
        let at_top = top.item_ix == 0 && top.offset_in_item <= px(0.);
        self.rebuild_at_anchor();
        if at_top {
            self.list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            });
        }
        self.horizontal_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Sets surrounding context. `None` shows every supplied patch line.
    pub fn set_context_lines(&mut self, lines: Option<usize>, cx: &mut Context<Self>) {
        if self.context_lines == lines {
            return;
        }
        self.context_lines = lines;
        self.expanded.iter_mut().for_each(Vec::clear);
        self.rebuild_at_anchor();
        cx.notify();
    }

    /// Reveals all unchanged source while preserving the configured context count.
    pub fn expand_unchanged(&mut self, cx: &mut Context<Self>) {
        for (expanded, file) in self.expanded.iter_mut().zip(&self.files) {
            *expanded = vec![0..file.pairs().len()];
        }
        self.rebuild_at_anchor();
        cx.notify();
    }

    /// Restores the configured context disclosures.
    pub fn collapse_unchanged(&mut self, cx: &mut Context<Self>) {
        self.expanded.iter_mut().for_each(Vec::clear);
        self.rebuild_at_anchor();
        cx.notify();
    }

    /// Collapses the given files to their headers, or expands them, without
    /// emitting a user event. One rebuild covers the whole change; calling
    /// [`Self::set_file_collapsed`] per file rebuilds the rows each time,
    /// which freezes a view of thousands of files.
    pub fn set_files_collapsed(
        &mut self,
        paths: impl IntoIterator<Item = SharedString>,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for path in paths {
            let Some(ix) = self.file_ix(&path) else {
                continue;
            };
            let path = self.files[ix].path().clone();
            changed |= if collapsed {
                self.collapsed.insert(path)
            } else {
                self.collapsed.remove(&path)
            };
        }
        if changed {
            self.rebuild_at_anchor();
            cx.notify();
        }
    }

    /// Collapses every file to its header, or expands them all, in one
    /// rebuild like [`Self::set_files_collapsed`].
    pub fn set_all_files_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        let paths: Vec<SharedString> = self.files.iter().map(|file| file.path().clone()).collect();
        self.set_files_collapsed(paths, collapsed, cx);
    }

    /// Collapses the file at `path` to its header, or expands it, without
    /// emitting a user event.
    pub fn set_file_collapsed(&mut self, path: &str, collapsed: bool, cx: &mut Context<Self>) {
        let Some(file) = self.file_ix(path) else {
            return;
        };
        let path = self.files[file].path().clone();
        let changed = if collapsed {
            self.collapsed.insert(path)
        } else {
            self.collapsed.remove(&path)
        };
        if changed {
            self.rebuild_at_anchor();
            cx.notify();
        }
    }

    /// The resolution of conflict `ix` in the file at `path`, if any.
    /// Use [`DiffFile::conflicts`] to enumerate valid indices; `None` means
    /// unresolved, or that the file or index does not exist.
    pub fn conflict_resolution(&self, path: &str, ix: usize) -> Option<DiffConflictResolution> {
        let file = &self.files[self.file_ix(path)?];
        self.resolutions.get(&(file.path().clone(), ix)).copied()
    }

    /// Resolves conflict `ix` (an index in [`DiffFile::conflicts`]) in the file
    /// at `path`, or clears its resolution
    /// with `None`, without emitting a user event.
    pub fn resolve_conflict(
        &mut self,
        path: &str,
        ix: usize,
        resolution: Option<DiffConflictResolution>,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.file_ix(path) else {
            return;
        };
        if ix >= self.files[file].conflicts().len() {
            return;
        }
        let key = (self.files[file].path().clone(), ix);
        let previous = match resolution {
            Some(resolution) => self.resolutions.insert(key, resolution),
            None => self.resolutions.remove(&key),
        };
        if previous != resolution {
            self.rebuild_at_anchor();
            cx.notify();
        }
    }

    /// The working file with every conflict replaced by its resolution, or
    /// `None` while a conflict is unresolved or `path` names no conflicted file.
    pub fn resolved_text(&self, path: &str) -> Option<String> {
        let file = &self.files[self.file_ix(path)?];
        if file.status() != DiffFileStatus::Conflicted {
            return None;
        }
        let lines = file.lines(DiffSide::Modified);
        let source = file.source(DiffSide::Modified);
        let mut text = String::with_capacity(source.len());
        let mut ix = 0;
        for (conflict_ix, conflict) in file.conflicts().iter().enumerate() {
            let resolution = *self.resolutions.get(&(file.path().clone(), conflict_ix))?;
            for line in &lines[ix..conflict.source_lines().start] {
                text.push_str(&source[line.source()]);
            }
            for range in conflict.kept(resolution) {
                for line in &lines[range] {
                    text.push_str(&source[line.source()]);
                }
            }
            ix = conflict.source_lines().end;
        }
        for line in &lines[ix..] {
            text.push_str(&source[line.source()]);
        }
        Some(text)
    }

    /// Synchronizes source-line selection without emitting a user event.
    /// Clips to supplied patch lines; a range containing none clears selection.
    pub fn set_selected_lines(&mut self, range: Option<DiffLineRange>, cx: &mut Context<Self>) {
        let range = range.and_then(|range| self.clip_range(&range));
        if self.selected_lines == range {
            return;
        }
        self.selection_anchor = range.as_ref().map(DiffLineRange::start_position);
        self.selection_cursor = range.as_ref().map(DiffLineRange::end_position);
        // ideae patch (diff-review)
        if let Some(range) = &range {
            self.hand = Some(range.path().clone());
        }
        self.selection.set_local_selection(range.is_some(), cx);
        self.selected_lines = range;
        cx.notify();
    }

    /// Returns selected source without gutters, diff markers or annotation content.
    pub fn selected_text(&self, cx: &App) -> String {
        if self.selection.has_local_selection(cx)
            && let Some(selected) = self.selected_span()
        {
            return match selected {
                SelectedLines::Side { file, side, lines } => {
                    self.files[file].text_for_lines(side, lines.start, lines.end - 1)
                }
                SelectedLines::Patch { file, patch } => {
                    let file = &self.files[file];
                    let mut text = String::new();
                    for line in &file.patch_lines()[patch] {
                        // An unchanged line reads the same on both sides.
                        let (side, ix) = match line.line(DiffSide::Modified) {
                            Some(ix) => (DiffSide::Modified, ix),
                            None => (
                                DiffSide::Original,
                                line.line(DiffSide::Original).unwrap_or(0),
                            ),
                        };
                        // A side's unterminated final line can precede the
                        // other side's lines in patch order.
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        text.push_str(&file.source(side)[file.lines(side)[ix].source()]);
                    }
                    text
                }
            };
        }
        let Some((file, side, range)) =
            super::selection::selected_source_range(&self.selection, cx)
        else {
            return String::new();
        };
        self.files
            .get(file)
            .and_then(|file| file.source(side).get(range))
            .unwrap_or("")
            .to_owned()
    }

    /// Reveals and scrolls to a source line, expanding its file and hidden
    /// context if needed. The line lands below the pinned file header, not
    /// under it.
    pub fn scroll_to_line(&mut self, position: DiffLinePosition, cx: &mut Context<Self>) {
        if self.line_index(&position).is_none() {
            return;
        }
        if self.collapsed.remove(position.path().as_str()) {
            self.rebuild_at_anchor();
        }
        if self.expand_line(&position).is_some() {
            self.reveal_line(&position);
            self.clear_pinned_header();
            cx.notify();
        }
    }

    /// ideae patch: as [`Self::scroll_to_line`], the line a third down the
    /// view: below the sticky header, with what leads to it above.
    pub fn scroll_to_line_in_view(&mut self, position: DiffLinePosition, cx: &mut Context<Self>) {
        if self.line_index(&position).is_none() {
            return;
        }
        self.scroll_to_line(position, cx);
        self.list.scroll_by(-(self.viewport.height / 3.).round());
    }

    /// Whether the patch carries the source line at `position`, shown or
    /// folded. A line beyond the context the patch was made with is not
    /// there to scroll to.
    pub fn has_line(&self, position: &DiffLinePosition) -> bool {
        self.line_index(position).is_some()
    }

    /// ideae patch: scrolls the view by `distance`, down when positive.
    pub fn scroll_by(&mut self, distance: Pixels, cx: &mut Context<Self>) {
        self.list.scroll_by(distance);
        cx.notify();
    }

    /// The source line on `side` the viewport is at: the line of the
    /// topmost visible row that carries one or, when the viewport shows
    /// no row of that side (it is inside the other side's added or
    /// removed run), the last line of the side above the viewport.
    ///
    /// Rows that carry no line on that side — file headers, hunk
    /// headings, folds, and the other side's changes — are skipped, so a
    /// fold at the top reads as the first line below it. `None` before
    /// the first layout, and at the very top of a patch whose first rows
    /// carry no line of the side. Follow the viewport with
    /// [`DiffEvent::Scrolled`]: the wheel input belongs to the body's
    /// bounce wrapper, which moves the list without the state knowing.
    pub fn top_visible_line(&self, side: DiffSide) -> Option<DiffLinePosition> {
        // A stale offset can sit past the rows (a rebuild that shrank
        // them before the list measured again); nothing is visible then,
        // and the walk below reads every row there is.
        let top = self.list.logical_scroll_top().item_ix.min(self.rows.len());
        let viewport_bottom = self.list.viewport_bounds().bottom();
        let carried = |row: &DisplayRow| -> Option<(usize, usize)> {
            let DisplayRow::Code {
                file,
                original,
                modified,
                ..
            } = row
            else {
                return None;
            };
            match side {
                DiffSide::Original => original.map(|line| (*file, line)),
                DiffSide::Modified => modified.map(|line| (*file, line)),
            }
        };
        // Downward, through the rows the list has rendered inside the
        // viewport: the first that carries a line on the side is the top
        // line a reader sees on it. The walk stops at the first row past
        // the viewport, so the other side's long runs are not skipped
        // into.
        for (ix, row) in self.rows.iter().enumerate().skip(top) {
            let Some(bounds) = self.list.bounds_for_item(ix) else {
                break;
            };
            if bounds.top() >= viewport_bottom {
                break;
            }
            if let Some((file, line_ix)) = carried(row) {
                return self.line_position(file, side, line_ix);
            }
        }
        // The viewport shows no row of the side: the position is the
        // last line of it above the viewport.
        self.rows[..top]
            .iter()
            .rev()
            .filter_map(|row| carried(row))
            .find_map(|(file, line_ix)| self.line_position(file, side, line_ix))
    }

    /// The position of `line_ix` on `side` of the file at `file`.
    fn line_position(
        &self,
        file: usize,
        side: DiffSide,
        line_ix: usize,
    ) -> Option<DiffLinePosition> {
        let file = self.files.get(file)?;
        Some(DiffLinePosition::new(
            file.path().clone(),
            side,
            file.line_number(side, line_ix),
        ))
    }

    /// Scrolls up by the pinned header bar's height, so a line revealed at
    /// the viewport top is readable rather than covered by the overlay. A
    /// painted bar gives the height; before one was painted two code rows
    /// stand in, over-clearing a little rather than leaving the line hidden.
    /// [`reveal_line`](Self::reveal_line) stays exact for anchor restoration,
    /// which must not drift per rebuild.
    fn clear_pinned_header(&self) {
        if !self.sticky_header {
            return;
        }
        let measured = self.pinned_bar;
        if let Some(clearance) = measured.or_else(|| self.row_height.map(|height| height * 2.)) {
            self.list.scroll_by(-clearance);
        }
    }

    /// Scrolls to the header of the file at `path`, a [`DiffFile::path`].
    /// ideae patch: the file whose rows are at the top of the view.
    pub fn top_file(&self) -> Option<SharedString> {
        let row = self.rows.get(self.list.logical_scroll_top().item_ix)?;
        self.files.get(row.file()).map(|file| file.path().clone())
    }

    /// ideae patch: the file being read: the one of the cursor (see `hand`)
    /// while any of it is in view, else the one at the top of the view.
    pub fn file_at_hand(&self) -> Option<SharedString> {
        self.hand.clone().filter(|path| self.file_in_view(path)).or_else(|| self.top_file())
    }

    /// ideae patch: whether a row of the file at `path` is in view.
    fn file_in_view(&self, path: &str) -> bool {
        let Some(file) = self.file_ix(path) else {
            return false;
        };
        let Some(start) = self.header_rows.get(file).copied() else {
            return false;
        };
        let end = self.header_rows.get(file + 1).copied().unwrap_or(self.rows.len());
        let top = self.list.logical_scroll_top().item_ix;
        if start <= top {
            return top < end;
        }
        let view = self.list.viewport_bounds();
        self.list.bounds_for_item(start).is_some_and(|row| row.top() < view.bottom())
    }

    pub fn scroll_to_file(&mut self, path: &str, cx: &mut Context<Self>) {
        self.hand = None;
        let Some(item_ix) = self
            .file_ix(path)
            .and_then(|file| self.header_rows.get(file).copied())
        else {
            return;
        };
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// Moves to the next changed group after the current viewport, across files,
    /// wrapping to the first once the list is scrolled to its end.
    pub fn next_change(&mut self, cx: &mut Context<Self>) {
        self.move_change(true, cx);
    }
    /// Moves to the previous changed group before the current viewport, across files.
    pub fn previous_change(&mut self, cx: &mut Context<Self>) {
        self.move_change(false, cx);
    }

    /// Reveals part or all of a collapsed unchanged range.
    pub(crate) fn expand_fold(
        &mut self,
        file: usize,
        pairs: Range<usize>,
        expansion: FoldExpansion,
        cx: &mut Context<Self>,
    ) {
        // ideae patch (diff-review)
        let lines = self.expansion_lines_in(cx);
        let revealed = match expansion {
            FoldExpansion::All => pairs,
            FoldExpansion::Up => pairs.end.saturating_sub(lines).max(pairs.start)..pairs.end,
            FoldExpansion::Down => pairs.start..(pairs.start + lines).min(pairs.end),
        };
        if let Some(expanded) = self.expanded.get_mut(file) {
            expanded.push(revealed);
            self.rebuild_at_anchor();
            cx.notify();
        }
    }

    /// Resolves a conflict from its heading and reports the user's change.
    pub(crate) fn choose_conflict(
        &mut self,
        file: usize,
        ix: usize,
        resolution: Option<DiffConflictResolution>,
        cx: &mut Context<Self>,
    ) {
        let path = self.files[file].path().clone();
        self.resolve_conflict(&path, ix, resolution, cx);
        cx.emit(DiffEvent::ConflictResolved(path, ix));
    }

    /// Toggles a file from its header and reports the user's change.
    pub(crate) fn toggle_file_collapsed(&mut self, file: usize, cx: &mut Context<Self>) {
        let path = self.files[file].path().clone();
        let collapsed = !self.collapsed.contains(&path);
        self.set_file_collapsed(&path, collapsed, cx);
        if collapsed {
            self.show_collapsed_header(file);
        }
        cx.emit(if collapsed {
            DiffEvent::FileCollapsed(path)
        } else {
            DiffEvent::FileExpanded(path)
        });
    }

    /// A collapse from the pinned bar removes the rows the viewport showed,
    /// leaving the collapsed file's header above the viewport and some other
    /// file on screen. Scroll the header into view. A collapse from the
    /// header row itself leaves the list where it is: the row sits at or
    /// below the viewport top already.
    fn show_collapsed_header(&mut self, file: usize) {
        let Some(&header) = self.header_rows.get(file) else {
            return;
        };
        let top = self.list.logical_scroll_top();
        if top.item_ix > header || (top.item_ix == header && top.offset_in_item > px(0.)) {
            self.list.scroll_to(ListOffset {
                item_ix: header,
                offset_in_item: px(0.),
            });
        }
    }

    /// Starts a line-number selection gesture, extending the current anchor in
    /// the same file when `extend` is set.
    pub(crate) fn begin_line_selection(
        &mut self,
        position: DiffLinePosition,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.line_index(&position).is_none() {
            return;
        }
        let anchor = self
            .selection_anchor
            .clone()
            .filter(|anchor| extend && self.can_extend(anchor, &position))
            .unwrap_or_else(|| position.clone());
        TextSelection::clear(window, cx);
        window.focus(&self.focus, cx);
        self.selecting = true;
        cx.emit(DiffEvent::SelectionStarted(range_between(
            &anchor, &position,
        )));
        self.select_user_range(anchor, position, cx);
    }

    /// Extends an active line-number gesture to `position` in the same file.
    pub(crate) fn drag_line_selection(
        &mut self,
        position: DiffLinePosition,
        cx: &mut Context<Self>,
    ) {
        let Some(anchor) = self.selection_anchor.clone() else {
            return;
        };
        if !self.selecting
            || !self.can_extend(&anchor, &position)
            || self.selection_cursor.as_ref() == Some(&position)
            || self.line_index(&position).is_none()
        {
            return;
        }
        self.select_user_range(anchor, position, cx);
    }

    /// Whether a selection anchored at `anchor` may extend to `position`:
    /// within one file, and across sides only in Unified mode, whose rows
    /// follow patch order.
    fn can_extend(&self, anchor: &DiffLinePosition, position: &DiffLinePosition) -> bool {
        anchor.path() == position.path()
            && (anchor.side() == position.side() || self.mode == DiffMode::Unified)
    }

    /// Finishes an active line-number gesture.
    pub(crate) fn end_line_selection(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.selecting) {
            return;
        }
        if let Some(range) = self.selected_lines.clone() {
            cx.emit(DiffEvent::SelectionEnded(range));
        }
    }

    /// Selects one line, or extends to it, as a complete gesture.
    #[cfg(test)]
    pub(crate) fn click_line(
        &mut self,
        position: DiffLinePosition,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_line_selection(position, extend, window, cx);
        self.end_line_selection(cx);
    }

    pub(crate) fn keyboard_select(
        &mut self,
        direction: isize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((file, side)) = self.active_side(cx) else {
            return;
        };
        let count = self.files[file].lines_count(side);
        let ix = self
            .selection_cursor
            .as_ref()
            .filter(|position| {
                position.side() == side && self.file_ix(position.path()) == Some(file)
            })
            .and_then(|position| self.line_index(position))
            .map(|ix| ix.saturating_add_signed(direction).min(count - 1))
            .unwrap_or(0);
        let position = self.position(file, side, ix);
        let anchor = self
            .selection_anchor
            .clone()
            .filter(|anchor| extend && anchor.path() == position.path())
            .unwrap_or_else(|| position.clone());
        TextSelection::clear(window, cx);
        window.focus(&self.focus, cx);
        let range = self.select_user_range(anchor, position.clone(), cx);
        cx.emit(DiffEvent::SelectionEnded(range));
        if let Some(row) = self.expand_line(&position) {
            self.list.scroll_to_reveal_item(row);
        }
    }

    pub(crate) fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((file, side)) = self.active_side(cx) else {
            return;
        };
        let count = self.files[file].lines_count(side);
        TextSelection::clear(window, cx);
        window.focus(&self.focus, cx);
        let range = self.select_user_range(
            self.position(file, side, 0),
            self.position(file, side, count - 1),
            cx,
        );
        cx.emit(DiffEvent::SelectionEnded(range));
    }

    /// The selected lines, resolved for membership tests.
    pub(crate) fn selected_span(&self) -> Option<SelectedLines> {
        // ideae patch (diff-review)
        self.span_of(self.selected_lines.as_ref()?)
    }

    pub(crate) fn current_span(&self) -> Option<SelectedLines> {
        self.span_of(self.current_lines.as_ref()?)
    }

    fn span_of(&self, range: &DiffLineRange) -> Option<SelectedLines> {
        let file = self.file_ix(range.path())?;
        if range.is_single_side() {
            let (start, end) = (
                range.start().min(range.end()),
                range.start().max(range.end()),
            );
            return Some(SelectedLines::Side {
                file,
                side: range.side(),
                lines: start..end + 1,
            });
        }
        let document = &self.files[file];
        let start = document.patch_ix(
            range.side(),
            document.line_index(range.side(), range.start())?,
        );
        let end = document.patch_ix(
            range.end_side(),
            document.line_index(range.end_side(), range.end())?,
        );
        Some(SelectedLines::Patch {
            file,
            patch: start.min(end)..start.max(end) + 1,
        })
    }

    /// Records the window that renders this state, for clearing its text selection.
    pub(crate) fn set_window(&mut self, window: WindowId) {
        self.window = Some(window);
    }

    /// Updates width and row-height measurement when fonts or layout change.
    /// Returns whether content width must be measured again.
    pub(crate) fn update_layout(&mut self, key: LayoutKey, row_height: Pixels) -> bool {
        if self.layout.as_ref() == Some(&key) {
            return false;
        }
        if self.layout.is_some() {
            self.list.remeasure();
        }
        self.layout = Some(key);
        self.row_height = Some(row_height);
        self.apply_row_height_hint();
        true
    }

    /// Re-measures rows whose annotations were added, removed or replaced.
    /// Visible rows are re-measured every frame, so content changes inside an
    /// annotation need no notification.
    pub(crate) fn sync_annotations(&mut self, annotations: &[DiffAnnotation]) {
        let current = annotations
            .iter()
            .map(|annotation| {
                (
                    annotation.position().cloned(),
                    annotation.path().clone(),
                    annotation.id().clone(),
                )
            })
            .collect::<HashSet<_>>();
        if current == self.annotations {
            return;
        }
        let rows = current
            .symmetric_difference(&self.annotations)
            .filter_map(|(position, path, _)| match position {
                Some(position) => self.source_row(position),
                None => self
                    .file_ix(path)
                    .and_then(|file| self.header_rows.get(file).copied()),
            })
            .collect::<Vec<_>>();
        for row in rows {
            self.list.remeasure_items(row..row + 1);
        }
        self.annotations = current;
    }

    pub(crate) fn position(&self, file: usize, side: DiffSide, ix: usize) -> DiffLinePosition {
        let document = &self.files[file];
        DiffLinePosition::new(
            document.path().clone(),
            side,
            document.line_number(side, ix),
        )
    }

    fn file_ix(&self, path: &str) -> Option<usize> {
        self.file_ixs.get(path).copied()
    }

    fn line_index(&self, position: &DiffLinePosition) -> Option<usize> {
        self.files[self.file_ix(position.path())?].line_index(position.side(), position.line())
    }

    /// Clips a range to supplied lines, normalizing a single-side range.
    fn clip_range(&self, range: &DiffLineRange) -> Option<DiffLineRange> {
        let file = &self.files[self.file_ix(range.path())?];
        let first_at_or_after = |side: DiffSide, line: usize| {
            let lines = file.lines(side);
            lines
                .get(lines.partition_point(|source| source.line_number() < line))
                .map(|source| source.line_number())
        };
        let last_at_or_before = |side: DiffSide, line: usize| {
            let lines = file.lines(side);
            lines
                .partition_point(|source| source.line_number() <= line)
                .checked_sub(1)
                .map(|ix| lines[ix].line_number())
        };
        if range.is_single_side() {
            let (start, end) = (
                range.start().min(range.end()),
                range.start().max(range.end()),
            );
            let start = first_at_or_after(range.side(), start)?;
            let end = last_at_or_before(range.side(), end)?;
            return (start <= end)
                .then(|| DiffLineRange::new(range.path().clone(), range.side(), start, end));
        }
        let start = first_at_or_after(range.side(), range.start())
            .or_else(|| last_at_or_before(range.side(), range.start()))?;
        let end = last_at_or_before(range.end_side(), range.end())
            .or_else(|| first_at_or_after(range.end_side(), range.end()))?;
        Some(
            DiffLineRange::new(range.path().clone(), range.side(), start, end)
                .with_end_side(range.end_side()),
        )
    }

    fn selection_is_local(&self, cx: &App) -> bool {
        let entity = Some(self.selection.entity_id());
        self.selection
            .snapshot(cx)
            .is_some_and(|snapshot| snapshot.anchor().entity_id() == entity)
    }

    /// The file and side that keyboard selection and Select All act on.
    fn active_side(&self, cx: &App) -> Option<(usize, DiffSide)> {
        let (file, side) = self
            .selection_cursor
            .as_ref()
            .and_then(|cursor| Some((self.file_ix(cursor.path())?, Some(cursor.side()))))
            .filter(|_| self.selected_lines.is_some())
            .or_else(|| {
                super::selection::selected_source_range(&self.selection, cx)
                    .map(|(file, side, _)| (file, Some(side)))
            })
            .or_else(|| {
                let top = self.list.logical_scroll_top().item_ix;
                self.rows.get(top).map(|row| (row.file(), None))
            })?;
        let document = self.files.get(file)?;
        let side = side.unwrap_or(if document.lines_count(DiffSide::Modified) > 0 {
            DiffSide::Modified
        } else {
            DiffSide::Original
        });
        (document.lines_count(side) > 0).then_some((file, side))
    }

    fn expand_line(&mut self, position: &DiffLinePosition) -> Option<usize> {
        let row = self.source_row(position)?;
        if let Some(DisplayRow::Fold { file, pairs }) = self.rows.get(row) {
            let (file, pairs) = (*file, pairs.clone());
            self.expanded[file].push(pairs);
            self.rebuild_at_anchor();
        }
        self.source_row(position)
    }

    /// Selects from `anchor` to `cursor` in one file and reports a change.
    fn select_user_range(
        &mut self,
        anchor: DiffLinePosition,
        cursor: DiffLinePosition,
        cx: &mut Context<Self>,
    ) -> DiffLineRange {
        let range = range_between(&anchor, &cursor);
        // ideae patch (diff-review)
        self.hand = Some(cursor.path().clone());
        let changed = self.selected_lines.as_ref() != Some(&range);
        self.selected_lines = Some(range.clone());
        self.selection_anchor = Some(anchor);
        self.selection_cursor = Some(cursor);
        self.selection.set_local_selection(true, cx);
        if changed {
            cx.emit(DiffEvent::SelectionChanged(Some(range.clone())));
        }
        cx.notify();
        range
    }

    fn move_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top().item_ix;
        let groups = &self.change_rows;
        let target = if forward {
            // Scrolled to the end, the list clamps any later change below the
            // top, so the top never passes it and the key would stop there.
            // The last row's bounds answer even when the rows above the
            // viewport were never measured, as after a jump to the end.
            let at_end = self
                .list
                .item_count()
                .checked_sub(1)
                .and_then(|last| self.list.bounds_for_item(last))
                .is_some_and(|last| last.bottom() <= self.list.viewport_bounds().bottom());
            groups
                .get(groups.partition_point(|ix| *ix <= top))
                .copied()
                .filter(|_| !at_end)
                .or(groups.first().copied())
        } else {
            groups
                .partition_point(|ix| *ix < top)
                .checked_sub(1)
                .and_then(|ix| groups.get(ix))
                .copied()
                .or(groups.last().copied())
        };
        if let Some(ix) = target {
            self.list.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.),
            });
            cx.notify();
        }
    }

    /// The source line shown by a row, looking past headers within its file.
    fn row_position(&self, ix: usize) -> Option<DiffLinePosition> {
        let row = self.rows.get(ix)?;
        let file = row.file();
        let pair_position = |original: Option<usize>, modified: Option<usize>| {
            modified
                .map(|ix| self.position(file, DiffSide::Modified, ix))
                .or_else(|| original.map(|ix| self.position(file, DiffSide::Original, ix)))
        };
        match row {
            DisplayRow::Code {
                original, modified, ..
            } => pair_position(*original, *modified),
            DisplayRow::Fold { pairs, .. } => self.files[file]
                .pairs()
                .get(pairs.start)
                .and_then(|pair| pair_position(pair.original(), pair.modified())),
            DisplayRow::File(_)
            | DisplayRow::Notice(_)
            | DisplayRow::Hunk { .. }
            // ideae patch (diff-review): tail
            | DisplayRow::Tail { .. }
            | DisplayRow::Conflict { .. } => self
                .rows
                .get(ix + 1)
                .filter(|next| next.file() == file)
                .and_then(|_| self.row_position(ix + 1)),
        }
    }

    pub(crate) fn source_row(&self, position: &DiffLinePosition) -> Option<usize> {
        let rows = self.file_rows.get(self.file_ix(position.path())?)?;
        let rows = match position.side() {
            DiffSide::Original => &rows.original,
            DiffSide::Modified => &rows.modified,
        };
        rows.get(self.line_index(position)?).copied().flatten()
    }

    fn reveal_line(&self, position: &DiffLinePosition) {
        if let Some(item_ix) = self.source_row(position) {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
        }
    }

    /// Rebuilds rows and restores the source line at the top of the viewport.
    fn rebuild_at_anchor(&mut self) {
        let anchor = self.row_position(self.list.logical_scroll_top().item_ix);
        self.rebuild(false);
        if let Some(anchor) = anchor {
            self.reveal_line(&anchor);
        }
    }

    /// Projects rows. Without `reset`, only the changed middle is spliced so
    /// measured heights of unchanged rows survive disclosure changes.
    fn rebuild(&mut self, reset: bool) {
        let rows = self.project_rows();
        self.file_rows = source_rows(&self.files, &rows);
        self.change_rows = changed_groups(&rows);
        self.header_rows = rows
            .iter()
            .enumerate()
            .filter_map(|(ix, row)| matches!(row, DisplayRow::File(_)).then_some(ix))
            .collect();
        // ideae patch (diff-review): a header re-measured when the room above it changed
        let frames = self.frames_of(rows.len());
        // A header whose room above it changed (the file before folded or
        // opened) is laid out again, though its row is the same.
        let moved: Vec<usize> = match reset {
            true => Vec::new(),
            false => frames.iter().zip(self.frames.iter()).filter(|(now, was)| now.header == was.header && now.gap != was.gap).map(|(now, _)| now.header).collect(),
        };
        self.frames = Rc::new(frames);
        if reset {
            self.list.reset(rows.len());
        } else {
            let old = &self.rows;
            let prefix = old.iter().zip(&rows).take_while(|(a, b)| a == b).count();
            let suffix = old
                .iter()
                .rev()
                .zip(rows.iter().rev())
                .take(old.len().min(rows.len()) - prefix)
                .take_while(|(a, b)| a == b)
                .count();
            self.list
                .splice(prefix..old.len() - suffix, rows.len() - prefix - suffix);
        }
        self.rows = Rc::new(rows);
        // ideae patch (diff-review): a header re-measured when the room above it changed
        for row in moved {
            self.list.remeasure_items(row..row + 1);
        }
        self.apply_row_height_hint();
    }

    fn project_rows(&self) -> Vec<DisplayRow> {
        let mut rows = Vec::new();
        for (ix, file) in self.files.iter().enumerate() {
            rows.push(DisplayRow::File(ix));
            if self.collapsed.contains(file.path()) {
                continue;
            }
            if file.pairs().is_empty() {
                rows.push(DisplayRow::Notice(ix));
            } else if file.status() == DiffFileStatus::Unchanged {
                rows.extend((0..file.pairs().len()).map(|line| DisplayRow::Code {
                    file: ix,
                    original: None,
                    modified: Some(line),
                    changed: false,
                }));
            } else if file.status() == DiffFileStatus::Conflicted {
                let resolutions = (0..file.conflicts().len())
                    .map(|conflict| {
                        self.resolutions
                            .get(&(file.path().clone(), conflict))
                            .copied()
                    })
                    .collect::<Vec<_>>();
                let visible = visible_pairs(
                    file,
                    self.context_lines,
                    self.min_collapsed_lines,
                    &self.expanded[ix],
                );
                project_conflicts(&mut rows, ix, file, &visible, &resolutions);
            } else {
                project_file(
                    &mut rows,
                    ix,
                    file,
                    self.mode,
                    self.context_lines,
                    self.min_collapsed_lines,
                    &self.expanded[ix],
                );
                // ideae patch: lines may follow the last change: asked for below it.
                if self.more_context && file.may_go_on(PATCH_CONTEXT) {
                    rows.push(DisplayRow::Tail { file: ix });
                }
            }
        }
        rows
    }

    /// Applies the row-height hint again once the list has laid out at a new
    /// width. Returns whether it did, so the frame must be laid out again.
    ///
    /// A list that lays out at a new width forgets every row height, hints
    /// included, which happens on its first layout too. The patch then
    /// measures only the rows rendered so far, and scrolling stops once the
    /// last of them reaches the bottom of the viewport. Call this after the
    /// list's prepaint, so the hint is back before the next wheel event.
    pub(crate) fn keep_row_height_hint(&mut self) -> bool {
        let width = self.list.viewport_bounds().size.width;
        if self.row_height.is_none() || self.hinted_width == Some(width) {
            return false;
        }
        self.hinted_width = Some(width);
        self.apply_row_height_hint();
        true
    }

    /// Gives unmeasured rows a code-row height so the scrollbar is sized for
    /// the whole patch before every row has been rendered.
    fn apply_row_height_hint(&self) {
        if let Some(height) = self.row_height {
            let _ = self.list.clone().with_uniform_item_height(height);
        }
    }

    /// Discards prepared emphasis after files or options change.
    fn reset_presentation(&mut self) {
        self.presentations = vec![None; self.files.len()];
        self.presentation_generation += 1;
        self.preparing = None;
        self._presentation = Task::ready(());
    }

    /// Prepares syntax and inline emphasis for files that lack it, one file at
    /// a time on the background executor, reusing highlighters per language.
    /// Starts on first render, so builders applied after `new` take effect.
    pub(crate) fn ensure_presentation(&mut self, cx: &mut Context<Self>) {
        let generation = self.presentation_generation;
        if self.preparing == Some(generation) {
            return;
        }
        let pending = self
            .presentations
            .iter()
            .enumerate()
            .filter(|(_, presentation)| presentation.is_none())
            .map(|(ix, _)| (ix, self.files[ix].clone()))
            .collect::<Vec<_>>();
        if pending.is_empty() {
            return;
        }
        let options = self.presentation_options;
        let custom = self.syntax_highlighter.clone();
        // ideae patch (diff-review): declarations
        let source = self.structure_source.clone();
        self.preparing = Some(generation);
        self._presentation = cx.spawn(async move |this, cx| {
            let mut highlighters = Some(SyntaxHighlighters::default());
            for (ix, file) in pending {
                let mut moved = highlighters.take();
                let custom = custom.clone();
                let source = source.clone();
                let prepare = async move {
                    let presentation = FilePresentation::prepare(
                        &file,
                        options,
                        moved.get_or_insert_default(),
                        custom.as_ref(),
                    );
                    // ideae patch (diff-review): declarations
                    let presentation = match &source {
                        Some(source) => presentation.with_structure(source(&file)),
                        None => presentation,
                    };
                    (presentation, moved)
                };
                #[cfg(all(target_family = "wasm", feature = "tree-sitter"))]
                let prepared = cx.foreground_executor().spawn(prepare);
                #[cfg(not(all(target_family = "wasm", feature = "tree-sitter")))]
                let prepared = cx.background_executor().spawn(prepare);
                let (presentation, returned) = prepared.await;
                highlighters = returned;
                let current = this.update(cx, |state, cx| {
                    if state.presentation_generation != generation {
                        return false;
                    }
                    if let Some(slot) = state.presentations.get_mut(ix) {
                        *slot = Some(Arc::new(presentation));
                    }
                    cx.notify();
                    true
                });
                if !matches!(current, Ok(true)) {
                    return;
                }
            }
        });
    }
}

/// The range from `anchor` to `cursor`, normalized when both are on one side.
fn range_between(anchor: &DiffLinePosition, cursor: &DiffLinePosition) -> DiffLineRange {
    if anchor.side() == cursor.side() {
        DiffLineRange::new(
            cursor.path().clone(),
            cursor.side(),
            anchor.line().min(cursor.line()),
            anchor.line().max(cursor.line()),
        )
    } else {
        DiffLineRange::new(
            cursor.path().clone(),
            anchor.side(),
            anchor.line(),
            cursor.line(),
        )
        .with_end_side(cursor.side())
    }
}

fn file_ixs(files: &[DiffFile]) -> HashMap<SharedString, usize> {
    let mut ixs = HashMap::with_capacity(files.len());
    for (ix, file) in files.iter().enumerate() {
        ixs.entry(file.path().clone()).or_insert(ix);
    }
    ixs
}

/// Every source line maps to its code row or the disclosure hiding it; lines
/// of a collapsed file have no row. Disjoint folds visit each pair once, so
/// building the maps is linear.
fn source_rows(files: &[DiffFile], rows: &[DisplayRow]) -> Vec<FileRows> {
    let mut file_rows = files
        .iter()
        .map(|file| FileRows {
            original: vec![None; file.lines_count(DiffSide::Original)],
            modified: vec![None; file.lines_count(DiffSide::Modified)],
        })
        .collect::<Vec<_>>();
    for (row_ix, row) in rows.iter().enumerate() {
        let mut map = |file: usize, original: Option<usize>, modified: Option<usize>| {
            if let Some(line) = original {
                file_rows[file].original[line] = Some(row_ix);
            }
            if let Some(line) = modified {
                file_rows[file].modified[line] = Some(row_ix);
            }
        };
        match row {
            DisplayRow::Code {
                file,
                original,
                modified,
                ..
            } => map(*file, *original, *modified),
            DisplayRow::Fold { file, pairs } => {
                for pair in &files[*file].pairs()[pairs.clone()] {
                    map(*file, pair.original(), pair.modified());
                }
            }
            DisplayRow::File(_)
            | DisplayRow::Notice(_)
            | DisplayRow::Hunk { .. }
            // ideae patch (diff-review): tail
            | DisplayRow::Tail { .. }
            | DisplayRow::Conflict { .. } => {}
        }
    }
    file_rows
}

fn changed_groups(rows: &[DisplayRow]) -> Vec<usize> {
    let changed = |row: &DisplayRow| matches!(row, DisplayRow::Code { changed: true, .. });
    rows.iter()
        .enumerate()
        .filter_map(|(ix, row)| {
            (changed(row)
                && (ix == 0 || !changed(&rows[ix - 1]) || rows[ix - 1].file() != row.file()))
            .then_some(ix)
        })
        .collect()
}

const SIDE_BIT: u64 = 1 << 40;
const OFFSET_MASK: u64 = SIDE_BIT - 1;

/// Packs a source offset into a selection key, ordered by file, side and offset.
pub(crate) fn encode_key(file: usize, side: DiffSide, offset: usize) -> u64 {
    ((file as u64) << 41)
        | if side == DiffSide::Modified {
            SIDE_BIT
        } else {
            0
        }
        | (offset as u64 & OFFSET_MASK)
}
pub(crate) fn decode_key(key: u64) -> (usize, DiffSide, usize) {
    (
        (key >> 41) as usize,
        if key & SIDE_BIT == 0 {
            DiffSide::Original
        } else {
            DiffSide::Modified
        },
        (key & OFFSET_MASK) as usize,
    )
}

/// The end of the hunk containing each pair; a fixture without hunks is one.
fn hunk_ends(document: &DiffFile) -> Vec<usize> {
    let pairs = document.pairs();
    let mut hunk_end = vec![pairs.len(); pairs.len()];
    for hunk in document.hunks() {
        hunk_end[hunk.pairs()].fill(hunk.pairs().end);
    }
    hunk_end
}

/// Which pairs show as code: changes with their context, expanded ranges,
/// and collapsed ranges shorter than `min_collapsed_lines`.
fn visible_pairs(
    document: &DiffFile,
    context: Option<usize>,
    min_collapsed_lines: usize,
    expanded: &[Range<usize>],
) -> Vec<bool> {
    let pairs = document.pairs();
    let hunks = document.hunks();
    let mut hunk_end = vec![pairs.len(); pairs.len()];
    let mut hunk_start = vec![0; pairs.len()];
    for hunk in hunks {
        hunk_start[hunk.pairs()].fill(hunk.pairs().start);
        hunk_end[hunk.pairs()].fill(hunk.pairs().end);
    }
    // Interval boundaries avoid repeatedly filling overlapping context windows.
    // Projection remains linear in source lines plus the number of disclosures.
    let mut boundaries = vec![0isize; pairs.len() + 1];
    if let Some(context) = context {
        let mut ix = 0;
        while ix < pairs.len() {
            if !pairs[ix].is_changed() {
                ix += 1;
                continue;
            }
            let start = ix;
            while ix < pairs.len() && ix < hunk_end[start] && pairs[ix].is_changed() {
                ix += 1;
            }
            boundaries[start.saturating_sub(context).max(hunk_start[start])] += 1;
            boundaries[ix.saturating_add(context).min(hunk_end[start])] -= 1;
        }
    } else {
        boundaries[0] += 1;
        boundaries[pairs.len()] -= 1;
    }
    for range in expanded {
        let start = range.start.min(pairs.len());
        let end = range.end.min(pairs.len());
        if start < end {
            boundaries[start] += 1;
            boundaries[end] -= 1;
        }
    }
    let mut active = 0;
    let mut visible = boundaries[..pairs.len()]
        .iter()
        .map(|boundary| {
            active += boundary;
            active > 0
        })
        .collect::<Vec<_>>();
    // A disclosure shorter than the threshold would hide almost nothing.
    let mut ix = 0;
    while ix < pairs.len() {
        if visible[ix] {
            ix += 1;
            continue;
        }
        let start = ix;
        while ix < pairs.len() && ix < hunk_end[start] && !visible[ix] {
            ix += 1;
        }
        if ix - start < min_collapsed_lines {
            visible[start..ix].fill(true);
        }
    }
    visible
}

fn project_file(
    rows: &mut Vec<DisplayRow>,
    file: usize,
    document: &DiffFile,
    mode: DiffMode,
    context: Option<usize>,
    min_collapsed_lines: usize,
    expanded: &[Range<usize>],
) {
    let pairs = document.pairs();
    let hunks = document.hunks();
    let hunk_end = hunk_ends(document);
    let visible = visible_pairs(document, context, min_collapsed_lines, expanded);
    let mut hunk_ix = 0;
    let mut ix = 0;
    while ix < pairs.len() {
        while let Some(hunk) = hunks.get(hunk_ix) {
            if hunk.pairs().start != ix {
                break;
            }
            rows.push(DisplayRow::Hunk {
                file,
                hunk: hunk_ix,
            });
            hunk_ix += 1;
        }
        if !visible[ix] {
            let start = ix;
            while ix < pairs.len() && ix < hunk_end[start] && !visible[ix] {
                ix += 1;
            }
            rows.push(DisplayRow::Fold {
                file,
                pairs: start..ix,
            });
        } else if mode == DiffMode::Unified && pairs[ix].is_changed() {
            let start = ix;
            while ix < pairs.len() && ix < hunk_end[start] && pairs[ix].is_changed() {
                ix += 1;
            }
            for pair in &pairs[start..ix] {
                if let Some(original) = pair.original() {
                    rows.push(DisplayRow::Code {
                        file,
                        original: Some(original),
                        modified: None,
                        changed: true,
                    });
                }
            }
            for pair in &pairs[start..ix] {
                if let Some(modified) = pair.modified() {
                    rows.push(DisplayRow::Code {
                        file,
                        original: None,
                        modified: Some(modified),
                        changed: true,
                    });
                }
            }
        } else {
            let pair = pairs[ix];
            rows.push(DisplayRow::Code {
                file,
                original: pair.original(),
                modified: pair.modified(),
                changed: pair.is_changed(),
            });
            ix += 1;
        }
    }
}

/// Projects a conflicted working file: shared lines fold like context, and
/// each conflict shows its parts, or only the kept lines once resolved.
fn project_conflicts(
    rows: &mut Vec<DisplayRow>,
    file: usize,
    document: &DiffFile,
    visible: &[bool],
    resolutions: &[Option<DiffConflictResolution>],
) {
    // Each line of a conflicted file is its own pair.
    let code = |line: usize, changed: bool| DisplayRow::Code {
        file,
        original: None,
        modified: Some(line),
        changed,
    };
    let conflicts = document.conflicts();
    let mut next = 0;
    let mut ix = 0;
    while ix < visible.len() {
        if let Some(conflict) = conflicts.get(next)
            && conflict.source_lines().start == ix
        {
            match resolutions[next] {
                None => {
                    for part in [
                        ConflictPart::Current,
                        ConflictPart::Base,
                        ConflictPart::Incoming,
                    ] {
                        if let Some(lines) = conflict.part(part) {
                            rows.push(DisplayRow::Conflict {
                                file,
                                conflict: next,
                                part,
                            });
                            rows.extend(lines.map(|line| code(line, true)));
                        }
                    }
                }
                Some(resolution) => {
                    rows.push(DisplayRow::Conflict {
                        file,
                        conflict: next,
                        part: ConflictPart::Current,
                    });
                    for lines in conflict.kept(resolution) {
                        rows.extend(lines.map(|line| code(line, false)));
                    }
                }
            }
            ix = conflict.source_lines().end;
            next += 1;
            continue;
        }
        if visible[ix] {
            rows.push(code(ix, false));
            ix += 1;
            continue;
        }
        let start = ix;
        while ix < visible.len() && !visible[ix] {
            ix += 1;
        }
        rows.push(DisplayRow::Fold {
            file,
            pairs: start..ix,
        });
    }
}
