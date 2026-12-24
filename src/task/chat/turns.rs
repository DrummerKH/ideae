//! A turn of a chat as it is shown: your prompt, a line that sums its steps
//! up (thinking, reading, commands, edits), what its agent said and what it
//! changed. The steps themselves are behind that line; while it works, the
//! last few are under it. A step that failed is one of them: its agent mostly
//! goes round it. What needs you is never behind it: a question, an error the
//! turn ended with.

use super::*;

use crate::acp::thread::Tool;

/// While a turn runs, this many of its last steps are shown.
const TAIL: usize = 3;
/// The changed files listed under a turn before "and N more".
const FILES: usize = 6;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Part {
    /// The whole entry.
    Entry,
    /// A block of an agent's message.
    Block,
    /// The line of a turn's steps, under its prompt.
    Head,
    /// What a turn changed, after its last entry.
    Foot,
}

/// What a turn did, for its line.
#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct Sum {
    pub steps: usize,
    pub commands: usize,
    pub edits: usize,
    pub looks: usize,
    pub others: usize,
    pub failed: usize,
}

impl Sum {
    fn add(&mut self, entry: &Entry) {
        self.steps += 1;
        let Entry::Tool(tool) = entry else { return };
        match tool.kind.as_str() {
            "execute" => self.commands += 1,
            "edit" | "delete" | "move" => self.edits += 1,
            "read" | "search" | "fetch" => self.looks += 1,
            _ => self.others += 1,
        }
        if tool.status == "failed" {
            self.failed += 1;
        }
    }

    /// "96 commands · 9 edits", what failed apart.
    fn words(&self) -> String {
        let n = |n: usize, one: &str, many: &str| (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }));
        [n(self.commands, "command", "commands"), n(self.edits, "edit", "edits"), n(self.looks, "lookup", "lookups"), n(self.others, "other step", "other steps")].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}

/// A step as one line: what it is, and what of.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub verb: Option<SharedString>,
    pub what: SharedString,
    /// The file it is of, `path[:line]`, opened from the line.
    pub file: Option<String>,
    pub code: bool,
    /// Why it failed: the last word of its output on it.
    pub why: Option<SharedString>,
}

/// Whether an entry is a step on the way, not something said to you.
fn is_step(entry: &Entry) -> bool {
    matches!(entry, Entry::Thought { .. } | Entry::Tool(_) | Entry::Plan { .. })
}

/// An agent the step started (ideae's `ask_agent`, `start_task`), by the id
/// it was given; none for another step.
fn started(tool: &Tool) -> Option<u32> {
    let title = tool.title.replace('_', " ");
    if !title.contains("ask agent") && !title.contains("start task") {
        return None;
    }
    let (_, after) = tool.output.split_once("as id ")?;
    after.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// The worktree's own path left out: it is where everything happens.
pub(super) fn from_root(text: &str, root: &str) -> String {
    if root.len() < 2 || !text.contains(root) {
        return text.to_string();
    }
    let text = text.replace(&format!("cd {root} && "), "").replace(&format!("git -C {root} "), "git ").replace(&format!("{root}/"), "");
    // Itself, not a folder beside it whose name begins alike.
    let mut out = String::with_capacity(text.len());
    let mut parts = text.split(root);
    out.push_str(parts.next().unwrap_or_default());
    for after in parts {
        out.push_str(if after.starts_with(|c: char| c.is_alphanumeric() || "-_.".contains(c)) { root } else { "." });
        out.push_str(after);
    }
    out
}

pub(super) fn line_of(tool: &Tool, root: &str) -> Line {
    let first = |text: &str| {
        let mut lines = text.trim().lines();
        let one = lines.next().unwrap_or_default().to_string();
        if lines.next().is_some() { format!("{one} …") } else { one }
    };
    let title = from_root(tool.title.trim(), root);
    let about = tool.about.as_deref().map(|a| from_root(a, root));
    let word = |w: &str| {
        let mut c = w.chars();
        SharedString::from(c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default())
    };
    let why = (tool.status == "failed").then(|| {
        let lines = || tool.output.lines().rev().map(str::trim).filter(|l| !l.is_empty());
        lines().find(|l| l.to_lowercase().contains("error")).or_else(|| lines().next()).map(|l| SharedString::from(ideae_core::text::ellipsized(&from_root(l, root), 300).into_owned()))
    });
    let why = why.flatten();
    let file = matches!(tool.kind.as_str(), "read" | "edit" | "delete" | "move").then(|| tool.locations.first()).flatten().map(|at| format!("{}{}", at.path, at.line.map(|n| format!(":{n}")).unwrap_or_default()));
    let (verb, what, code) = match about {
        // Named by itself, perhaps cut: once is enough.
        Some(about) if tool.kind == "execute" && about.trim().starts_with(title.trim_end_matches(['…', '.', ' '])) => (None, first(&about), true),
        // A command named in words: the words, then the command.
        Some(about) if tool.kind == "execute" => ((!title.is_empty() && !matches!(title.as_str(), "bash" | "shell")).then(|| title.clone().into()), first(&about), true),
        Some(about) if started(tool).is_some() => (Some("Asked an agent".into()), first(&about), false),
        // "read" of a file.
        Some(about) => (Some(word(if title.is_empty() { &tool.kind } else { &title })), first(&about), true),
        None if tool.kind == "execute" => (None, first(&title), true),
        // Titled by its path alone.
        None if !title.is_empty() && !title.contains(char::is_whitespace) && title.contains(['/', '.']) && !tool.kind.is_empty() => (Some(word(&tool.kind)), title, true),
        None if title.is_empty() => (Some(word(&tool.kind)), String::new(), false),
        None => (None, first(&title), false),
    };
    Line { verb, what: what.into(), file, code, why }
}

/// "45s", "14m 3s", "2h 5m".
pub(super) fn lasted(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => format!("{}s", s.max(1)),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, s % 3600 / 60),
    }
}

impl ChatView {
    fn root_there(&self) -> String {
        crate::hosts::there(&self.spec.cwd).display().to_string()
    }

    pub(super) fn working(&self) -> bool {
        matches!(self.thread.status, Status::Working | Status::Asking)
    }

    /// The turn entry `ix` is of: from its prompt to the next.
    pub(super) fn turn_of(&self, ix: usize) -> std::ops::Range<usize> {
        let next = self.prompts.partition_point(|(at, _)| *at <= ix);
        let start = next.checked_sub(1).map_or(0, |p| self.prompts[p].0);
        start..self.prompts.get(next).map_or(self.thread.entries.len(), |(at, _)| *at)
    }

    fn is_running(&self, turn: &std::ops::Range<usize>) -> bool {
        turn.end == self.thread.entries.len() && self.working()
    }

    fn is_open(&self, start: usize) -> bool {
        self.unfolded.contains(&start) != self.steps_open
    }

    /// The rows of a turn; those of `old` that did not change keep their text.
    pub(super) fn turn_rows(&mut self, turn: std::ops::Range<usize>, changed: &HashSet<usize>, old: &[Row]) -> Vec<Row> {
        let (running, open) = (self.is_running(&turn), self.is_open(turn.start));
        let entries = &self.thread.entries;
        let mut sum = Sum::default();
        let mut steps = Vec::new();
        for ix in turn.clone().filter(|&ix| is_step(&entries[ix])) {
            sum.add(&entries[ix]);
            // The plan is over the agent's words, not among them.
            if !matches!(entries[ix], Entry::Plan { .. }) {
                steps.push(ix);
            }
        }
        let tail = if running { steps.len().saturating_sub(TAIL) } else { steps.len() };
        let shown: HashSet<usize> = steps[tail..].iter().copied().collect();
        let row = |entry, part| Row { entry, part, gap: false, start: 0, end: 0, text: None };
        let prompt = matches!(entries.get(turn.start), Some(Entry::User { .. }));
        let mut rows = Vec::new();
        if prompt {
            rows.push(row(turn.start, Part::Entry));
        }
        if sum.steps > 0 {
            rows.push(row(turn.start, Part::Head));
        }
        for ix in turn.start + usize::from(prompt)..turn.end {
            match &entries[ix] {
                Entry::Agent { .. } if !changed.contains(&ix) => {
                    let from = old.partition_point(|r| r.entry < ix);
                    let kept = old[from..].iter().take_while(|r| r.entry == ix).filter(|r| r.part == Part::Block);
                    let before = rows.len();
                    rows.extend(kept.cloned());
                    if rows.len() == before {
                        rows.extend(self.blocks_of(ix, &[]));
                    }
                }
                Entry::Agent { .. } => {
                    let from = old.partition_point(|r| r.entry < ix);
                    let to = old.partition_point(|r| r.entry <= ix);
                    let kept: Vec<Row> = old[from..to].iter().filter(|r| r.part == Part::Block).cloned().collect();
                    rows.extend(self.blocks_of(ix, &kept));
                }
                entry if is_step(entry) => {
                    let asks = matches!(entry, Entry::Tool(t) if t.permission.is_some() || t.judging || started(t).is_some());
                    if open || asks || shown.contains(&ix) {
                        rows.push(row(ix, Part::Entry));
                    }
                }
                _ => rows.push(row(ix, Part::Entry)),
            }
        }
        let changed_files = self.thread.turns.get(&turn.start).and_then(|t| t.changed.as_ref()).is_some_and(|c| !c.files.is_empty());
        let answered = entries[turn.clone()].iter().any(|e| matches!(e, Entry::Agent { .. }));
        if (changed_files || answered) && !running && !turn.is_empty() {
            rows.push(row(turn.end - 1, Part::Foot));
        }
        self.sums.insert(turn.start, sum);
        rows
    }

    /// The rows of the turn of entry `ix`, which changed, came, or is one of a
    /// turn that did: made again, the list told of those that differ alone.
    pub(super) fn sync_turn(&mut self, ix: usize, changed: &HashSet<usize>) {
        let turn = self.turn_of(ix);
        let from = self.rows.partition_point(|r| r.entry < turn.start);
        let to = self.rows.partition_point(|r| r.entry < turn.end);
        let old: Vec<Row> = self.rows[from..to].to_vec();
        let new = self.turn_rows(turn, changed, &old);
        let same = |a: &Row, b: &Row| a.entry == b.entry && a.part == b.part && a.start == b.start && a.end == b.end;
        let head = old.iter().zip(&new).take_while(|(a, b)| same(a, b)).count();
        let most = old.len().min(new.len()) - head;
        let tail = old.iter().rev().zip(new.iter().rev()).take(most).take_while(|(a, b)| same(a, b)).count();
        // Those both have are laid out again in place, others come or go after them.
        let both = most - tail;
        self.relaid(from + head..from + head + both);
        if old.len() != new.len() {
            self.list.splice(from + head + both..to - tail, new.len() - head - both - tail);
        }
        // What is in a card can change with the card where it was.
        for (n, _) in new.iter().enumerate().filter(|(_, r)| r.part == Part::Entry && changed.contains(&r.entry)) {
            self.relaid(from + n..from + n + 1);
        }
        self.rows.splice(from..to, new);
    }

    /// Whether a turn's steps are shown in it, turned.
    pub(super) fn fold(&mut self, start: usize, cx: &mut Context<Self>) {
        if !self.unfolded.remove(&start) {
            self.unfolded.insert(start);
        }
        // Its line stays where it was clicked, whatever comes under it.
        self.list.pause_following_tail();
        self.sync_turn(start, &HashSet::new());
        cx.notify();
    }

    /// The setting for every conversation, from here on: each step, or a
    /// turn as a line.
    pub(super) fn show_steps(&mut self, open: bool, cx: &mut Context<Self>) {
        self.steps_open = open;
        self.unfolded.clear();
        self.rebuild_rows();
        self.to_end(cx);
    }

    /// Entry `ix` in view and opened, out of the steps it is folded in.
    pub(super) fn reveal(&mut self, ix: usize) {
        let start = self.turn_of(ix).start;
        if self.thread.entries.get(ix).is_some_and(is_step) {
            if !self.is_open(start) && !self.rows.iter().any(|r| r.entry == ix && r.part == Part::Entry) {
                if !self.unfolded.remove(&start) {
                    self.unfolded.insert(start);
                }
            }
            self.expanded.insert(ix);
            self.sync_turn(ix, &HashSet::from([ix]));
        }
    }

    pub(super) fn line(&mut self, ix: usize) -> Option<Line> {
        if let Some(line) = self.lines.get(&ix) {
            return Some(line.clone());
        }
        let Some(Entry::Tool(tool)) = self.thread.entries.get(ix) else { return None };
        let line = line_of(tool, &self.root_there());
        self.lines.insert(ix, line.clone());
        Some(line)
    }

    /// A second on, the time a turn takes is told anew, while it is in view.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            let _ = this.update(cx, |this, cx| {
                this.ticking = false;
                if this.working() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_head(&mut self, start: usize, cx: &mut Context<Self>) -> AnyElement {
        let running = self.is_running(&self.turn_of(start));
        if running {
            self.tick(cx);
        }
        let sum = self.sums.get(&start).cloned().unwrap_or_default();
        let theme = cx.theme();
        let took = self.thread.turns.get(&start).and_then(|t| {
            let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            let until = t.ended.unwrap_or_else(now);
            // Cut off with its host, when is not known.
            Some(until.saturating_sub(t.started).saturating_sub(t.waited)).filter(|&ms| ms > 0 && t.started > 0)
        });
        let mut said = match (running, took) {
            (true, Some(ms)) => format!("Working {}", lasted(ms)),
            (true, None) => "Working".to_string(),
            (false, Some(ms)) => format!("Worked {}", lasted(ms)),
            (false, None) => String::new(),
        };
        let words = sum.words();
        if !words.is_empty() {
            if !said.is_empty() {
                said.push_str(" · ");
            }
            said.push_str(&words);
        } else if said.is_empty() {
            said = "Thought".into();
        }
        let open = self.is_open(start);
        div()
            .px_4()
            .pt_1()
            .pb_1()
            .w_full()
            .child(
                h_flex()
                    .id(("chat-steps", start))
                    .test_support()
                    .gap_1p5()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme.foreground))
                    .child(if open { "▾" } else { "▸" })
                    .child(said)
                    .when(sum.failed > 0, |d| d.child(format!("· {} failed", sum.failed)))
                    .on_click(cx.listener(move |this, _, _, cx| this.fold(start, cx))),
            )
            .into_any_element()
    }

    /// Under a turn: the files it changed, each a way to its change in
    /// Changes, and what can be done with its answer.
    pub(super) fn render_foot(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let start = self.turn_of(ix).start;
        let copy = self.answer_of(ix).map(|answer| h_flex().child(self.copy_button(("chat-answer-copy", answer), answer, cx).label("Copy")));
        let whole = div().px_4().pt_1().pb_2().w_full().text_color(cx.theme().muted_foreground);
        let Some(changed) = self.thread.turns.get(&start).and_then(|t| t.changed.as_ref()).filter(|c| !c.files.is_empty()) else { return whole.children(copy).into_any_element() };
        let theme = cx.theme();
        let (muted, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
        let (added, removed) = changed.files.iter().fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
        let count = changed.files.len() + changed.more as usize;
        let signs = |added: u32, removed: u32| {
            h_flex().flex_none().gap_1().children((added > 0).then(|| div().text_color(theme.success).child(format!("+{added}")))).children((removed > 0).then(|| div().text_color(theme.danger).child(format!("−{removed}"))))
        };
        let all = self.all_changed.contains(&start);
        let shown = if all { changed.files.len() } else { FILES.min(changed.files.len()) };
        let rows = changed.files.iter().take(shown).enumerate().map(|(n, file)| {
            let path = file.file.clone();
            h_flex()
                .id(SharedString::from(format!("chat-changed-{start}-{n}")))
                .gap_2()
                .cursor_pointer()
                .hover(|s| s.bg(theme.muted))
                .child(div().w(px(10.)).flex_none().text_color(muted).child(match file.status {
                    'A' => "+",
                    'D' => "−",
                    _ => "~",
                }))
                .child(div().min_w_0().truncate().font_family(mono.clone()).child(file.file.clone()))
                .child(signs(file.added, file.removed))
                .on_click(cx.listener(move |this, _, window, cx| this.review(path.clone(), 0, window, cx)))
        });
        let more = count - shown;
        let last = changed.files.last().map(|f| f.file.clone()).unwrap_or_default();
        // Past those kept with the turn, the rest is in Changes alone.
        let rest = (more > 0 || all).then(|| {
            div()
                .id(("chat-changed-more", start))
                .test_support()
                .pl(px(18.))
                .text_color(muted)
                .cursor_pointer()
                .hover(|s| s.text_color(theme.foreground))
                .child(match (all, more) {
                    (false, _) => format!("and {more} more"),
                    (true, 0) => "Show fewer".into(),
                    (true, _) => format!("and {more} more, in Changes"),
                })
                .on_click(cx.listener(move |this, _, window, cx| match all && more > 0 {
                    true => this.review(last.clone(), 0, window, cx),
                    false => this.list_changed(start, ix, cx),
                }))
        });
        whole
            .text_color(theme.foreground)
            .pt_3()
            .child(
                v_flex()
                    .text_xs()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_color(muted)
                            .child(if count == 1 { "1 file changed".to_string() } else { format!("{count} files changed") })
                            .child(signs(added, removed)),
                    )
                    .children(rows)
                    .children(rest),
            )
            .children(copy.map(|c| c.pt_1().text_color(muted)))
            .into_any_element()
    }

    /// Every file a turn changed listed under it, or the first few again.
    fn list_changed(&mut self, start: usize, ix: usize, cx: &mut Context<Self>) {
        self.list.pause_following_tail();
        if !self.all_changed.remove(&start) {
            self.all_changed.insert(start);
        }
        self.relaid(self.rows_of(ix));
        cx.notify();
    }

    /// A file's change in the Changes tab, once this view is done with the click.
    pub(super) fn review(&self, path: String, line: u32, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.task.clone();
        window.defer(cx, move |window, cx| {
            let _ = task.update(cx, |t, cx| t.review_change(&path, line, window, cx));
        });
    }

    /// A thought: its beginning on a line, all of it on a click.
    pub(super) fn render_thought(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let open = self.expanded.contains(&ix);
        let text = self.text_of(ix);
        let muted = cx.theme().muted_foreground;
        let first = ideae_core::text::ellipsized(text.trim_start().lines().next().unwrap_or_default().trim_matches(['*', '#', ' ']), 200).into_owned();
        div()
            .px_4()
            .py_0p5()
            .w_full()
            .text_xs()
            .text_color(muted)
            .child(
                h_flex()
                    .id(("chat-thought", ix))
                    .gap_2()
                    .cursor_pointer()
                    .child(div().w(px(12.)).flex_none().child("·"))
                    .child(div().flex_1().min_w_0().truncate().italic().child(if open { "Thinking".to_string() } else { first }))
                    .child(if open { "▾" } else { "▸" })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(ix, cx))),
            )
            .when(open, |d| d.child(div().pl(px(20.)).pb_1().child(self.plain(("chat-thought-text", ix), ix, text.clone(), cx))))
            .into_any_element()
    }

    /// A tool call: a line, and on a click its command, its change, what it
    /// gave back and who allowed it. One that asks is a card, all of it said.
    pub(super) fn render_tool(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(line) = self.line(ix) else { return div().into_any_element() };
        let last_step = self.working() && self.rows.iter().rev().find(|r| r.part == Part::Entry).is_some_and(|r| r.entry == ix);
        let Some(Entry::Tool(tool)) = self.thread.entries.get(ix) else { return div().into_any_element() };
        let over = matches!(tool.status.as_str(), "completed" | "failed");
        let asks = tool.permission.is_some();
        // What a command prints is shown as it comes, and until the next step:
        // it does not go from under the eyes as it ends.
        let live = tool.terminal.is_some() && (!over || last_step);
        let open = self.expanded.contains(&ix) || asks || live;
        let judging = tool.judging;
        let (status, decided, permission) = (tool.status.clone(), tool.decided.clone(), tool.permission.clone());
        let has_output = !tool.output.is_empty();
        // The command, or what else the line had no room for.
        let whole: SharedString = tool.about.clone().filter(|_| tool.kind == "execute" || tool.title.is_empty()).unwrap_or_else(|| tool.title.clone()).trim_end().to_string().into();
        let command = tool.kind == "execute" || whole.contains('\n');
        let theme = cx.theme();
        let (muted, danger, mono) = (theme.muted_foreground, theme.danger, theme.mono_font_family.clone());
        let (mark, color) = match status.as_str() {
            "completed" => ("✓", muted),
            "failed" => ("✗", danger),
            "in_progress" => ("…", theme.foreground),
            _ => ("○", theme.foreground),
        };
        let head = h_flex()
            .id(("chat-tool", ix))
            .test_support()
            .gap_2()
            .min_w_0()
            .when(!asks, |d| d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.toggle(ix, cx))))
            .child(div().w(px(12.)).flex_none().text_color(color).child(mark))
            .children(line.verb.clone().map(|v| div().flex_none().max_w(relative(0.5)).truncate().child(v)))
            .child(
                div().flex_1().min_w_0().flex().child(
                    div()
                        .id(("chat-tool-what", ix))
                        .min_w_0()
                        .truncate()
                        .when(line.code, |d| d.font_family(mono.clone()))
                        .when(over && !asks, |d| d.text_color(muted))
                        .child(line.what.clone())
                        .when_some(line.file.clone(), |d, file| {
                            d.cursor_pointer().hover(|s| s.underline()).on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_file(file.clone(), window, cx);
                            }))
                        }),
                ),
            )
            .children(started(tool).map(|id| {
                Button::new(("chat-started", ix)).xsmall().ghost().label("Open").tooltip("Show the agent it started").on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let task = this.task.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = task.update(cx, |_, cx| cx.emit(TaskEvent::ShowStarted(id)));
                    });
                }))
            }))
            .when(!asks, |d| d.child(div().flex_none().text_color(muted).child(if open { "▾" } else { "▸" })));
        let mut body = v_flex().gap_1().text_xs().child(head);
        if let (Some(why), false) = (&line.why, open) {
            body = body.child(div().pl(px(20.)).min_w_0().truncate().text_color(danger).child(why.clone()));
        }
        if open {
            let mut inner = v_flex().gap_1().pb_1().when(!asks, |d| d.pl(px(20.)));
            if command || asks {
                inner = inner.child(self.code_box(("chat-tool-command", ix), ix, whole, cx));
            }
            match self.diffs_of(ix, cx) {
                Some(diffs) => {
                    for (n, diff) in diffs.iter().enumerate() {
                        let (path, line) = (diff.path.clone(), diff.first);
                        let file = format!("{path}:{}", line.max(1));
                        let review = Button::new(("chat-review", ix * 16 + n))
                            .xsmall()
                            .ghost()
                            .label("Review in Changes")
                            .tooltip("Open this change in the Changes tab: stage or revert it, or a part of it")
                            .on_click(cx.listener(move |this, _, window, cx| this.review(path.clone(), line, window, cx)));
                        let all = diff.cut.then(|| Button::new(("chat-diff-all", ix * 16 + n)).xsmall().ghost().label("Show all").on_click(cx.listener(move |this, _, _, cx| this.show_whole(ix, cx))));
                        inner = inner.child(render_diff(ix * 16 + n, diff, h_flex().children(all).child(review).into_any_element(), cx.listener(move |this, _, window, cx| this.open_file(file.clone(), window, cx)), cx));
                    }
                }
                None => inner = inner.child(div().text_color(muted).child("Comparing…")),
            }
            if has_output && !asks {
                let (shown, left) = self.output_of(ix);
                let all = (left > 0).then(|| {
                    Button::new(("chat-output-all", ix)).xsmall().ghost().label(format!("Show {left} lines above")).on_click(cx.listener(move |this, _, _, cx| this.show_whole(ix, cx)))
                });
                inner = inner.children(all.map(|b| h_flex().child(b))).child(self.code_box(("chat-tool-output", ix), ix, shown, cx));
            }
            if let Some(decided) = decided.filter(|_| !asks) {
                inner = inner.child(div().text_color(muted).child(decided));
            }
            body = body.child(inner);
        }
        if judging {
            body = body.child(div().pl(px(20.)).text_color(muted).child("The agent's model checks whether it may run…"));
        }
        if let Some(permission) = &permission {
            if permission.until.is_some() {
                self.tick(cx);
            }
            body = body.child(self.render_answers(ix, permission, cx));
        }
        let warning = cx.theme().warning;
        div().px_4().py_0p5().w_full().child(if asks { body.my_1().px_3().py_2().border_1().border_color(warning).rounded_md() } else { body }).into_any_element()
    }

    /// Text of a program: in its font, selected with the mouse, copied by a button.
    fn code_box(&self, id: (&'static str, usize), ix: usize, text: SharedString, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let group = SharedString::from(format!("{}-{}", id.0, id.1));
        div()
            .group(group.clone())
            .relative()
            .w_full()
            .rounded_sm()
            .bg(theme.muted)
            // Whole where words were found in it, to be gone to.
            .child(div().id(id).px_2().py_1().when(!self.found(ix), |d| d.max_h(px(480.)).overflow_y_scroll()).font_family(theme.mono_font_family.clone()).child(self.plain(SharedString::from(format!("{group}-text")), ix, text.clone(), cx)))
            .child(div().absolute().top_0().right_1().bg(theme.muted).rounded_sm().opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)).child(gpui_kit::component::clipboard::Clipboard::new(SharedString::from(format!("{group}-copy"))).value(text).xsmall()))
            .into_any_element()
    }

    /// A long output or change asked for whole.
    fn show_whole(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.whole.insert(ix);
        self.forget(Some(ix));
        self.relaid(self.rows_of(ix));
        cx.notify();
    }

    /// A tool call's output as shown, and how many lines before it are not.
    fn output_of(&mut self, ix: usize) -> (SharedString, usize) {
        const LAST: usize = 30;
        let left = match self.thread.entries.get(ix) {
            Some(Entry::Tool(tool)) if !self.whole.contains(&ix) => *self.left.entry(ix).or_insert_with(|| tool.output.lines().count().saturating_sub(LAST)),
            _ => 0,
        };
        if let Some(text) = self.texts.get(&ix) {
            return (text.clone(), left);
        }
        let Some(Entry::Tool(tool)) = self.thread.entries.get(ix) else { return Default::default() };
        let text: SharedString = tool.output.lines().skip(left).collect::<Vec<_>>().join("\n").into();
        self.texts.insert(ix, text.clone());
        (text, left)
    }
}

#[cfg(test)]
mod tests {
    use super::{from_root, lasted, line_of};
    use crate::acp::thread::Tool;

    #[test]
    fn a_step_is_said_in_a_line() {
        let root = "/w/task";
        let tool = |title: &str, kind: &str, about: Option<&str>| Tool { title: title.into(), kind: kind.into(), about: about.map(Into::into), status: "completed".into(), ..Default::default() };
        let said = |t: &Tool| {
            let l = line_of(t, root);
            (l.verb.map(|v| v.to_string()), l.what.to_string(), l.code)
        };
        assert_eq!(said(&tool("read", "read", Some("src/a.rs"))), (Some("Read".into()), "src/a.rs".into(), true));
        assert_eq!(said(&tool("/w/task/src/a.rs", "edit", None)), (Some("Edit".into()), "src/a.rs".into(), true));
        assert_eq!(said(&tool("cd /w/task && git -C /w/task log\nmore", "execute", None)), (None, "git log …".into(), true));
        assert_eq!(said(&tool("Run the tests", "execute", Some("cargo test"))), (Some("Run the tests".into()), "cargo test".into(), true));
        assert_eq!(said(&tool("Reading form.ts", "read", None)), (None, "Reading form.ts".into(), false));
        assert_eq!(from_root("ls /w/task /w/task2 /w/task/x", root), "ls . /w/task2 x", "a folder beside it keeps its name");
        let named = Tool { about: Some("cd x && curl a.b\npython3 b.py".into()), ..tool("cd x && curl…", "execute", None) };
        assert_eq!((line_of(&named, root).verb, line_of(&named, root).what.as_ref()), (None, "cd x && curl a.b …"));
        let failed = Tool { status: "failed".into(), output: "one\nerror: no such file\nend\n".into(), ..tool("cargo test", "execute", None) };
        assert_eq!(line_of(&failed, root).why.as_deref(), Some("error: no such file"));
        assert_eq!((lasted(400), lasted(843_000), lasted(7_500_000)), ("1s".into(), "14m 3s".into(), "2h 5m".into()));
    }
}
