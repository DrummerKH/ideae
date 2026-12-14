//! ideae patch: what ideae puts in the gutter beside the line numbers: a
//! column of notes left of them (who last changed each line) and the
//! bookmarked lines, which follow the edits made around them.

use std::{ops::Range, rc::Rc};

use gpui::{AnyView, App, Context, Hsla, Pixels, Point, SharedString, Window, px};

use super::{InputBaseState, Rope, RopeExt as _, kind::InputModeKind};

/// Room between the notes and the line numbers.
pub(super) const NOTE_GAP: Pixels = px(10.);

/// A note by each buffer row, in a column `chars` wide.
pub struct GutterNotes {
    pub chars: usize,
    pub rows: Vec<Option<GutterNote>>,
}

#[derive(Clone)]
pub struct GutterNote {
    /// Empty on a row that goes on with the note above it.
    pub text: SharedString,
    /// The note of the run the row is in: shown on the top row in view when
    /// the run began above it.
    pub run: SharedString,
    pub color: Hsla,
    /// Behind the note, the row's height.
    pub tint: Option<Hsla>,
}

/// The pointer over a note of the gutter, with where it is in the window,
/// or a click on one: by buffer row. `Change` is a click on the mark of a
/// change (see [`super::LineMarks`]) at the gutter's right edge.
pub enum GutterEvent {
    Hover(Option<(usize, Point<Pixels>)>),
    Click(usize),
    Change(usize),
    /// ideae patch (hierarchy-marks): a click on a declaration's mark of its hierarchy: the
    /// row it was given at, which edits since may have moved.
    Hierarchy(usize),
}

/// ideae patch (hierarchy-marks): a declaration's place among its kin, as an
/// image drawn in its own colors: one for a dark theme, one for a light.
#[derive(Clone, Debug)]
pub struct HierarchyMark {
    pub icon: SharedString,
    pub light_icon: SharedString,
}

pub(super) type GutterListener = Rc<dyn Fn(&GutterEvent, &mut Window, &mut App)>;
pub(super) type ChangeTooltip = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

#[derive(Default)]
pub(super) struct Gutter {
    pub(super) notes: Option<Rc<GutterNotes>>,
    pub(super) listener: Option<GutterListener>,
    pub(super) hovered: Option<usize>,
    /// The row of the last right press in the gutter, for its menu.
    pub(super) pressed: Option<usize>,
    /// Where the bookmarked lines are, as offsets into the text that edits
    /// move; None leaves no room for them.
    pub(super) bookmarks: Option<Vec<usize>>,
    pub(super) bookmark_color: Hsla,
    /// Their rows, drawn as gutter icons by a line decorations collection.
    pub(super) bookmark_icons: Option<(Rc<BookmarkIcons>, crate::input::LineDecorationCollection)>,
    /// Shown over a change's mark.
    pub(super) change_tooltip: Option<ChangeTooltip>,
    /// ideae patch (hierarchy-marks): declarations' marks of their kin, by the offset of their
    /// line's start, which edits move, with the row each was given at. In the
    /// gutter icons' column, drawn with their click targets (element.rs), not
    /// as line decorations, which take one color.
    pub(super) hierarchy: Vec<(usize, HierarchyMark, usize)>,
    /// ideae patch (hierarchy-marks): where they are drawn, as edits and bookmarks left them:
    /// (row, the row given, the mark's place in `hierarchy`), by row.
    pub(super) hierarchy_rows: Vec<(usize, usize, usize)>,
}

/// The bookmarked rows as line decorations: an icon in the gutter's icons column.
#[derive(Default)]
pub(super) struct BookmarkIcons {
    rows: std::cell::RefCell<Vec<usize>>,
    color: std::cell::Cell<Hsla>,
}

const BOOKMARK_ICON: &str = "icons/bookmark.svg";

impl crate::input::LineDecorationProvider for BookmarkIcons {
    fn line_decorations(&self, rows: Range<usize>, _: &App) -> Vec<crate::input::LineDecoration> {
        let color = self.color.get();
        self.rows
            .borrow()
            .iter()
            .filter(|row| rows.contains(row))
            .map(|&row| crate::input::LineDecoration::new(row).with_gutter_icon(BOOKMARK_ICON, color))
            .collect()
    }

    fn has_gutter_icons(&self) -> bool {
        true
    }
}

/// Where an offset is after `range` was replaced by `new_len` bytes. Text
/// put in right at it pushes it on: a line opened above a bookmarked one
/// leaves the bookmark with its text.
pub(super) fn moved_offset(offset: usize, range: &Range<usize>, new_len: usize) -> usize {
    if offset < range.start {
        offset
    } else if offset >= range.end {
        offset - (range.end - range.start) + new_len
    } else {
        range.start
    }
}

impl<M: InputModeKind> InputBaseState<M> {
    /// The notes left of the line numbers; None takes the column away.
    pub fn set_gutter_notes(&mut self, notes: Option<Rc<GutterNotes>>, cx: &mut Context<Self>) {
        let same = match (&self.gutter.notes, &notes) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.gutter.notes = notes;
            cx.notify();
        }
    }

    /// Told when the pointer goes over a note or a note is clicked.
    pub fn on_gutter(&mut self, listener: impl Fn(&GutterEvent, &mut Window, &mut App) + 'static) {
        self.gutter.listener = Some(Rc::new(listener));
    }

    /// The tooltip over a change's mark, which a click opens.
    pub fn set_change_tooltip(&mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) {
        self.gutter.change_tooltip = Some(Rc::new(tooltip));
    }

    /// The row the last right press in the gutter was on, if it was there.
    pub fn gutter_press(&self) -> Option<usize> {
        self.gutter.pressed
    }

    /// The bookmarked rows, in order.
    pub fn bookmark_rows(&self) -> Vec<usize> {
        let Some(offsets) = &self.gutter.bookmarks else { return Vec::new() };
        let len = self.text.len();
        let mut rows: Vec<usize> = offsets.iter().map(|&o| self.text.offset_to_point(o.min(len)).row).collect();
        rows.dedup();
        rows
    }

    pub(super) fn move_bookmarks(&mut self, range: &Range<usize>, new_len: usize, old: Option<&Rope>) {
        if let Some(offsets) = self.gutter.bookmarks.as_mut() {
            for offset in offsets.iter_mut() {
                *offset = moved_offset(*offset, range, new_len);
            }
            self.bookmark_icons_follow();
        }
        // ideae patch (hierarchy-marks): so do the marks of declarations' kin; one whose line was
        // taken away whole (in `old`, the text before: from its start or the line above, to its end
        // or past it) goes with it rather than onto the next line. One whose line's start was only
        // retyped (an indent) stays.
        if !self.gutter.hierarchy.is_empty() {
            let line_gone = |offset: usize| {
                old.is_some_and(|old| {
                    let end = old.line_end_offset(old.offset_to_point(offset.min(old.len())).row);
                    range.start <= offset && range.end >= end && (range.start < offset || range.end > end)
                })
            };
            self.gutter.hierarchy.retain(|(offset, _, _)| !line_gone(*offset));
            for (offset, _, _) in self.gutter.hierarchy.iter_mut() {
                *offset = moved_offset(*offset, range, new_len);
            }
            self.hierarchy_follow();
        }
    }

    /// ideae patch (hierarchy-marks): the rows the marks of declarations' kin are drawn at, from
    /// where edits left them: one a row, the row given first; none where a
    /// bookmark is, which is drawn there instead.
    pub(super) fn hierarchy_follow(&mut self) {
        let len = self.text.len();
        let bookmarked = self.bookmark_rows();
        let mut rows: Vec<(usize, usize, usize)> = self
            .gutter
            .hierarchy
            .iter()
            .enumerate()
            .map(|(ix, (offset, _, given))| (self.text.offset_to_point((*offset).min(len)).row, *given, ix))
            .filter(|(row, _, _)| bookmarked.binary_search(row).is_err())
            .collect();
        rows.sort_unstable();
        rows.dedup_by_key(|(row, _, _)| *row);
        self.gutter.hierarchy_rows = rows;
    }

    /// ideae patch (hierarchy-marks): how many declarations are marked, edits having taken none
    /// away when as many as were set.
    pub fn hierarchy_marks(&self) -> usize {
        self.gutter.hierarchy.len()
    }

    /// ideae patch (hierarchy-marks): the marks drawn on `rows`: (row, the row given, the mark).
    pub(super) fn hierarchy_on(&self, rows: Range<usize>) -> impl Iterator<Item = (usize, usize, &HierarchyMark)> {
        let shown = &self.gutter.hierarchy_rows;
        let from = shown.partition_point(|(row, _, _)| *row < rows.start);
        shown[from..].iter().take_while(move |(row, _, _)| *row < rows.end).map(|&(row, given, ix)| (row, given, &self.gutter.hierarchy[ix].1))
    }

    /// The icons' rows, from where the bookmarks are now.
    fn bookmark_icons_follow(&self) {
        if let Some((icons, _)) = &self.gutter.bookmark_icons {
            *icons.rows.borrow_mut() = self.bookmark_rows();
            icons.color.set(self.gutter.bookmark_color);
        }
    }

    /// The buffer row under a point in the gutter, and whether the point is
    /// on its note.
    pub(super) fn gutter_row_at(&self, position: Point<Pixels>) -> Option<(usize, bool)> {
        let layout = self.last_layout.as_ref()?;
        let x = position.x - self.input_bounds.origin.x;
        let in_gutter = x >= layout.gutter_origin_x && x < layout.gutter_origin_x + layout.line_number_width;
        if !in_gutter || !self.input_bounds.contains(&position) {
            return None;
        }
        let (offset, _, _) = self.resolve_mouse_position(position);
        let row = self.text.offset_to_point(offset).row;
        let notes = super::element::notes_x(layout);
        Some((row, x >= notes && x < notes + layout.notes_width))
    }

    /// The pointer moved: tells when it comes onto a note or leaves one.
    pub(super) fn gutter_hover(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.gutter.notes.is_none() && self.gutter.hovered.is_none() {
            return;
        }
        let row = self.gutter_row_at(position).filter(|(_, on_note)| *on_note).map(|(row, _)| row);
        let row = row.filter(|&row| {
            self.gutter.notes.as_ref().is_some_and(|notes| notes.rows.get(row).is_some_and(Option::is_some))
        });
        if row == self.gutter.hovered {
            return;
        }
        self.gutter.hovered = row;
        if let Some(listener) = self.gutter.listener.clone() {
            let event = GutterEvent::Hover(row.map(|row| (row, position)));
            window.defer(cx, move |window, cx| listener(&event, window, cx));
        }
    }

    /// A press in the gutter: a left one on a note is theirs (one on a
    /// change's mark is its target's); a right one is remembered for the
    /// menu. True when the press is taken.
    pub(super) fn gutter_press_at(
        &mut self,
        position: Point<Pixels>,
        right: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let at = self.gutter_row_at(position);
        if right {
            self.gutter.pressed = at.map(|(row, _)| row);
            return false;
        }
        let Some((row, true)) = at else { return false };
        let has_note = self.gutter.notes.as_ref().is_some_and(|notes| notes.rows.get(row).is_some_and(Option::is_some));
        let Some(listener) = self.gutter.listener.clone().filter(|_| has_note) else { return false };
        window.defer(cx, move |window, cx| listener(&GutterEvent::Click(row), window, cx));
        true
    }
}

impl crate::input::EditorState {
    /// Bookmarks these rows, and keeps room for their icons in the gutter.
    pub fn set_bookmarks(&mut self, rows: &[usize], color: Hsla, cx: &mut Context<Self>) {
        let lines = self.text.lines_len();
        let mut offsets: Vec<usize> =
            rows.iter().filter(|&&row| row < lines).map(|&row| self.text.line_start_offset(row)).collect();
        offsets.sort_unstable();
        offsets.dedup();
        self.gutter.bookmarks = Some(offsets);
        self.gutter.bookmark_color = color;
        if self.gutter.bookmark_icons.is_none() {
            let icons = Rc::new(BookmarkIcons::default());
            let collection = self.create_line_decorations_collection(icons.clone(), cx);
            self.gutter.bookmark_icons = Some((icons, collection));
        }
        self.bookmark_icons_follow();
        // ideae patch (hierarchy-marks): a bookmark is drawn in a mark's place.
        self.hierarchy_follow();
        cx.notify();
    }

    /// ideae patch (hierarchy-marks): marks these rows' declarations with their place among
    /// their kin, in the gutter's icons column; none takes the column away.
    pub fn set_hierarchy_marks(&mut self, marks: &[(usize, HierarchyMark)], cx: &mut Context<Self>) {
        let lines = self.text.lines_len();
        self.gutter.hierarchy = marks.iter().filter(|(row, _)| *row < lines).map(|(row, mark)| (self.text.line_start_offset(*row), mark.clone(), *row)).collect();
        self.hierarchy_follow();
        cx.notify();
    }

    /// ideae patch: the bookmarks' color, as a new theme has it, the rows kept.
    pub fn set_bookmark_color(&mut self, color: Hsla, cx: &mut Context<Self>) {
        if self.gutter.bookmark_color != color {
            self.gutter.bookmark_color = color;
            self.bookmark_icons_follow();
            cx.notify();
        }
    }

    /// Bookmarks the row, or takes its bookmark away.
    pub fn toggle_bookmark(&mut self, row: usize, cx: &mut Context<Self>) {
        let mut rows = self.bookmark_rows();
        match rows.binary_search(&row) {
            Ok(ix) => {
                rows.remove(ix);
            }
            Err(ix) => rows.insert(ix, row),
        }
        let color = self.gutter.bookmark_color;
        self.set_bookmarks(&rows, color, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::moved_offset;

    #[test]
    fn an_offset_follows_the_edits_around_it() {
        // Typed before it: pushed on; after it: stays.
        assert_eq!(moved_offset(10, &(3..3), 4), 14);
        assert_eq!(moved_offset(10, &(12..12), 4), 10);
        // A line opened right at it: it goes down with its text.
        assert_eq!(moved_offset(10, &(10..10), 1), 11);
        // Text before it taken away; text around it taken away.
        assert_eq!(moved_offset(10, &(2..6), 0), 6);
        assert_eq!(moved_offset(10, &(8..14), 2), 8);
        // Text after it taken away.
        assert_eq!(moved_offset(10, &(10..14), 0), 10);
    }
}
