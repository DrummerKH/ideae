//! Words looked for in a conversation (Ctrl+F): the entries that have them,
//! gone through one by one, out of what they are folded in, the words marked.

use super::*;

use gpui_kit::component::text::{RangeHighlight, TextView, TextViewState};

/// So many marks in one text at most.
const MARKS: usize = 500;

pub(super) struct Search {
    pub input: Entity<InputState>,
    /// What is looked for, in lowercase.
    pub query: String,
    /// The entries that have the words, and the one shown.
    pub hits: Vec<usize>,
    pub at: usize,
    /// Markdown with marks, by entry and where its block starts; its text.
    marked: HashMap<(usize, usize), (SharedString, Entity<TextViewState>)>,
    /// The hit was just gone to: its first mark is brought into view.
    reveal: bool,
}

impl ChatView {
    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(search) = &self.search {
            let input = search.input.clone();
            input.update(cx, |i, cx| i.focus(window, cx));
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in the conversation"));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| match event {
            // Looked for once typing pauses: a long conversation is read once.
            InputEvent::Change => {
                this.finding = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
                    let _ = this.update(cx, |this, cx| this.find(cx));
                });
            }
            InputEvent::PressEnter { shift, .. } => this.next_hit(if *shift { -1 } else { 1 }, cx),
            _ => {}
        })
        .detach();
        input.update(cx, |i, cx| i.focus(window, cx));
        self.search = Some(Search { input, query: String::new(), hits: Vec::new(), at: 0, marked: HashMap::new(), reveal: false });
        cx.notify();
    }

    /// The entries with the words looked for; the first from the end shown.
    pub(super) fn find(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &self.search else { return };
        let query = search.input.read(cx).value().trim().to_lowercase();
        let hits: Vec<usize> = if query.is_empty() {
            Vec::new()
        } else {
            self.thread
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| match e {
                    Entry::User { text } | Entry::Agent { text } | Entry::Thought { text } | Entry::Notice { text } => contains_folded(text, &query),
                    Entry::Tool(tool) => contains_folded(&tool.title, &query) || contains_folded(&tool.output, &query) || tool.about.as_deref().is_some_and(|a| contains_folded(a, &query)),
                    Entry::Plan { items } => items.iter().any(|i| contains_folded(&i.text, &query)),
                })
                .map(|(ix, _)| ix)
                .collect()
        };
        let at = hits.len().saturating_sub(1);
        if let Some(search) = &mut self.search {
            search.hits = hits;
            search.at = at;
            search.query = query;
            search.marked.clear();
        }
        self.show_hit();
        cx.notify();
    }

    pub(super) fn next_hit(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else { return };
        if search.hits.is_empty() {
            return;
        }
        let n = search.hits.len() as isize;
        search.at = ((search.at as isize + by).rem_euclid(n)) as usize;
        self.show_hit();
        cx.notify();
    }

    fn show_hit(&mut self) {
        let Some(search) = &mut self.search else { return };
        let Some(&ix) = search.hits.get(search.at) else { return };
        search.reveal = true;
        let query = search.query.clone();
        // Where it is cut short, the words may be in the rest.
        let cut = match self.thread.entries.get(ix) {
            Some(Entry::Tool(tool)) => contains_folded(&tool.output, &query),
            Some(Entry::User { text }) => super::text::prompt_shown(text, false).1 > 0,
            _ => false,
        };
        if cut && self.whole.insert(ix) {
            self.forget(Some(ix));
        }
        self.reveal(ix);
        let rows = self.rows_of(ix);
        // Its own row past its turn's line, the block of a message that has them.
        let row = rows
            .clone()
            .filter(|&r| !matches!(self.rows[r].part, Part::Head | Part::Foot))
            .find(|&r| self.rows[r].text.as_ref().is_none_or(|t| contains_folded(t, &query)))
            .unwrap_or(rows.start);
        self.list.scroll_to(gpui_kit::ListOffset { item_ix: row, offset_in_item: px(0.) });
    }

    /// The entry the search shows now.
    pub(super) fn found(&self, ix: usize) -> bool {
        self.search.as_ref().is_some_and(|s| s.hits.get(s.at) == Some(&ix))
    }

    pub(super) fn render_search(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let search = self.search.as_ref()?;
        let theme = cx.theme();
        let count = match (search.hits.len(), search.input.read(cx).value().trim().is_empty()) {
            (_, true) => String::new(),
            (0, false) => "None".to_string(),
            (n, false) => format!("{}/{n}", search.at + 1),
        };
        Some(
            h_flex()
                .flex_none()
                .gap_1()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(theme.border)
                .child(div().flex_1().child(Input::new(&search.input).xsmall()))
                .child(div().text_xs().text_color(theme.muted_foreground).min_w(px(40.)).child(count))
                .child(Button::new("chat-find-up").xsmall().ghost().label("↑").tooltip("Earlier (Shift+Enter)").on_click(cx.listener(|this, _, _, cx| this.next_hit(-1, cx))))
                .child(Button::new("chat-find-down").xsmall().ghost().label("↓").tooltip("Later (Enter)").on_click(cx.listener(|this, _, _, cx| this.next_hit(1, cx))))
                .child(
                    Button::new("chat-find-close").xsmall().ghost().label("✕").tooltip("Close (Esc)").on_click(cx.listener(|this, _, window, cx| {
                        this.search = None;
                        this.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    })),
                )
                .into_any_element(),
        )
    }

    /// Whether what `ix` shows has marks: the words looked for, and whether
    /// the first is to be brought into view.
    fn marks_of(&self, ix: usize) -> Option<(&str, bool)> {
        let search = self.search.as_ref().filter(|s| !s.query.is_empty())?;
        search.hits.binary_search(&ix).ok()?;
        Some((&search.query, search.reveal && self.found(ix)))
    }

    /// Text of an entry, selected with the mouse, the words looked for marked.
    pub(super) fn plain(&self, id: impl Into<ElementId>, ix: usize, text: SharedString, cx: &App) -> AnyElement {
        let Some((query, _)) = self.marks_of(ix) else { return crate::copying::text(id, text).into_any_element() };
        let ranges = matches_in(&text, query);
        let style = gpui_kit::HighlightStyle { background_color: Some(mark_color(cx)), ..Default::default() };
        let first = ranges.first().cloned();
        let marked = crate::copying::text(id, text).highlights(ranges.into_iter().map(|r| (r, style)));
        match first.filter(|_| self.found(ix)) {
            Some(first) => {
                // A third down the conversation, once this frame is done with its list.
                let list = self.list.clone();
                let reveal = move |line: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                    let list = list.clone();
                    window.defer(cx, move |window, _| {
                        let view = list.viewport_bounds();
                        if line.top() < view.top() || line.bottom() > view.bottom() {
                            list.scroll_by(line.top() - view.top() - view.size.height / 3.);
                            window.refresh();
                        }
                    });
                };
                marked.reveal_range(first).on_reveal(reveal).into_any_element()
            }
            None => marked.into_any_element(),
        }
    }

    /// A block of markdown with the words looked for marked in it, None
    /// where there are none.
    pub(super) fn marked(&mut self, ix: usize, start: usize, text: &SharedString, cx: &mut Context<Self>) -> Option<TextView> {
        let (query, reveal) = self.marks_of(ix)?;
        if !contains_folded(text, query) {
            return None;
        }
        let query = query.to_string();
        let search = self.search.as_mut()?;
        let kept = search.marked.get(&(ix, start)).filter(|(of, _)| of == text).map(|(_, state)| state.clone());
        let state = kept.unwrap_or_else(|| {
            if search.marked.len() >= 64 {
                search.marked.clear();
            }
            let state = cx.new(|cx| TextViewState::markdown(text, cx));
            search.marked.insert((ix, start), (text.clone(), state.clone()));
            state
        });
        if reveal {
            search.reveal = false;
        }
        let color = mark_color(cx);
        state.update(cx, |state, cx| {
            let shown = state.rendered_text();
            let ranges = matches_in(shown.as_str(), &query);
            // Once: it tells its view each time.
            if !state.has_range_highlights() {
                let _ = state.set_range_highlights(ranges.iter().map(|r| RangeHighlight::new(r.clone(), color)), cx);
            }
            if let Some(first) = ranges.first().filter(|_| reveal) {
                let _ = state.reveal_range(first.clone(), cx);
            }
        });
        Some(TextView::new(&state))
    }
}

fn mark_color(cx: &App) -> Hsla {
    cx.theme().warning.opacity(0.35)
}

/// Where `query` (lowercase) is in `text`, case aside.
pub(super) fn matches_in(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let folded = |c: char| c.to_lowercase().next().unwrap_or(c);
    let needle: Vec<char> = query.chars().collect();
    let Some(&first) = needle.first() else { return Vec::new() };
    let mut found = Vec::new();
    let mut from = 0;
    for (at, c) in text.char_indices() {
        if at < from || folded(c) != first {
            continue;
        }
        let mut rest = text.get(at..).unwrap_or_default().char_indices();
        if needle.iter().all(|n| rest.next().is_some_and(|(_, c)| folded(c) == *n)) {
            from = rest.next().map_or(text.len(), |(next, _)| at + next);
            found.push(at..from);
            if found.len() == MARKS {
                break;
            }
        }
    }
    found
}

/// `query` (lowercase) in `text`, case aside: ASCII folded in place, other
/// text lowercased only when the query needs it.
pub(super) fn contains_folded(text: &str, query: &str) -> bool {
    if query.is_ascii() {
        let (hay, needle) = (text.as_bytes(), query.as_bytes());
        return needle.len() <= hay.len() && hay.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle));
    }
    // Character by character, nothing copied.
    let needle: Vec<char> = query.chars().collect();
    let folded = |c: char| c.to_lowercase().next().unwrap_or(c);
    text.char_indices().any(|(at, _)| {
        let mut rest = text.get(at..).unwrap_or_default().chars();
        needle.iter().all(|n| rest.next().is_some_and(|c| folded(c) == *n))
    })
}

#[cfg(test)]
mod tests {
    use super::matches_in;

    #[test]
    fn words_are_marked_whole() {
        let said = |text: &str, query: &str| matches_in(text, query).into_iter().filter_map(|r| text.get(r).map(str::to_string)).collect::<Vec<_>>();
        assert_eq!(said("Error: an ERROR, terror", "error"), ["Error", "ERROR", "error"]);
        assert_eq!(said("Ключ и ключи 🔑", "ключ"), ["Ключ", "ключ"]);
        assert_eq!(said("aaaa", "aa"), ["aa", "aa"]);
        assert_eq!(said("İstanbul 日本", "日本"), ["日本"]);
        assert!(said("abc", "").is_empty() && said("", "a").is_empty());
    }
}
