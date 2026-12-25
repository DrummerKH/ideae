//! What is said in a chat as it is drawn: markdown, the files it names as
//! links, a code block's Copy and Run, your prompts as you wrote them with
//! their pictures, and what can be done with each.

use super::*;

use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::text::{TextView, TextViewStyle};

use crate::acp::thread::Prompt;
use crate::task::link_menu::Linked;

/// A link to a file of the task: `ideae-file:src/a%20b.rs:12`.
const FILE: &str = "ideae-file:";
/// A prompt longer is shown by its beginning until asked for.
const LINES: usize = 14;
const CHARS: usize = 1400;

/// Kinds of files a bare name is taken for one by: `main.rs`, not `console.log`.
const KINDS: &[&str] = &[
    "rs", "go", "py", "js", "mjs", "cjs", "ts", "tsx", "jsx", "vue", "svelte", "php", "rb", "java", "kt", "kts", "swift", "c", "h", "cc", "cpp", "hpp", "cs", "scala", "dart", "lua", "ex", "exs", "sh", "ps1", "sql", "html", "css", "scss",
    "less", "json", "jsonc", "yaml", "yml", "toml", "xml", "md", "txt", "csv", "ini", "conf", "lock", "gradle", "proto", "graphql", "tf", "twig", "http", "svg", "png",
];

/// A path and the line it may end with (`:12`, `:12:5`, `:12-20`, `#L12`).
fn parted(text: &str) -> (&str, Option<u32>) {
    let line = |t: &str| {
        let digits = t.split(|c: char| !c.is_ascii_digit()).next().unwrap_or_default();
        let tail = t.trim_start_matches(|c: char| c.is_ascii_digit());
        let rest = tail.is_empty() || tail.strip_prefix(['-', ':']).is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || matches!(c, 'L' | '-' | ':')));
        digits.parse::<u32>().ok().filter(|&n| n > 0 && rest)
    };
    if let Some((path, after)) = text.split_once("#L")
        && let Some(n) = line(after)
    {
        return (path, Some(n));
    }
    match text.split_once(':') {
        Some((path, after)) if line(after).is_some() => (path, line(after)),
        _ => (text, None),
    }
}

/// Whether `text` reads as a file, by its form alone: whether it is there is
/// looked at on a click.
fn names_file(text: &str, code: bool) -> bool {
    let (path, line) = parted(text);
    if path.is_empty() || path.contains("//") || !path.chars().all(|c| c.is_alphanumeric() || "/._-+@~".contains(c)) {
        return false;
    }
    let (dir, name) = path.rsplit_once('/').map_or((None, path), |(d, n)| (Some(d), n));
    let Some((stem, kind)) = name.rsplit_once('.') else { return false };
    let known = KINDS.contains(&kind);
    let kind = kind.len() <= 10 && kind.starts_with(|c: char| c.is_ascii_alphabetic()) && kind.chars().all(|c| c.is_ascii_alphanumeric());
    match dir {
        // An address without its scheme (`example.com/a.html`) is no file.
        Some(dir) => {
            let first = dir.split('/').next().unwrap_or_default();
            kind && (line.is_some() || first.is_empty() || first.starts_with(['.', '~']) || !first.contains('.'))
        }
        None => known && !stem.is_empty() && (code || line.is_some()),
    }
}

fn link(text: &str) -> String {
    let mut out = String::from(FILE);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"/._-~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decoded(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        let mut ahead = bytes.clone();
        let hex = (b == b'%').then(|| Some((ahead.next()? as char).to_digit(16)? * 16 + (ahead.next()? as char).to_digit(16)?)).flatten();
        match hex {
            Some(value) => {
                out.push(value as u8);
                bytes = ahead;
            }
            None => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file a link of an agent's points to, as `path[:line]`; None: an address.
pub(super) fn file_of(url: &str) -> Option<String> {
    if let Some(path) = url.strip_prefix(FILE) {
        return Some(decoded(path));
    }
    if url.starts_with("file:") {
        let (path, line) = crate::deep_link::file_url_target(url)?;
        return Some(format!("{}{}", path.display(), line.map(|n| format!(":{n}")).unwrap_or_default()));
    }
    let (path, line) = parted(url);
    let scheme = path.split_once(':').is_some_and(|(s, _)| s.len() > 1);
    if path.is_empty() || path.starts_with('#') || scheme {
        return None;
    }
    Some(format!("{}{}", decoded(path), line.map(|n| format!(":{n}")).unwrap_or_default()))
}

fn is_fence(line: &str) -> bool {
    line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~")
}

/// An agent's prose with the files it names as links, in inline code too;
/// not in a code block, not in a link already. None: no change.
pub(super) fn link_files(text: &str) -> Option<String> {
    if !text.contains('.') {
        return None;
    }
    let (mut out, mut changed, mut fenced) = (String::with_capacity(text.len()), false, false);
    for line in text.split_inclusive('\n') {
        if is_fence(line) {
            fenced = !fenced;
        }
        // Double backticks quote backticks: such a line is left as it is.
        if fenced || is_fence(line) || line.starts_with("    ") || line.contains("``") {
            out.push_str(line);
            continue;
        }
        let parts: Vec<&str> = line.split('`').collect();
        // In a link's text or address, so far on this line.
        let mut seen = String::new();
        for (n, part) in parts.iter().enumerate() {
            let in_link = seen.matches('[').count() > seen.matches(']').count() || seen.rsplit_once("](").is_some_and(|(_, after)| !after.contains(')'));
            let code = n % 2 == 1 && n + 1 < parts.len();
            if code && !in_link && names_file(part, true) {
                out.push_str(&format!("[`{part}`]({})", link(part)));
                changed = true;
            } else if n % 2 == 1 {
                out.push('`');
                out.push_str(part);
                if code {
                    out.push('`');
                }
            } else {
                for token in part.split_inclusive(char::is_whitespace) {
                    let open = token.trim_start_matches(['(', '"', '\'', '«', '*', '_']);
                    let core = open.trim_end_matches(|c: char| c.is_whitespace() || "),.;:!?\"'»*_".contains(c));
                    let lead = token.strip_suffix(open).unwrap_or_default();
                    let after = open.strip_prefix(core).unwrap_or_default();
                    if !in_link && !token.contains(['[', ']', '<', '>']) && names_file(core, false) {
                        // A name's underscores are no emphasis.
                        out.push_str(&format!("{lead}[{}]({}){after}", core.replace('_', "\\_"), link(core)));
                        changed = true;
                    } else {
                        out.push_str(token);
                    }
                }
            }
            seen.push_str(part);
        }
    }
    changed.then_some(out)
}

/// A prompt as it is shown: its beginning when it is long, unless `whole`,
/// its lines as they were written, nothing of it taken for markup that would
/// hide it; and how many lines are left out.
pub(super) fn prompt_shown(text: &str, whole: bool) -> (String, usize) {
    let lines: Vec<&str> = text.lines().collect();
    let (mut kept, mut room) = (0, CHARS);
    let long = !whole && (lines.len() > LINES + 2 || text.chars().nth(CHARS + 200).is_some());
    let mut cut = None;
    if long {
        for line in lines.iter().take(LINES) {
            let n = line.chars().count();
            if n > room {
                cut = Some(line.chars().take(room).collect::<String>() + "…");
                break;
            }
            room -= n;
            kept += 1;
        }
    } else {
        kept = lines.len();
    }
    let left = lines.len() - kept;
    let mut out = String::with_capacity(text.len() + 2 * kept);
    let mut fenced = false;
    for line in lines[..kept].iter().copied().chain(cut.as_deref()) {
        if is_fence(line) {
            fenced = !fenced;
            out.push_str(line);
        } else if fenced {
            out.push_str(line);
        } else {
            // A tag would be taken for HTML, a `#` for a heading, a list's
            // mark would take the lines after it in.
            let body = line.trim_start();
            let number = body.trim_start_matches(|c: char| c.is_ascii_digit());
            let (lead, body) = if body.starts_with(['#', '-', '+', '*', '>', '=']) && !body.starts_with("**") {
                (format!("{}\\", line.strip_suffix(body).unwrap_or_default()), body)
            } else if number.len() < body.len() && number.starts_with(['.', ')']) {
                (format!("{}\\", line.strip_suffix(number).unwrap_or_default()), number)
            } else {
                (String::new(), line)
            };
            out.push_str(&lead);
            for (n, part) in body.split('`').enumerate() {
                if n > 0 {
                    out.push('`');
                }
                out.push_str(&if n % 2 == 0 { part.replace('<', "\\<") } else { part.to_string() });
            }
            out.push_str("  ");
        }
        out.push('\n');
    }
    (out, left)
}

/// What a shell is asked to run of a code block: without the prompt signs.
fn command_of(code: &str) -> String {
    code.trim().lines().map(|l| l.strip_prefix("$ ").unwrap_or(l)).collect::<Vec<_>>().join("\n")
}

impl ChatView {
    /// A link in the conversation: a file of the task opens in it, at its
    /// line; an address as the task's links do.
    fn link_opener(&self) -> impl Fn(&SharedString, &ClickEvent, &mut Window, &mut App) + 'static {
        let task = self.task.clone();
        move |url, event, window, cx| {
            let url = url.to_string();
            if event.is_right_click() {
                let linked = file_of(&url).map_or_else(|| Linked::Url(url.clone()), |target| Linked::Path { target, cwd: None });
                let _ = task.update(cx, |t, cx| t.link_menu(linked, event.position(), window, cx));
                return;
            }
            let _ = task.update(cx, |t, cx| match file_of(&url) {
                Some(file) => t.open_named(&file, window, cx),
                None => t.open_link(&url, window, cx),
            });
        }
    }

    pub(super) fn open_file(&self, file: String, window: &mut Window, cx: &mut App) {
        let task = self.task.clone();
        window.defer(cx, move |window, cx| {
            let _ = task.update(cx, |t, cx| t.open_named(&file, window, cx));
        });
    }

    /// Markdown said in the conversation, its links and code blocks at work.
    pub(super) fn markdown(&mut self, id: SharedString, ix: usize, start: usize, text: SharedString, cx: &mut Context<Self>) -> TextView {
        let view = self.marked(ix, start, &text, cx).unwrap_or_else(|| TextView::markdown(id, text));
        let task = self.task.clone();
        let mut code = StyleRefinement::default();
        code.padding.top = Some(px(30.).into());
        view.selectable(true)
            .style(TextViewStyle { code_block: code, ..Default::default() })
            .on_link_click(self.link_opener())
            .code_block_actions(move |block, _, cx| {
                let lang = block.lang().unwrap_or_default();
                let code = block.code();
                let shell = matches!(lang.as_ref(), "sh" | "bash" | "zsh" | "shell" | "console" | "fish" | "powershell" | "ps1");
                let run = shell.then(|| {
                    let (task, line) = (task.clone(), command_of(&code));
                    Button::new("run").xsmall().ghost().label("Run").tooltip("Run it in a new terminal of the task").on_click(move |_, window, cx| {
                        let (task, line) = (task.clone(), line.clone());
                        window.defer(cx, move |window, cx| {
                            let _ = task.update(cx, |t, cx| t.run_in_terminal(line, Vec::new(), window, cx));
                        });
                    })
                });
                h_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().px_1().child(lang))
                    .children(run)
                    .child(Clipboard::new("copy").value(code).tooltip("Copy the code").xsmall())
            })
    }

    /// Copies all of entry `ix`, as it was written.
    pub(super) fn copy_button(&self, id: (&'static str, usize), ix: usize, cx: &mut Context<Self>) -> Clipboard {
        let view = cx.weak_entity();
        Clipboard::new(SharedString::from(format!("{}-{}", id.0, id.1))).xsmall().tooltip("Copy it all, as markdown").value_fn(move |_, cx| {
            let text = view.upgrade().and_then(|view| match view.read(cx).thread.entries.get(ix) {
                Some(Entry::Agent { text } | Entry::User { text }) => Some(text.clone()),
                _ => None,
            });
            text.unwrap_or_default().into()
        })
    }

    /// The last thing said in the turn of `ix`, once it is over.
    pub(super) fn answer_of(&self, ix: usize) -> Option<usize> {
        let turn = self.turn_of(ix);
        if turn.end == self.thread.entries.len() && self.working() {
            return None;
        }
        turn.rev().find(|&ix| matches!(self.thread.entries.get(ix), Some(Entry::Agent { .. })))
    }

    pub(super) fn is_answer(&self, ix: usize) -> bool {
        self.answer_of(ix) == Some(ix)
    }

    /// How many files differ from before each prompt: by what its turn and
    /// those after it changed. Said as unknown when one of them was not looked at.
    pub(super) fn count_undo(&mut self) {
        self.undo.clear();
        let (mut files, mut more, mut known) = (HashSet::new(), 0, true);
        for (&ix, turn) in self.thread.turns.iter().rev() {
            match &turn.changed {
                Some(changed) => {
                    files.extend(changed.files.iter().map(|f| f.file.as_str()));
                    more += changed.more as usize;
                }
                None => known = false,
            }
            match (known, files.len() + more) {
                (true, 0) => {}
                (true, n) => drop(self.undo.insert(ix, Some(n))),
                (false, _) => drop(self.undo.insert(ix, None)),
            }
        }
        // Prompts of an older build have no turn.
        for ix in self.thread.checkpoints.keys().filter(|ix| !self.thread.turns.contains_key(ix)) {
            self.undo.insert(*ix, None);
        }
    }

    /// A picture sent with a prompt, read when first shown.
    fn picture(&mut self, path: &str, cx: &mut Context<Self>) -> Option<std::sync::Arc<gpui_kit::Image>> {
        if let Some(kept) = self.pictures.get(path) {
            return kept.clone();
        }
        if self.pictures.len() >= 24 {
            self.pictures.clear();
        }
        self.pictures.insert(path.to_string(), None);
        let (root, name) = (self.spec.cwd.clone(), path.to_string());
        cx.spawn(async move |this, cx| {
            let file = PathBuf::from(&name);
            let read = cx
                .background_spawn(async move {
                    let bytes = crate::hostfs::read(&crate::hostfs::rekey(&root, file)).ok()?;
                    Some(std::sync::Arc::new(gpui_kit::Image::from_bytes(crate::attach::picture_format(&bytes)?, bytes)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if read.is_some() {
                    this.pictures.insert(name, read);
                    cx.notify();
                }
            });
        })
        .detach();
        None
    }

    /// Yours, on the right, as wide as it needs up to most of the column;
    /// under it, while the pointer is on its row, what can be done with it.
    pub(super) fn render_prompt(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.text_of(ix);
        let Some(Entry::User { text }) = self.thread.entries.get(ix) else { return div().into_any_element() };
        let left = *self.left.entry(ix).or_insert_with(|| if self.whole.contains(&ix) { 0 } else { prompt_shown(text, false).1 });
        let turn = self.thread.turns.get(&ix).cloned().unwrap_or_default();
        let pictures: Vec<_> = turn.images.iter().map(|p| (p.path.clone(), self.picture(&p.path, cx))).collect();
        let group = SharedString::from(format!("chat-user-row-{ix}"));
        let back = self.undo.get(&ix).copied().filter(|_| self.can_restore(ix)).map(|n| {
            let label = match n {
                Some(1) => "↺ 1 file".to_string(),
                Some(n) => format!("↺ {n} files"),
                None => "↺ Files".to_string(),
            };
            Button::new(("chat-restore", ix))
                .xsmall()
                .ghost()
                .label(label)
                .tooltip("Put the task's files back as they were before this prompt: shows what would change first")
                .on_click(cx.listener(move |this, _, _, cx| this.ask_restore(ix, cx)))
        });
        let change = self.readonly.is_none().then(|| {
            Button::new(("chat-change", ix)).xsmall().ghost().label("Change").tooltip("Into the input, to be changed and sent again").on_click(cx.listener(move |this, _, window, cx| {
                let Some(Entry::User { text }) = this.thread.entries.get(ix) else { return };
                let turn = this.thread.turns.get(&ix).cloned().unwrap_or_default();
                this.take_up(Prompt { text: text.clone(), files: turn.files, images: turn.images }, window, cx);
            }))
        });
        let instead = (self.readonly.is_none() && self.can_instead()).then(|| {
            Button::new(("chat-instead", ix)).xsmall().ghost().label("Edit from here").tooltip("Changed and sent in its place: the agent forgets what came after it").on_click(cx.listener(move |this, _, window, cx| this.begin_instead(ix, window, cx)))
        });
        // Under it, inside the row that keeps them shown: beside a long prompt they stood out of it.
        let actions = h_flex().id(("chat-user-actions", ix)).test_support().max_w_full().flex_wrap().justify_end().gap_1().opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)).children(back).children(instead).children(change).child(self.copy_button(("chat-user-copy", ix), ix, cx));
        let body = self.markdown(format!("chat-user-{ix}").into(), ix, 0, shown, cx);
        let theme = cx.theme();
        let more = (left > 0 || self.whole.contains(&ix)).then(|| {
            let label = if left > 0 { format!("Show {left} more {}", if left == 1 { "line" } else { "lines" }) } else { "Show less".to_string() };
            Button::new(("chat-user-all", ix)).xsmall().ghost().label(label).on_click(cx.listener(move |this, _, _, cx| {
                if !this.whole.remove(&ix) {
                    this.whole.insert(ix);
                }
                this.list.pause_following_tail();
                this.forget(Some(ix));
                this.relaid(this.rows_of(ix));
                cx.notify();
            }))
        });
        let pictures = (!pictures.is_empty()).then(|| {
            h_flex().flex_wrap().gap_2().justify_end().children(pictures.into_iter().enumerate().map(|(n, (path, picture))| {
                let frame = div().id(SharedString::from(format!("chat-picture-{ix}-{n}"))).h(px(96.)).min_w(px(48.)).max_w(px(200.)).rounded_md().overflow_hidden().border_1().border_color(theme.border);
                match picture {
                    Some(picture) => frame.cursor_pointer().child(img(picture).h_full().object_fit(ObjectFit::Contain)).on_click(cx.listener(move |this, _, window, cx| this.open_file(path.clone(), window, cx))),
                    None => frame.bg(theme.muted),
                }
            }))
        });
        let bubble = v_flex().items_end().gap_1().max_w(relative(0.8)).children(pictures).when(!shown_empty(&self.thread, ix), |d| {
            d.child(div().px_3().py_2().rounded_lg().bg(theme.muted).text_size(px(TEXT)).line_height(px(TEXT_LINE)).child(body).children(more.map(|more| h_flex().child(more))))
        });
        div().px_4().py_1p5().w_full().id(("chat-user-row", ix)).test_support().group(group).child(v_flex().w_full().items_end().gap_0p5().child(bubble).child(actions)).into_any_element()
    }
}

fn shown_empty(thread: &Thread, ix: usize) -> bool {
    matches!(thread.entries.get(ix), Some(Entry::User { text }) if text.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::{command_of, file_of, link_files, prompt_shown};

    #[test]
    fn files_named_are_links() {
        let linked = |t: &str| link_files(t).unwrap_or_else(|| "same".into());
        assert_eq!(linked("See `src/main.rs:2`, and src/a_b.rs:10."), "See [`src/main.rs:2`](ideae-file:src/main.rs:2), and [src/a\\_b.rs:10](ideae-file:src/a_b.rs:10).");
        assert_eq!(linked("(docs/файл.md)"), "([docs/файл.md](ideae-file:docs/%D1%84%D0%B0%D0%B9%D0%BB.md))");
        assert_eq!(linked("`main.rs` or main.rs:3"), "[`main.rs`](ideae-file:main.rs) or [main.rs:3](ideae-file:main.rs:3)");
        for same in ["and/or, 1/2.5, e.g. this", "`console.log` and `self.list`", "https://example.com/a.html", "example.com/a.html", "[src/a.rs](src/a.rs)", "[see `src/a.rs`](x)", "```\nsrc/a.rs\n```\n", "Node.js is", "`` src/a.rs ``"] {
            assert_eq!(linked(same), "same", "{same}");
        }
        assert_eq!(linked("**src/a.rs**"), "**[src/a.rs](ideae-file:src/a.rs)**");
    }

    #[test]
    fn a_link_s_file() {
        let of = |url: &str| file_of(url);
        assert_eq!(of("ideae-file:docs/%D1%84.md:3").as_deref(), Some("docs/ф.md:3"));
        assert_eq!(of("src/a.rs#L12-L20").as_deref(), Some("src/a.rs:12"));
        assert_eq!(of("main.rs:12").as_deref(), Some("main.rs:12"));
        assert_eq!(of("/w/x.rs").as_deref(), Some("/w/x.rs"));
        for address in ["https://a.b/c.rs", "mailto:me@example.com", "#part"] {
            assert_eq!(of(address), None, "{address}");
        }
        assert_eq!(command_of("$ make\n$ ls\n"), "make\nls");
    }

    #[test]
    fn a_prompt_is_shown_as_written() {
        assert_eq!(prompt_shown("one\n# two <b>\n`<i>`", false), ("one  \n\\# two \\<b>  \n`<i>`  \n".into(), 0));
        assert_eq!(prompt_shown("- a\n  2. b\n**c**", false).0, "\\- a  \n  2\\. b  \n**c**  \n");
        let long: String = (0..40).map(|n| format!("line {n}\n")).collect();
        let (shown, left) = prompt_shown(&long, false);
        assert_eq!((shown.lines().count(), left), (14, 26));
        assert_eq!(prompt_shown(&long, true).1, 0);
        let (one, left) = prompt_shown(&"ж🔑".repeat(2000), false);
        assert!(one.contains('…') && left == 1);
    }
}
