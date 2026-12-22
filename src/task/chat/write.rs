//! Writing to a chat's agent: its commands offered after `/`, the task's
//! files after `@`, the prompts of before with ↑, and what is typed with the
//! keyboard elsewhere in the chat.

use super::*;

use gpui_kit::component::input::{Enter, MoveDown, MoveUp};

/// So many are offered at most, a few of them in view.
const OFFERED: usize = 60;

pub(super) enum What {
    Command { name: String, about: String },
    File(String),
}

pub(super) struct Suggest {
    items: Vec<What>,
    at: usize,
    /// Of the input's text, what the one chosen is put in place of.
    range: std::ops::Range<usize>,
    scroll: ScrollHandle,
}

impl Suggest {
    fn new(items: Vec<What>, range: std::ops::Range<usize>) -> Option<Self> {
        (!items.is_empty()).then(|| Self { items, at: 0, range, scroll: ScrollHandle::new() })
    }
}

/// Of `files`, those whose path has `query` (lowercase): the name's start
/// first, then in the name, then in the path; the short before the long.
fn files_for(files: &[String], query: &str) -> Vec<String> {
    let rank = |file: &str| {
        let name = file.rsplit('/').next().unwrap_or(file).to_lowercase();
        if name.starts_with(query) {
            Some(0)
        } else if name.contains(query) {
            Some(1)
        } else {
            find::contains_folded(file, query).then_some(2)
        }
    };
    let mut found: Vec<(u8, usize, &String)> = files.iter().filter_map(|f| Some((rank(f)?, f.len(), f))).collect();
    found.sort();
    found.into_iter().take(OFFERED).map(|(_, _, f)| f.clone()).collect()
}

impl ChatView {
    fn writing(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// The word before the cursor and where it is, when it is short: read at
    /// every key, so a long prompt is not copied for it.
    fn word_before(&self, cx: &App) -> Option<(std::ops::Range<usize>, String)> {
        let input = self.input.read(cx);
        let (text, cursor) = (input.text(), input.cursor());
        let row = input.cursor_position().line as usize;
        let start = text.line_start_offset(row);
        if cursor < start || cursor - start > 4096 {
            return None;
        }
        let line = text.slice(start..cursor).to_string();
        let word = line.rsplit(char::is_whitespace).next().unwrap_or_default().to_string();
        Some((cursor - word.len()..cursor, word))
    }

    /// What is offered for what is being written, looked at again at each change.
    pub(super) fn suggest(&mut self, cx: &mut Context<Self>) {
        self.suggest = None;
        self.suggesting = Task::ready(());
        let Some((range, word)) = self.word_before(cx) else { return };
        if let Some(typed) = word.strip_prefix('/').filter(|_| range.start == 0) {
            let typed = typed.to_lowercase();
            let starts = |c: &&crate::acp::thread::SlashCommand| c.name.to_lowercase().starts_with(&typed);
            let (first, rest): (Vec<_>, Vec<_>) = self.thread.commands.iter().filter(|c| c.name.to_lowercase().contains(&typed)).partition(starts);
            let items = first.into_iter().chain(rest).map(|c| What::Command { name: c.name.clone(), about: c.description.clone() }).collect();
            self.suggest = Suggest::new(items, range);
        } else if let Some(query) = word.strip_prefix('@') {
            let Some(task) = self.task.upgrade() else { return };
            let (files, query) = (task.read(cx).files_tree.tree_files.clone(), query.to_lowercase());
            self.suggesting = cx.spawn(async move |this, cx| {
                let found = cx.background_spawn(async move { files_for(&files, &query) }).await;
                let _ = this.update(cx, |this, cx| {
                    this.suggest = Suggest::new(found.into_iter().map(What::File).collect(), range);
                    cx.notify();
                });
            });
        }
        cx.notify();
    }

    /// The one marked, or clicked, in place of what was typed for it.
    fn take_suggested(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(suggest) = self.suggest.take() else { return };
        let Some(what) = suggest.items.get(at) else { return };
        let text = match what {
            What::Command { name, .. } => format!("/{name} "),
            What::File(path) => format!("@{path} "),
        };
        self.input.update(cx, |i, cx| {
            i.set_selected_range(suggest.range, cx);
            i.replace(text, window, cx);
        });
        self.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn move_suggested(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let Some(suggest) = &mut self.suggest else { return false };
        suggest.at = (suggest.at as isize + by).rem_euclid(suggest.items.len() as isize) as usize;
        suggest.scroll.scroll_to_item(suggest.at);
        cx.notify();
        true
    }

    /// Enter takes the one offered; a command typed whole is sent.
    pub(super) fn enter(&mut self, action: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if action.shift || !self.writing(window, cx) {
            return;
        }
        let Some(suggest) = &self.suggest else { return };
        let whole = matches!(&suggest.items[suggest.at], What::Command { name, .. } if self.word_before(cx).is_some_and(|(_, word)| word.strip_prefix('/') == Some(name)));
        if !whole {
            self.take_suggested(suggest.at, window, cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn tab(&mut self, _: &gpui_kit::component::input::IndentInline, window: &mut Window, cx: &mut Context<Self>) {
        if let (true, Some(at)) = (self.writing(window, cx), self.suggest.as_ref().map(|s| s.at)) {
            self.take_suggested(at, window, cx);
            cx.stop_propagation();
        }
    }

    /// ↑ and ↓ go through what is offered; else ↑ in an empty prompt, and on
    /// the first line of one it brought back, goes through those of before.
    pub(super) fn up(&mut self, _: &MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing(window, cx) && (self.move_suggested(-1, cx) || self.recall(-1, window, cx)) {
            cx.stop_propagation();
        }
    }

    pub(super) fn down(&mut self, _: &MoveDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing(window, cx) && (self.move_suggested(1, cx) || self.recall(1, window, cx)) {
            cx.stop_propagation();
        }
    }

    fn prompt_of(&self, at: usize) -> Option<&str> {
        match self.thread.entries.get(self.prompts.get(at)?.0)? {
            // Without the note of the images it was sent with, an older build's.
            Entry::User { text } => Some(match text.rsplit_once("\n\n[") {
                Some((before, note)) if note.ends_with(']') && note.contains(" image") => before,
                _ => text,
            }),
            _ => None,
        }
    }

    fn recall(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let input = self.input.read(cx);
        let (text, line) = (input.text(), input.cursor_position().line as usize);
        // Changed since, it is yours: the keys move in it.
        let at = self.recalled.filter(|&at| self.prompt_of(at).is_some_and(|p| p.len() == text.len() && text.to_string() == p));
        let edge = if by < 0 { line == 0 } else { line + 1 >= text.lines_len() };
        let next = match at {
            Some(at) if edge => at.checked_add_signed(by),
            None if by < 0 && text.len() == 0 => self.prompts.len().checked_sub(1),
            _ => return false,
        };
        // Before the first there is nothing: it stays.
        let Some(next) = next else { return at.is_some() };
        let text = self.prompt_of(next).unwrap_or_default().to_string();
        self.recalled = (next < self.prompts.len()).then_some(next);
        self.input.update(cx, |i, cx| {
            let end = text.len();
            i.set_value(text, window, cx);
            i.set_selected_range(end..end, cx);
        });
        true
    }

    /// Letters typed with the keyboard elsewhere in the chat (text selected,
    /// a button pressed) go into the prompt; Esc is as in it.
    pub(super) fn typed_elsewhere(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let searching = self.search.as_ref().is_some_and(|s| s.input.read(cx).focus_handle(cx).is_focused(window));
        if searching || self.writing(window, cx) {
            return;
        }
        let (stroke, m) = (&event.keystroke, &event.keystroke.modifiers);
        if stroke.key == "escape" {
            if self.escaped(window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        // Space and Enter press the button that has the keyboard.
        let letters = stroke.key_char.as_deref().filter(|c| !c.is_empty() && !c.chars().any(|c| c.is_control() || c.is_whitespace()));
        if let (Some(letters), false) = (letters, m.control || m.alt || m.platform || m.function) {
            self.focus_handle(cx).focus(window, cx);
            let letters = letters.to_string();
            self.input.update(cx, |i, cx| i.insert(letters, window, cx));
            cx.stop_propagation();
        }
    }

    /// Text where the cursor is, a space before it when it is after a word.
    fn put_here(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let after_word = self.word_before(cx).is_some_and(|(_, word)| !word.is_empty());
        self.input.update(cx, |i, cx| i.insert(if after_word { format!(" {text}") } else { text }, window, cx));
        self.focus_handle(cx).focus(window, cx);
    }

    pub(super) fn render_suggest(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let suggest = self.suggest.as_ref()?;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows = suggest.items.iter().enumerate().map(|(n, what)| {
            let (name, about) = match what {
                What::Command { name, about } => (format!("/{name}"), about.clone()),
                What::File(path) => {
                    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                    (name.to_string(), dir.to_string())
                }
            };
            h_flex()
                .id(("chat-suggest", n))
                .test_support()
                .gap_2()
                .px_2()
                .py_0p5()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(theme.muted))
                .when(n == suggest.at, |d| d.bg(theme.muted))
                .child(div().flex_none().max_w(relative(0.6)).truncate().child(name))
                .child(div().flex_1().min_w_0().truncate().text_color(muted).child(about))
                .when(n == suggest.at, |d| d.child(div().flex_none().text_color(muted).child("Enter")))
                .on_click(cx.listener(move |this, _, window, cx| this.take_suggested(n, window, cx)))
        });
        let list = v_flex().id("chat-suggests").max_h(px(200.)).overflow_y_scroll().track_scroll(&suggest.scroll).children(rows);
        Some(div().flex_none().py_1().border_t_1().border_color(theme.border).text_xs().child(column(list)).into_any_element())
    }

    /// The files of the task a prompt mentions as `@path`: sent along as
    /// links, for agents that read them as such.
    pub(super) fn mentioned(&self, text: &str, cx: &App) -> Vec<PathBuf> {
        let Some(task) = self.task.upgrade() else { return Vec::new() };
        let task = task.read(cx);
        text.split_whitespace()
            .filter_map(|word| word.strip_prefix('@'))
            .map(|path| path.trim_end_matches([',', '.', ';', ':', ')']))
            .filter(|path| task.files_tree.tree_files.iter().any(|f| f == path))
            .map(|path| task.root.join(path))
            .collect()
    }

    /// A file of the task, looked for by name, into the prompt as `@path`.
    pub(super) fn mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.task.upgrade() else { return };
        let (root, files) = {
            let t = task.read(cx);
            (t.root.clone(), t.files_tree.tree_files.clone())
        };
        let items: Vec<crate::finder::Hit> = files
            .iter()
            .map(|rel| {
                let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel.as_str()));
                crate::finder::Hit { path: rel.clone(), line: 0, col: 0, text: format!("{name}{}{dir}", crate::finder::DETAIL), ranges: Vec::new() }
            })
            .collect();
        let view = cx.weak_entity();
        let picked: crate::finder::Picked = Rc::new(move |path, window, cx| {
            let _ = view.update(cx, |this, cx| this.put_here(format!("@{path} "), window, cx));
        });
        crate::finder::Finder::open_pick("Mention a file".into(), root, items, picked, self.task.clone(), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::files_for;

    #[test]
    fn a_file_s_name_goes_before_its_folders() {
        let files: Vec<String> = ["chat/lib.rs", "src/task/chat.rs", "src/old_chat.rs", "src/main.rs", "Chat.md"].map(String::from).to_vec();
        assert_eq!(files_for(&files, "chat"), ["Chat.md", "src/task/chat.rs", "src/old_chat.rs", "chat/lib.rs"]);
        assert_eq!(files_for(&files, "").len(), 5);
        assert!(files_for(&files, "nothing").is_empty());
    }
}
