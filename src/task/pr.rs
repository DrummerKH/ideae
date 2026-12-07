use super::*;

// ---------------------------------------------------------------- PR feedback

impl TaskView {
    /// "PR #12: 3 comments → agent", while reviewers left something open.
    pub(super) fn render_pr_feedback(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pr = self.pr.clone().filter(|p| p.open_feedback > 0)?;
        let n = pr.open_feedback;
        Some(
            Button::new("pr-feedback")
                .xsmall()
                .ghost()
                .disabled(self.busy.is_some())
                .label(format!("PR #{}: {n} comment{} → agent", pr.number, if n == 1 { "" } else { "s" }))
                .tooltip("Put the unresolved review threads and change requests into the agent's prompt")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.send_pr_feedback(pr.clone(), window, cx)
                }))
                .into_any_element(),
        )
    }

    pub(super) fn send_pr_feedback(&mut self, pr: crate::pr::Pr, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("PR feedback");
        cx.notify();
        let root = self.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            let job_pr = pr.clone();
            let feedback = cx.background_spawn(crate::procs::on_thread(move || { crate::pr::feedback(&root, &job_pr) })).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match feedback {
                    Some(f) if f.len() > 0 => {
                        this.paste_to_agent(f.message(&pr), window, cx);
                        this.action = Some((true, format!("{} review point(s) in the agent's prompt", f.len())));
                    }
                    Some(_) => this.action = Some((true, "No open review comments".into())),
                    None => this.action = Some((false, "PR feedback: gh could not read the review".into())),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

// ---------------------------------------------------------------- PR threads in the code

/// How long threads read stay as they were before they are read again,
/// while the task is in view: replies come with no other sign.
const THREADS_STALE: Duration = Duration::from_secs(300);

/// The request's open review threads, read for this worktree.
#[derive(Default)]
pub(super) struct PrThreads {
    /// What they were read for: the request, its count of open threads,
    /// and HEAD.
    read_for: Option<(u64, usize, String)>,
    read_at: Option<std::time::Instant>,
    reading: bool,
    read: Option<Rc<ReadThreads>>,
    /// The threads read with the files renamed since by their new names, for the read and the renames they are of:
    /// placed again at every write of an agent, not copied again.
    renamed_copy: Option<(usize, Rc<std::collections::BTreeMap<String, String>>, Rc<[crate::pr::Thread]>)>,
    /// What they were last placed by: the threads read, HEAD, and the
    /// uncommitted patch.
    placed_for: Option<(usize, String, u64)>,
    placing: bool,
    pub(super) shown: Rc<ShownThreads>,
}

/// The threads as read: the request's last commit, which their lines are of,
/// and the threads, shared with what shows them.
pub(super) struct ReadThreads {
    head: String,
    threads: Rc<[crate::pr::Thread]>,
}

/// The threads as this worktree shows them, handed to Changes and the open
/// files.
#[derive(Default, PartialEq)]
pub(crate) struct ShownThreads {
    pub number: u64,
    /// As read; a file renamed since by its new name.
    pub threads: Rc<[crate::pr::Thread]>,
    /// Each one's line in the worktree's file (from 1), and whether that
    /// line was changed since the last commit; None: not in the code.
    pub lines: Vec<Option<(u32, bool)>>,
    /// Why none is in the code: the request's last commit is not HEAD.
    pub elsewhere: Option<String>,
}

impl ShownThreads {
    /// The threads on lines of `path` (relative to the worktree): index, thread, line.
    pub fn in_file<'a>(&'a self, path: &'a str) -> impl Iterator<Item = (usize, &'a crate::pr::Thread, u32)> + 'a {
        self.threads.iter().zip(&self.lines).enumerate().filter(move |(_, (t, _))| t.path == path).filter_map(|(i, (t, line))| Some((i, t, line.as_ref()?.0)))
    }
}

/// Where line `line` (from 1) of HEAD's text is in the worktree's, by the
/// changes between them (`git::line_changes`), and whether it was changed
/// itself: then it is where its change is.
pub(super) fn line_now(line: u32, changes: &[[u32; 4]]) -> (u32, bool) {
    let mut now = line;
    for &[a, b, c, d] in changes {
        if b > 0 && (a..a + b).contains(&line) {
            return (c.max(1), true);
        }
        // The first line after the change on each side: a change that only
        // adds is after old line `a`; one that only removes, after new line `c`.
        let (old_after, new_after) = (if b == 0 { a + 1 } else { a + b }, if d == 0 { c + 1 } else { c + d });
        if line < old_after {
            break;
        }
        now = line - old_after + new_after;
    }
    (now, false)
}

impl TaskView {
    /// The request's threads, read again when the request, its count of
    /// open feedback or HEAD changed, or a while since; placed again when
    /// the uncommitted changes did. After every refresh: nothing asked
    /// when nothing changed.
    pub(super) fn sync_pr_threads(&mut self, cx: &mut Context<Self>) {
        let pr = self.pr.clone().filter(|pr| matches!(pr.state, crate::pr::PrState::Open | crate::pr::PrState::Draft) && pr.open_threads > 0);
        let Some(pr) = pr else {
            if self.pr_threads.read.is_some() || !self.pr_threads.shown.threads.is_empty() {
                self.pr_threads = PrThreads::default();
                self.give_pr_threads(cx);
            }
            return;
        };
        let key = (pr.number, pr.open_threads, self.branch_info.oid.clone());
        let stale = self.pr_threads.read_at.is_none_or(|at| at.elapsed() > THREADS_STALE);
        if self.visible && !self.pr_threads.reading && (self.pr_threads.read_for.as_ref() != Some(&key) || stale) {
            self.read_pr_threads(pr, key, cx);
        }
        self.place_pr_threads(cx);
    }

    fn read_pr_threads(&mut self, pr: crate::pr::Pr, key: (u64, usize, String), cx: &mut Context<Self>) {
        self.pr_threads.reading = true;
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let feedback = cx.background_spawn(crate::procs::on_thread(move || crate::pr::feedback(&root, &pr))).await;
            let _ = this.update(cx, |this, cx| {
                let threads = &mut this.pr_threads;
                threads.reading = false;
                // Not answered: what was read stays, and it is asked again once it is stale, not at every refresh.
                threads.read_at = Some(std::time::Instant::now());
                threads.read_for = Some(key.clone());
                if let Some(feedback) = feedback {
                    threads.read = Some(Rc::new(ReadThreads { head: feedback.head, threads: feedback.threads.into() }));
                    threads.placed_for = None;
                    // Its number, for what is done with them.
                    let number = key.0;
                    let shown = &mut threads.shown;
                    if shown.number != number {
                        *shown = Rc::new(ShownThreads { number, ..ShownThreads::default() });
                    }
                }
                this.place_pr_threads(cx);
            });
        })
        .detach();
    }

    /// Each thread's line in the worktree's file: only when HEAD is the
    /// request's last commit, which the host's lines are of. Lines changed
    /// since are counted through the uncommitted diff; a file not changed
    /// asks git nothing.
    fn place_pr_threads(&mut self, cx: &mut Context<Self>) {
        let Some(feedback) = self.pr_threads.read.clone() else { return };
        let head = self.branch_info.oid.clone();
        let key = (Rc::as_ptr(&feedback) as usize, head.clone(), self.patch_gen);
        if self.pr_threads.placing || self.pr_threads.placed_for.as_ref() == Some(&key) {
            return;
        }
        let number = self.pr_threads.shown.number;
        // Renamed since the request's last commit: a thread on the old name is on the new one.
        let renamed: Rc<std::collections::BTreeMap<String, String>> = Rc::new(
            self.uncommitted_diff
                .iter()
                .filter_map(|f| f.original_path().filter(|old| *old != f.path()).map(|old| (old.to_string(), f.path().to_string())))
                .filter(|(old, _)| feedback.threads.iter().any(|t| t.path == *old))
                .collect(),
        );
        // The threads read, shared; copied only when one is on a file renamed since, and once for those renames.
        let threads = if renamed.is_empty() {
            feedback.threads.clone()
        } else {
            let of = Rc::as_ptr(&feedback) as usize;
            match &self.pr_threads.renamed_copy {
                Some((at, renames, copy)) if *at == of && *renames == renamed => copy.clone(),
                _ => {
                    let copy: Rc<[crate::pr::Thread]> = feedback
                        .threads
                        .iter()
                        .map(|t| {
                            let mut t = t.clone();
                            if let Some(new) = renamed.get(&t.path) {
                                t.path = new.clone();
                            }
                            t
                        })
                        .collect();
                    self.pr_threads.renamed_copy = Some((of, renamed.clone(), copy.clone()));
                    copy
                }
            }
        };
        let shown = move |lines: Vec<Option<(u32, bool)>>, elsewhere: Option<String>| Rc::new(ShownThreads { number, threads: threads.clone(), lines, elsewhere });
        if feedback.head.is_empty() || feedback.head != head {
            let short = |oid: &str| oid.chars().take(7).collect::<String>();
            let why = format!(
                "Not in the code: the request's last commit {} is not this worktree's {}. Pull or push, and they come.",
                short(&feedback.head),
                short(&head)
            );
            self.pr_threads.placed_for = Some(key);
            self.set_shown_threads(shown(vec![None; feedback.threads.len()], Some(why)), cx);
            return;
        }
        // A renamed file asked by both its names, for git to tell its lines' changes across the rename.
        let changed: Vec<String> = {
            let mut paths: Vec<String> = feedback
                .threads
                .iter()
                .filter(|t| t.line_in_head().is_some())
                .flat_map(|t| match renamed.get(&t.path) {
                    Some(new) => vec![t.path.clone(), new.clone()],
                    None if self.changed_paths.contains(t.path.as_str()) => vec![t.path.clone()],
                    None => Vec::new(),
                })
                .collect();
            paths.sort();
            paths.dedup();
            paths
        };
        let of = feedback.clone();
        let place = move |changes: &std::collections::HashMap<String, Vec<[u32; 4]>>| -> Vec<Option<(u32, bool)>> {
            of
                .threads
                .iter()
                .map(|t| {
                    let line = u32::try_from(t.line_in_head()?).ok()?;
                    let path = renamed.get(&t.path).unwrap_or(&t.path);
                    Some(line_now(line, changes.get(path).map_or(&[][..], Vec::as_slice)))
                })
                .collect()
        };
        if changed.is_empty() {
            self.pr_threads.placed_for = Some(key);
            self.set_shown_threads(shown(place(&Default::default()), None), cx);
            return;
        }
        self.pr_threads.placing = true;
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let changes = cx.background_spawn(crate::procs::on_thread(move || git::line_changes(&root, &changed))).await;
            let _ = this.update(cx, |this, cx| {
                this.pr_threads.placing = false;
                // Changed meanwhile: placed again at once, by what is now.
                this.pr_threads.placed_for = Some(key);
                this.set_shown_threads(shown(place(&changes), None), cx);
                this.place_pr_threads(cx);
            });
        })
        .detach();
    }

    /// Placed again, as they were: an agent's every write places them, and
    /// nothing is handed on for that.
    fn set_shown_threads(&mut self, shown: Rc<ShownThreads>, cx: &mut Context<Self>) {
        if *self.pr_threads.shown != *shown {
            self.pr_threads.shown = shown;
            self.give_pr_threads(cx);
        }
    }

    /// The threads to Changes and to every open file.
    fn give_pr_threads(&mut self, cx: &mut Context<Self>) {
        let shown = self.pr_threads.shown.clone();
        self.changes.update(cx, |c, cx| {
            c.pr_threads = shown.clone();
            cx.notify();
        });
        for tab in &self.tabs {
            if let TabKind::File(file) = &tab.kind {
                file.update(cx, |f, cx| f.set_pr_threads(shown.clone(), cx));
            }
        }
        cx.notify();
    }

    /// A reply to thread `id`, asked in a dialog and posted at once.
    pub(super) fn reply_to_pr_thread(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.pr_threads.shown.threads.iter().find(|t| t.id == id) else { return };
        let who = thread.comments.first().map(|(author, _)| author.clone()).unwrap_or_default();
        let at = match thread.line {
            Some(line) => format!("{}:{line}", thread.path),
            None => thread.path.clone(),
        };
        super::changes::ask_text(
            format!("Reply to {who} on {at}"),
            "Your reply, posted on the request at once",
            ("pr-reply-send", "Reply"),
            move |this: &mut TaskView, text, _, cx| this.post_to_pr_thread(id.clone(), Some(text), cx),
            window,
            cx,
        );
    }

    pub(super) fn resolve_pr_thread(&mut self, id: String, cx: &mut Context<Self>) {
        self.post_to_pr_thread(id, None, cx);
    }

    /// `text` as a reply to thread `id`, or the thread resolved without
    /// one; then the threads are read again. A resolved one goes at once.
    fn post_to_pr_thread(&mut self, id: String, text: Option<String>, cx: &mut Context<Self>) {
        let Some(pr) = self.pr.clone() else { return };
        let root = self.root.clone();
        let (job_id, job_text) = (id.clone(), text.clone());
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(crate::procs::on_thread(move || match &job_text {
                    Some(text) => crate::pr::reply(&root, &pr, &job_id, text),
                    None => crate::pr::resolve(&root, &pr, &job_id),
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                let replied = text.is_some();
                this.action = Some(match &done {
                    Ok(()) if replied => (true, "Replied on the request".into()),
                    Ok(()) => (true, "Thread resolved".into()),
                    Err(e) if replied => (false, format!("The reply was not posted: {e}")),
                    Err(e) => (false, format!("Not resolved: {e}")),
                });
                if done.is_ok() {
                    if !replied && let Some(read) = this.pr_threads.read.clone() {
                        let threads = read.threads.iter().filter(|t| t.id != id).cloned().collect();
                        this.pr_threads.read = Some(Rc::new(ReadThreads { head: read.head.clone(), threads }));
                        this.place_pr_threads(cx);
                    }
                    this.pr_threads.read_at = None;
                    this.sync_pr_threads(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// A thread as Changes shows it under its line and an open file over it,
/// framed as Changes frames a file: a band with who began it (and `extra`
/// at its end), what was said, and Reply, Resolve and its page at the left,
/// near on a wide screen.
pub(super) fn render_thread(thread: &crate::pr::Thread, ix: usize, changed: bool, task: &WeakEntity<TaskView>, extra: Option<AnyElement>, cx: &App) -> Div {
    let theme = cx.theme();
    let (muted, line) = (theme.muted_foreground, theme.foreground.opacity(0.14));
    let band = theme.background.blend(theme.foreground.opacity(0.07));
    let starter = thread.comments.first().map(|(who, _)| who.clone()).unwrap_or_default();
    // The first one's author is the band's; those who answered are named over their words.
    let comments = thread.comments.iter().enumerate().map(|(n, (author, text))| {
        v_flex()
            .gap(px(2.))
            .when(n > 0, |said| said.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(muted).child(author.clone())))
            .child(gpui_kit::component::text::TextView::markdown(SharedString::from(format!("pr-thread-{ix}-{n}-{}", thread.id)), text.clone()).selectable(true))
    });
    let (reply_task, resolve_task, id, also_id, url) = (task.clone(), task.clone(), thread.id.clone(), thread.id.clone(), thread.url.clone());
    // Buttons, not words to click: what the thread asks of you.
    let actions = h_flex()
        .gap_2()
        .items_center()
        .when(thread.can_reply, |row| {
            row.child(Button::new(("pr-thread-reply", ix)).small().label("Reply…").on_click(move |_, window, cx| {
                cx.stop_propagation();
                let id = id.clone();
                let _ = reply_task.update(cx, |t, cx| t.reply_to_pr_thread(id, window, cx));
            }))
        })
        .when(thread.can_resolve, |row| {
            row.child(Button::new(("pr-thread-resolve", ix)).small().label("Resolve").tooltip("Mark it resolved on the request").on_click(move |_, _, cx| {
                cx.stop_propagation();
                let id = also_id.clone();
                let _ = resolve_task.update(cx, |t, cx| t.resolve_pr_thread(id, cx));
            }))
        })
        .when(!url.is_empty(), |row| {
            row.child(Button::new(("pr-thread-open", ix)).small().label("Open ↗").tooltip("The thread on the request's page").on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url);
            }))
        })
        .when(changed, |row| row.child(div().pl_2().text_xs().text_color(muted).child("The line was changed since the last commit")));
    // A bar down its left in the theme's yellow, as a review note to the agent has one in the accent: a
    // reviewer's, told from yours at a glance. A border is of one color, so the frame's faint line is the
    // inner one's, on its other sides.
    v_flex()
        .rounded(px(5.))
        .border_l_2()
        .border_color(theme.yellow)
        .bg(theme.background)
        .child(
            v_flex()
                .rounded_r(px(5.))
                .border_t_1()
                .border_r_1()
                .border_b_1()
                .border_color(line)
                .child(
                    h_flex()
                        .h(px(32.))
                        .px_3()
                        .gap_2()
                        .rounded_tr(px(4.))
                        .bg(band)
                        .border_b_1()
                        .border_color(line)
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(starter))
                        .children(extra),
                )
                .child(v_flex().px_3().pt_2().pb_3().gap_3().text_sm().children(comments).child(actions)),
        )
}

/// The inlays of the threads in an open file, and the prefix of their ids.
pub(super) const PR_THREADS: &str = "pr-threads";
pub(super) const PR_THREAD_ID: &str = "pr-thread:";
/// The most of a thread's first words at its line's end.
const SUMMARY_CHARS: usize = 60;

/// What a thread's line ends with: who began it, their first words, and
/// how many said something when more than one did.
pub(super) fn thread_summary(thread: &crate::pr::Thread) -> String {
    let (who, text) = thread.comments.first().map(|(who, text)| (who.as_str(), text.as_str())).unwrap_or_default();
    let first = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let mut shown: String = first.chars().take(SUMMARY_CHARS).collect();
    if first.chars().nth(SUMMARY_CHARS).is_some() {
        shown.push('…');
    }
    let more = if thread.comments.len() > 1 { format!(" · {}", thread.comments.len()) } else { String::new() };
    format!("💬 {who}: {shown}{more}")
}

impl FileView {
    /// The request's threads, from the task: those of this file at their lines' ends.
    pub(super) fn set_pr_threads(&mut self, shown: Rc<ShownThreads>, cx: &mut Context<Self>) {
        self.pr_threads = shown;
        if self.thread_popup.as_ref().is_some_and(|id| !self.pr_threads.threads.iter().any(|t| t.id == *id)) {
            self.thread_popup = None;
        }
        self.show_pr_threads(cx);
    }

    /// Not while the text has unsaved edits: the lines are the file's on
    /// disk, and the inlays set follow the edits.
    pub(super) fn show_pr_threads(&mut self, cx: &mut Context<Self>) {
        if self.dirty {
            return;
        }
        let Some(rel) = self.path.strip_prefix(&self.root).ok().map(|rel| rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")) else {
            return;
        };
        let shown = self.pr_threads.clone();
        let color = cx.theme().blue;
        self.editor.update(cx, |state, cx| {
            let lines = state.text().lines_len();
            let inlays = shown
                .in_file(&rel)
                .filter(|(_, _, line)| (*line as usize) <= lines)
                .map(|(_, thread, line)| {
                    Inlay::new(state.text().line_end_offset(line as usize - 1), thread_summary(thread))
                        .style(InlayStyle { color: Some(color), background: Some(color.opacity(0.12)), margin_left: 4., ..Default::default() })
                        .id(format!("{PR_THREAD_ID}{}", thread.id))
                })
                .collect();
            state.set_inlays(PR_THREADS, None, inlays, cx);
        });
    }

    pub(super) fn open_thread_popup(&mut self, id: &str, cx: &mut Context<Self>) {
        self.change_popup = None;
        self.thread_popup = Some(id.to_string());
        cx.notify();
    }

    pub(super) fn close_thread_popup(&mut self, cx: &mut Context<Self>) {
        if self.thread_popup.take().is_some() {
            cx.notify();
        }
    }

    /// The thread clicked at its line's end, under that line, over the text.
    pub(super) fn render_thread_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.thread_popup.as_ref()?;
        let ix = self.pr_threads.threads.iter().position(|t| t.id == *id)?;
        let thread = &self.pr_threads.threads[ix];
        let changed = self.pr_threads.lines.get(ix).copied().flatten().is_some_and(|(_, changed)| changed);
        let editor = self.editor.read(cx);
        let want = format!("{PR_THREAD_ID}{id}");
        // Where its inlay is now: it went with the edits.
        let offset = editor.inlays().find(|inlay| inlay.id.as_deref() == Some(want.as_str()))?.offset;
        let line = editor.range_to_bounds(&(offset..offset))?;
        let at = point(editor.input_bounds().origin.x, line.bottom());
        let close = Button::new("pr-thread-close").xsmall().ghost().label("×").tooltip("Close (Esc)").on_click(cx.listener(|this, _, _, cx| this.close_thread_popup(cx)));
        let card = div()
            .id("pr-thread-popup")
            .occlude()
            .w(px(560.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .rounded(px(5.))
            .shadow_md()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_thread_popup(cx)))
            .child(render_thread(thread, ix, changed, &self.task, Some(close.into_any_element()), cx));
        Some(deferred(anchored().position(at).snap_to_window().child(card)).with_priority(1).into_any_element())
    }
}

/// `file` as the panels name it: relative to the worktree, with slashes.
/// The agent may name the worktree through another path than the app does
/// (a symlink on the way), so the real paths are compared too.
pub(super) fn path_in(root: &std::path::Path, file: &std::path::Path) -> Option<String> {
    let real = |path: &std::path::Path| match (path.parent(), path.file_name()) {
        // The file itself may not be there yet.
        (Some(parent), Some(name)) => parent.canonicalize().ok().map(|parent| parent.join(name)),
        _ => None,
    };
    let rel = match file.strip_prefix(root) {
        Ok(rel) => rel.to_path_buf(),
        Err(_) => real(file)?.strip_prefix(root.canonicalize().ok()?).ok()?.to_path_buf(),
    };
    let parts: Vec<_> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
mod line_now_tests {
    use super::line_now;

    #[test]
    fn a_thread_s_line_follows_the_changes_before_it() {
        // Line 3 made two, lines 10 and 11 removed.
        let changes = [[3, 1, 3, 2], [10, 2, 10, 0]];
        assert_eq!(line_now(1, &changes), (1, false));
        assert_eq!(line_now(3, &changes), (3, true));
        assert_eq!(line_now(4, &changes), (5, false));
        assert_eq!(line_now(9, &changes), (10, false));
        assert_eq!(line_now(11, &changes), (10, true));
        assert_eq!(line_now(12, &changes), (11, false));
        // Two lines put after line 5.
        assert_eq!(line_now(5, &[[5, 0, 6, 2]]), (5, false));
        assert_eq!(line_now(6, &[[5, 0, 6, 2]]), (8, false));
        // The first line removed: what was after it is where it was.
        assert_eq!(line_now(1, &[[1, 1, 0, 0]]), (1, true));
        assert_eq!(line_now(2, &[[1, 1, 0, 0]]), (1, false));
        assert_eq!(line_now(7, &[]), (7, false));
    }
}

#[cfg(test)]
mod path_in_tests {
    use std::path::Path;

    use super::path_in;

    #[test]
    fn relative_to_the_worktree_also_through_a_symlink() {
        assert_eq!(path_in(Path::new("/w/t"), Path::new("/w/t/src/a.rs")).as_deref(), Some("src/a.rs"));
        assert_eq!(path_in(Path::new("/w/t"), Path::new("/w/other/a.rs")), None);
        #[cfg(unix)]
        {
            let dir = std::env::temp_dir().join(format!("ideae-path-in-{}", std::process::id()));
            let (real, link) = (dir.join("real"), dir.join("link"));
            std::fs::create_dir_all(real.join("src")).unwrap();
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert_eq!(path_in(&link, &real.join("src/new.rs")).as_deref(), Some("src/new.rs"));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

// ---------------------------------------------------------------- a request made

impl TaskView {
    /// What a request of this task says of its tickets, as its project's
    /// layers set it, `closes` as chosen.
    pub(super) fn request_text(&self, closes: &str) -> git::RequestText {
        let values = &crate::layers::of_root(&self.root).values;
        let tickets: Vec<(String, String)> = if crate::state::with_settings(|s| s.tickets) {
            self.links.iter().filter(|l| l.is_ticket()).map(|l| (l.key.clone(), l.url.clone())).collect()
        } else {
            Vec::new()
        };
        git::RequestText {
            title_template: values.pr_title.clone(),
            key: tickets.first().map(|(k, _)| k.clone()).unwrap_or_default(),
            tickets,
            closes: closes.to_string(),
        }
    }

    /// Makes the branch's request, or opens the one there. With tickets,
    /// asks first what it says of them: Fixes (its tracker may close them
    /// when it is merged), Refs, or nothing.
    pub(super) fn make_request(&mut self, upstream: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A review's branch with no request yet: making one pushes it.
        if self.review && self.pr.is_none() {
            return self.confirm_review_push(Rc::new(move |t: &mut Self, window: &mut Window, cx: &mut Context<Self>| t.make_request_now(upstream, window, cx)), window, cx);
        }
        self.make_request_now(upstream, window, cx);
    }

    fn make_request_now(&mut self, upstream: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tickets: Vec<String> = self.links.iter().filter(|l| l.is_ticket()).map(|l| l.key.clone()).collect();
        // Its request there already: opened, nothing to ask.
        if tickets.is_empty() || self.pr.is_some() || !crate::state::with_settings(|s| s.tickets) {
            let text = self.request_text("none");
            return self.run_action("PR", move |root| git::pull_request(&root, upstream, &text), true, window, cx);
        }
        let first = crate::layers::of_root(&self.root).values.closes.clone();
        let chosen = std::rc::Rc::new(std::cell::RefCell::new(first));
        let view = cx.weak_entity();
        let template = crate::layers::of_root(&self.root).values.pr_title.clone();
        let title = crate::layers::request_title(&template, &tickets[0], "…");
        window.open_dialog(cx, move |dialog, _, cx| {
            let (chosen, view) = (chosen.clone(), view.clone());
            let muted = cx.theme().muted_foreground;
            let now = chosen.borrow().clone();
            let mut choices = v_flex().gap_1();
            for (word, label) in crate::layers_ui::CLOSES {
                let chosen = chosen.clone();
                choices = choices.child(
                    gpui_kit::component::checkbox::Checkbox::new(SharedString::from(format!("request-{word}"))).label(format!("{label}: {}", tickets.join(", "))).checked(now == word).on_click(move |_, window, _| {
                        *chosen.borrow_mut() = word.to_string();
                        window.refresh();
                    }),
                );
            }
            let make = move |window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                let closes = chosen.borrow().clone();
                let _ = view.update(cx, |t, cx| {
                    let text = t.request_text(&closes);
                    t.run_action("PR", move |root| git::pull_request(&root, upstream, &text), true, window, cx)
                });
            };
            let make = std::rc::Rc::new(make);
            let (ok, button) = (make.clone(), make.clone());
            dialog
                .title("Pull request")
                .w(px(520.))
                .on_ok(move |_, window, cx| {
                    ok(window, cx);
                    false
                })
                .child(
                    v_flex()
                        .gap_2()
                        .child(div().text_sm().child(format!("Its title: {title}")))
                        .child(div().text_xs().text_color(muted).child("The description says of its tickets:"))
                        .child(choices),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(div().flex_1())
                        .child(Button::new("request-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("request-make").primary().label("Create").on_click(move |_, window, cx| button(window, cx))),
                )
        });
    }
}

// ---------------------------------------------------------------- the key in commits

impl TaskView {
    /// What an empty commit box starts with: its ticket's key, or nothing.
    pub(super) fn commit_start(&self) -> String {
        self.commit_key.as_ref().map(|k| format!("{k} ")).unwrap_or_default()
    }

    /// Whether the commit box holds nothing of anyone's: empty, or its key alone.
    pub(super) fn commit_box_blank(&self, cx: &App) -> bool {
        let now = self.commit_input.read(cx).value();
        let now = now.trim();
        now.is_empty() || now == self.commit_start().trim()
    }

    /// The key its commit box starts with, set again; an empty box takes it.
    pub fn set_commit_key(&mut self, key: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.commit_key == key {
            return;
        }
        let was = self.commit_start();
        self.commit_key = key;
        let now = self.commit_input.read(cx).value().to_string();
        if now.trim().is_empty() || now == was {
            let start = self.commit_start();
            self.commit_input.update(cx, |i, cx| i.set_value(start, window, cx));
        }
    }
}
