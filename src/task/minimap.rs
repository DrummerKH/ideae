//! A map of the whole file beside its text: each line's words as short strokes, where the text in view is, a click
//! or a drag there to go. Its strokes are read in the background after a pause in typing, and drawn as quads.

use std::cell::Cell;

use gpui_kit::component::Rope;
use gpui_kit::component::highlighter::HighlightTheme;

use super::*;

/// Its width, and a line's height in it.
const WIDTH: f32 = 96.;
const ROW: f32 = 3.;
/// Columns past this are not drawn; a column's width.
const COLUMNS: usize = 88;
const COLUMN: f32 = 1.;
/// A pause in typing before the strokes are read again.
const PAUSE: Duration = Duration::from_millis(400);

/// Past this a file's strokes are not colored: parsing it whole again after each pause costs too much.
const COLORED_MOST: usize = 2 << 20;

/// Each line's strokes: runs of what is not space, by column, each in a color of the editor's.
#[derive(Default)]
pub(super) struct Lines {
    /// Where each line's runs start in `runs`, and one past the last line's.
    starts: Vec<u32>,
    /// Its first column, how many, its color in `colors` (0: the text's own).
    runs: Vec<(u16, u16, u8)>,
    colors: Vec<Option<Hsla>>,
}

impl Lines {
    fn count(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }

    fn of(&self, line: usize) -> &[(u16, u16, u8)] {
        let (Some(&from), Some(&to)) = (self.starts.get(line), self.starts.get(line + 1)) else { return &[] };
        self.runs.get(from as usize..to as usize).unwrap_or_default()
    }
}

/// The strokes of a text, a tab `tab` columns wide, colored as `language` is in `theme`. Off the UI thread: the text is
/// parsed whole.
pub(super) fn read_lines(text: &Rope, tab: usize, language: &str, theme: &HighlightTheme) -> Lines {
    let tab = tab.max(1);
    let styles = if text.len() <= COLORED_MOST && language != "text" {
        let mut highlighter = gpui_kit::component::highlighter::SyntaxHighlighter::new(language);
        highlighter.update(None, text, None);
        highlighter.styles(&(0..text.len()), theme)
    } else {
        Vec::new()
    };
    let mut lines = Lines { starts: Vec::with_capacity(text.lines_len() + 1), runs: Vec::new(), colors: vec![None] };
    let mut style = 0;
    let mut color_at = |at: usize, colors: &mut Vec<Option<Hsla>>| -> u8 {
        while styles.get(style).is_some_and(|(range, _)| range.end <= at) {
            style += 1;
        }
        let color = styles.get(style).filter(|(range, _)| range.start <= at).and_then(|(_, s)| s.color);
        let Some(color) = color else { return 0 };
        match colors.iter().position(|c| *c == Some(color)) {
            Some(ix) => ix as u8,
            None if colors.len() < u8::MAX as usize => {
                colors.push(Some(color));
                (colors.len() - 1) as u8
            }
            None => 0,
        }
    };
    for (row, line) in text.iter_lines().enumerate() {
        lines.starts.push(lines.runs.len() as u32);
        let mut at = text.line_start_offset(row);
        let (mut column, mut run) = (0usize, None::<(usize, u8)>);
        for ch in line.chars() {
            if column >= COLUMNS || ch == '\n' || ch == '\r' {
                break;
            }
            if ch.is_whitespace() {
                if let Some((from, color)) = run.take() {
                    lines.runs.push((from as u16, (column - from) as u16, color));
                }
                column = if ch == '\t' { (column / tab + 1) * tab } else { column + 1 };
            } else {
                let color = color_at(at, &mut lines.colors);
                match run {
                    Some((_, now)) if now == color => {}
                    Some((from, now)) => {
                        lines.runs.push((from as u16, (column - from) as u16, now));
                        run = Some((column, color));
                    }
                    None => run = Some((column, color)),
                }
                column += 1;
            }
            at += ch.len_utf8();
        }
        if let Some((from, color)) = run {
            lines.runs.push((from as u16, (column.min(COLUMNS) - from) as u16, color));
        }
    }
    lines.starts.push(lines.runs.len() as u32);
    lines
}

#[derive(Default)]
pub(super) struct Minimap {
    lines: Option<Rc<Lines>>,
    /// The edit its lines are of, or are being read at, and the theme they are colored in.
    read_at: Option<u64>,
    colored_in: Option<std::sync::Arc<HighlightTheme>>,
    _read: Option<Task<()>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging: Rc<Cell<bool>>,
}

/// How far the map is scrolled: as far through what it cannot show as the editor is through its rows.
fn map_scroll(lines: usize, through: f32, view: Pixels) -> Pixels {
    (px(ROW) * lines as f32 - view).max(px(0.)) * through
}

/// Where the editor is, in the text's lines (folds and wrapping counted): how far through its rows it is scrolled,
/// and the lines of the rows in view.
fn in_view(editor: &EditorState, view: Pixels) -> Option<(f32, std::ops::Range<usize>)> {
    let line_height = editor.line_height().filter(|h| *h > px(0.))?;
    let rows = editor.display_rows().max(1);
    let scroll = -editor.scroll_offset().y;
    let through = (scroll / (line_height * rows as f32 - view).max(px(1.))).clamp(0., 1.);
    let first = ((scroll / line_height).floor().max(0.) as usize).min(rows - 1);
    let last = (((scroll + view) / line_height).ceil() as usize).clamp(first + 1, rows);
    Some((through, editor.line_of_display_row(first)..editor.line_of_display_row(last - 1) + 1))
}

impl FileView {
    pub(super) fn minimap_shown(&self) -> bool {
        self.look.minimap && self.sql.is_none()
    }

    /// Its strokes read again, after a pause in typing; the first at once.
    fn read_minimap(&mut self, cx: &mut Context<Self>) {
        let version = self.edit_version;
        self.minimap.read_at = Some(version);
        let pause = self.minimap.lines.is_some();
        let (text, tab) = (self.editor.read(cx).text().clone(), self.indent.size);
        let (language, theme) = (crate::lsp::language_for(&self.path), cx.theme().highlight_theme.clone());
        self.minimap.colored_in = Some(theme.clone());
        self.minimap._read = Some(cx.spawn(async move |this, cx| {
            if pause {
                cx.background_executor().timer(PAUSE).await;
                if this.read_with(cx, |f, _| f.edit_version != version).unwrap_or(true) {
                    // Typed since: the next frame asks again.
                    let _ = this.update(cx, |f, cx| {
                        f.minimap.read_at = None;
                        cx.notify();
                    });
                    return;
                }
            }
            let lines = cx.background_spawn(async move { read_lines(&text, tab, language, &theme) }).await;
            let _ = this.update(cx, |f, cx| {
                f.minimap.lines = Some(Rc::new(lines));
                cx.notify();
            });
        }));
    }

    /// The editor scrolled so that the map's line under `y` is in the middle of the view.
    fn minimap_go(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(lines) = self.minimap.lines.as_ref().map(|l| l.count()) else { return };
        let bounds = self.minimap.bounds.get();
        let view = bounds.size.height;
        let editor = self.editor.read(cx);
        let (Some(line_height), Some((through, _))) = (editor.line_height(), in_view(editor, view)) else { return };
        let at = map_scroll(lines, through, view);
        let line = (((y - bounds.top() + at) / px(ROW)).max(0.) as usize).min(lines.saturating_sub(1));
        let row = editor.display_row_of_line(line);
        let to = (line_height * row as f32 - view / 2.).max(px(0.));
        let x = editor.scroll_offset().x;
        self.editor.update(cx, |e, cx| e.set_scroll_offset(point(x, -to), cx));
    }

    pub(super) fn render_minimap(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.minimap_shown() {
            return None;
        }
        let recolored = !self.minimap.colored_in.as_ref().is_some_and(|t| std::sync::Arc::ptr_eq(t, &cx.theme().highlight_theme));
        if self.minimap.read_at != Some(self.edit_version) || recolored {
            self.read_minimap(cx);
        }
        let lines = self.minimap.lines.clone();
        let (through, shown) = in_view(self.editor.read(cx), self.minimap.bounds.get().size.height).unwrap_or((0., 0..0));
        let theme = cx.theme();
        let text_color = theme.foreground;
        let window_fill = theme.foreground.opacity(0.07);
        let edge = theme.border;
        let (bounds_cell, dragging) = (self.minimap.bounds.clone(), self.minimap.dragging.clone());
        let (down, moved) = (dragging.clone(), dragging.clone());
        Some(
            div()
                .id("minimap")
                .flex_none()
                .w(px(WIDTH))
                .h_full()
                .border_l_1()
                .border_color(edge)
                .cursor_pointer()
                .child(
                    canvas(
                        move |bounds, _, _| bounds_cell.set(bounds),
                        move |bounds, _, window, _| {
                            let Some(lines) = lines else { return };
                            let count = lines.count();
                            let view = bounds.size.height;
                            let at = map_scroll(count, through, view);
                            let first = (at / px(ROW)).floor().max(0.) as usize;
                            let last = (((at + view) / px(ROW)).ceil() as usize).min(count);
                            let left = bounds.left() + px(6.);
                            for line in first..last {
                                let y = bounds.top() + px(ROW) * line as f32 - at;
                                for &(from, len, color) in lines.of(line) {
                                    let x = left + px(COLUMN) * from as f32;
                                    let size = size(px(COLUMN) * len as f32, px(ROW - 1.));
                                    let color = lines.colors.get(color as usize).copied().flatten().unwrap_or(text_color);
                                    window.paint_quad(fill(Bounds::new(point(x, y), size), color.opacity(0.7)));
                                }
                            }
                            // The text in view.
                            let top = bounds.top() + px(ROW) * shown.start as f32 - at;
                            let height = px(ROW) * shown.len() as f32;
                            window.paint_quad(fill(Bounds::new(point(bounds.left(), top), size(bounds.size.width, height)), window_fill));
                        },
                    )
                    .size_full(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        down.set(true);
                        this.minimap_go(event.position.y, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                    if moved.get() {
                        if event.pressed_button == Some(MouseButton::Left) {
                            this.minimap_go(event.position.y, cx);
                        } else {
                            moved.set(false);
                        }
                    }
                }))
                .on_mouse_up(MouseButton::Left, move |_, _, _| dragging.set(false))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::Rope;
    use gpui_kit::component::highlighter::HighlightTheme;

    use super::{COLUMNS, read_lines};

    fn shape(text: &str, language: &str) -> Vec<Vec<(u16, u16)>> {
        let lines = read_lines(&Rope::from(text), 4, language, &HighlightTheme::default_dark());
        (0..lines.count()).map(|l| lines.of(l).iter().map(|&(from, len, _)| (from, len)).collect()).collect()
    }

    #[test]
    fn a_line_s_strokes_are_its_words_by_column() {
        let lines = shape("fn  main() {\n\tlet é = 1;\n\n🎉 мир", "text");
        assert_eq!(lines, vec![vec![(0, 2), (4, 6), (11, 1)], vec![(4, 3), (8, 1), (10, 1), (12, 2)], vec![], vec![(0, 1), (2, 3)]]);
    }

    #[test]
    fn a_long_line_stops_at_the_map_s_edge() {
        assert_eq!(shape(&"x".repeat(500), "text"), vec![vec![(0, COLUMNS as u16)]]);
    }

    #[test]
    fn a_word_of_two_colors_is_two_strokes() {
        let lines = read_lines(&Rope::from("fn main() { let ñ = \"🎉\"; }"), 4, "rust", &HighlightTheme::default_dark());
        let runs = lines.of(0);
        // Its words where they are, a keyword's color apart from a name's.
        assert_eq!(runs.first().map(|r| (r.0, r.1)), Some((0, 2)));
        assert!(runs.iter().map(|r| r.2).collect::<std::collections::HashSet<_>>().len() > 1, "{runs:?}");
        assert_eq!(runs.iter().map(|r| r.1).sum::<u16>(), "fnmain(){letñ=\"🎉\";}".chars().count() as u16);
    }
}
