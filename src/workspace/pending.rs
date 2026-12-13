//! A task being made (new, from a question or a chat, restored, a request
//! fetched) or its host being connected: in view at once in place of the
//! task, with what is being done and a draft for its agent that has the
//! keyboard, so that nothing typed meanwhile goes to the task left. Made, it
//! comes into view only if it is still the one looked at; what was typed goes
//! to its agent.

use super::*;
use gpui_kit::component::{
    ActiveTheme as _,
    input::{Textarea, TextareaState},
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Typed in its draft as late as this, a task made waits for the typing to pause.
const TYPING_PAUSE: Duration = Duration::from_millis(1500);

/// What the background work of a task being made is at, for its view.
#[derive(Clone, Default)]
pub struct Stage(Arc<Mutex<SharedString>>);

impl Stage {
    pub fn set(&self, what: &'static str) {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = what.into();
    }

    fn get(&self) -> SharedString {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

/// A task being made, as the window shows it.
pub struct Pending {
    draft: Entity<TextareaState>,
    /// Enter pressed: the draft is sent once its agent is up, not left in its input.
    send: bool,
    /// The task in view when it was asked for: back there if it cannot be made.
    pub(super) from: Option<PathBuf>,
    since: Instant,
    pub(super) stage: Stage,
    /// Was in view: made out of view, it is told of.
    watched: bool,
    /// Its agent is sent a prompt as it starts: the draft goes with it, Enter or not.
    sends: bool,
    /// When its draft was last typed in: made meanwhile, it waits for a pause.
    typed_at: Option<Instant>,
    /// Made, waiting for a pause in typing to come into view; with what its agent is to be given.
    pub(super) ready: Option<(Option<(String, bool)>, crate::attach::Attached)>,
    _draft_events: Subscription,
    _tick: Task<()>,
}

impl Workspace {
    /// The task at `path`, just listed as being made, gets its view: in front
    /// when `show` (the user asked for it), else made out of sight (one an
    /// agent started). `sends`: its agent is sent a prompt as it starts.
    /// Its background work tells `Stage` what it is at.
    pub(super) fn making(&mut self, path: &Path, show: bool, sends: bool, window: &mut Window, cx: &mut Context<Self>) -> Stage {
        let stage = Stage::default();
        let draft = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 12)
                .submit_on_enter(true)
                .placeholder("For its agent, meanwhile")
        });
        let events = cx.subscribe_in(&draft, window, |this, draft, event: &InputEvent, window, cx| {
            let text = draft.read(cx).value();
            let Some(p) = this.pending_of(draft) else { return };
            match event {
                InputEvent::Change => p.typed_at = Some(Instant::now()),
                InputEvent::PressEnter { shift: false, .. } => {
                    p.send = !text.trim().is_empty();
                    // Made and only waiting for the typing to pause: Enter is that.
                    if p.ready.is_some() {
                        p.typed_at = None;
                        this.tick_pending(draft.entity_id(), window, cx);
                    }
                    cx.notify();
                }
                _ => {}
            }
        });
        // Its time and stage redrawn while it is in view; made, in view at a pause in typing.
        let id = draft.entity_id();
        let tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let Ok(going) = this.update_in(cx, |this, window, cx| this.tick_pending(id, window, cx)) else { return };
                if !going {
                    return;
                }
            }
        });
        let from = self.active.clone().filter(|a| a != path);
        if let Some(entry) = self.entry_mut(path) {
            entry.live.pending = Some(Pending { draft, send: false, from, since: Instant::now(), stage: stage.clone(), watched: false, sends, typed_at: None, ready: None, _draft_events: events, _tick: tick });
        }
        if show {
            self.show_pending(path, window, cx);
        }
        stage
    }

    /// A pending task's beat (by its draft): redrawn in view; made, brought
    /// into view at a pause in typing, or at once when looked away from.
    /// False once it is no longer pending.
    fn tick_pending(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(t) = self.projects.iter().flat_map(|p| &p.tasks).find(|t| t.live.pending.as_ref().is_some_and(|p| p.draft.entity_id() == id)) else { return false };
        let (path, p) = (t.path.clone(), t.live.pending.as_ref().expect("found by it"));
        let shown = self.active.as_deref() == Some(path.as_path());
        let paused = p.typed_at.is_none_or(|at| at.elapsed() >= TYPING_PAUSE);
        if p.ready.is_some() && (paused || !shown) {
            let (prompt, files) = self.entry_mut(&path).and_then(|e| e.live.pending.as_mut()).and_then(|p| p.ready.take()).unwrap_or_default();
            self.finish_made(&path, prompt, files, window, cx);
            return false;
        }
        if shown {
            cx.notify();
        }
        true
    }

    fn pending_of(&mut self, draft: &Entity<TextareaState>) -> Option<&mut Pending> {
        self.projects.iter_mut().flat_map(|p| &mut p.tasks).filter_map(|t| t.live.pending.as_mut()).find(|p| p.draft == *draft)
    }

    /// A task with nothing to show yet (being made, its host connecting) in
    /// view: the one before out of it, the keyboard with its draft.
    pub(super) fn show_pending(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.active_group = None;
        if self.active.as_deref() != Some(path) {
            if let Some(old) = self.active_view() {
                old.update(cx, |t, cx| {
                    t.autosave_all(cx);
                    t.set_visible(false, window, cx)
                });
            }
            let seen = window.is_window_active();
            if let Some(old) = self.active.clone().and_then(|a| self.entry_mut(&a)) {
                old.live.left_view = Some(Instant::now());
                if seen {
                    old.seen_at = state::now();
                }
            }
        }
        self.active = Some(path.to_path_buf());
        if let Some(p) = self.entry_mut(path).and_then(|e| e.live.pending.as_mut()) {
            p.watched = true;
            let draft = p.draft.clone();
            draft.read(cx).focus_handle(cx).focus(window, cx);
            // Again once a dialog that asked for it has closed and given the keyboard back.
            window.defer(cx, move |window, cx| draft.read(cx).focus_handle(cx).focus(window, cx));
        } else {
            // Nothing to type into: the keyboard is not left with the task before.
            window.blur(cx);
        }
        cx.notify();
    }

    /// The task at `path` is made: in view if it still is the one looked at
    /// (its agent then has the keyboard), else started out of sight and, if it
    /// was asked for, told of. `prompt` and what was typed meanwhile go to its
    /// agent as one, with `files`. True when it came into view.
    pub(super) fn made(&mut self, path: &Path, prompt: Option<(String, bool)>, files: crate::attach::Attached, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(entry) = self.entry_mut(path) {
            entry.live.busy = None;
        }
        // Typed in a moment ago: not taken from under the keys. Its agent starts meanwhile, out of sight.
        let typing = self.active.as_deref() == Some(path)
            && self.entry(path).and_then(|e| e.live.pending.as_ref()).is_some_and(|p| p.typed_at.is_some_and(|at| at.elapsed() < TYPING_PAUSE));
        if typing {
            self.load(path, window, cx);
            if let Some(p) = self.entry_mut(path).and_then(|e| e.live.pending.as_mut()) {
                p.ready = Some((prompt, files));
                p.stage.set("Ready: here once you pause typing, or at Enter");
            }
            cx.notify();
            return true;
        }
        self.finish_made(path, prompt, files, window, cx)
    }

    /// `made`, its view now in front if it is looked at.
    pub(super) fn finish_made(&mut self, path: &Path, prompt: Option<(String, bool)>, files: crate::attach::Attached, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let pending = self.entry_mut(path).and_then(|e| e.live.pending.take());
        let shown = self.active.as_deref() == Some(path);
        if shown {
            self.switch(path, window, cx);
        } else {
            self.load(path, window, cx);
        }
        let draft = pending.as_ref().map(|p| (p.draft.read(cx).value().trim().to_string(), p.send)).filter(|(text, _)| !text.is_empty());
        let draft_kept = draft.clone();
        let given = match (prompt, draft) {
            (Some((prompt, send)), Some((draft, sent))) => Some((format!("{prompt}\n\n{draft}"), send || sent)),
            (Some(one), None) | (None, Some(one)) => Some(one),
            (None, None) => None,
        };
        let view = self.view_of(path);
        let agent = view.as_ref().is_some_and(|v| v.read(cx).agent_of(crate::task::Who::Main).is_some_and(|a| a.launch.is_some()));
        // Its files go into its worktree, an agent there or not.
        if let (Some((text, send)), Some(view)) = (given, view) {
            view.update(cx, |t, cx| t.queue_prompt_with(text, files, send, window, cx));
        }
        if let (false, Some((draft, _))) = (agent, draft_kept) {
            // No agent to give it to: what was typed is not lost.
            cx.write_to_clipboard(ClipboardItem::new_string(draft));
            window.push_notification(Notification::warning("It has no agent of its own: what you typed for it is on the clipboard.").title("No agent in this task"), cx);
        }
        if !shown && pending.is_some_and(|p| p.watched) {
            self.tell_made(path, window, cx);
        }
        cx.notify();
        shown
    }

    /// Made while another task was looked at: said, with a way to it.
    fn tell_made(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let title = self.task_title(pi, ti, cx);
        let (this, at) = (cx.weak_entity(), path.to_path_buf());
        let note = Notification::info(format!("“{title}” is ready.")).title("Task made").action(move |_, _, cx| {
            let (this, at, me) = (this.clone(), at.clone(), cx.entity().downgrade());
            Button::new("made-open").xsmall().outline().label("Open").on_click(move |_, window, cx| {
                let _ = this.update(cx, |w, cx| w.switch(&at, window, cx));
                let _ = me.update(cx, |note, cx| note.dismiss(window, cx));
            })
        });
        window.push_notification(note, cx);
    }

    /// The task at `path` could not be made: out of the list and, if it was
    /// in view, back to the task before. What was typed for its agent, if
    /// anything.
    pub(super) fn unmade(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let draft = self.not_opened(path, window, cx);
        self.drop_unmade(path);
        draft
    }

    /// The task at `path` will not open after all (its host not reached):
    /// if it was in view, back to the task before. What was typed for its
    /// agent, if anything.
    pub(super) fn not_opened(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let pending = self.entry_mut(path).and_then(|e| e.live.pending.take());
        let draft = pending.as_ref().map(|p| p.draft.read(cx).value().trim().to_string()).filter(|t| !t.is_empty());
        if self.active.as_deref() == Some(path) {
            self.active = None;
            match pending.and_then(|p| p.from).filter(|from| self.find(from).is_some()) {
                Some(from) => self.switch(&from, window, cx),
                None => window.blur(cx),
            }
        }
        cx.notify();
        draft
    }

    /// Ahead of a task likely made from the project soon (a question's
    /// answer read): origin asked, its base fetched, in the background.
    pub(super) fn ready_origin(&self, pi: usize, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get(pi).filter(|p| !p.chats) else { return };
        let (repo, base) = (p.path.clone(), p.values().base.clone());
        cx.background_spawn(async move {
            if crate::hostfs::reachable(&repo) {
                git::ready_origin(&repo, &base);
            }
        })
        .detach();
    }

    /// The task in view moved from where it showed while it was made.
    pub(super) fn made_at(&mut self, placeholder: &Path, path: &Path) {
        if self.active.as_deref() == Some(placeholder) {
            self.active = Some(path.to_path_buf());
        }
    }

    /// A task with nothing to show yet, in view: what is being done, for how
    /// long, and the draft for its agent.
    pub(crate) fn render_pending(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.entry(self.active.as_deref()?)?;
        // Made already, its view waits for a pause in typing.
        let busy = match (&entry.live.pending, &entry.live.view, &entry.live.busy) {
            (Some(_), _, busy) => busy.clone().unwrap_or_default(),
            (None, None, Some(busy)) => busy.clone(),
            _ => return None,
        };
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let stage = entry.live.pending.as_ref().map(|p| p.stage.get()).filter(|s| !s.is_empty()).unwrap_or(busy);
        let took = entry.live.pending.as_ref().map(|p| p.since.elapsed().as_secs()).filter(|&s| s > 0);
        let line = match took {
            Some(s) => format!("{stage} · {s} s"),
            None => stage.to_string(),
        };
        Some(
            v_flex()
                .id("pending-task")
                .test_support()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().text_lg().child(entry.title.clone()))
                .when(!entry.branch.is_empty(), |s| s.child(div().text_sm().text_color(muted).child(entry.branch.clone())))
                .child(div().text_sm().text_color(muted).child(line))
                .children(entry.live.pending.as_ref().map(|p| {
                    v_flex()
                        .w(px(560.))
                        .mt_4()
                        .gap_1()
                        .child(div().border_1().border_color(border).rounded_md().child(Textarea::new(&p.draft)))
                        .child(div().text_xs().text_color(muted).child(if p.sends {
                            "Sent with what its agent is told first, once it is up."
                        } else if p.send {
                            "Sent to its agent once it is up."
                        } else {
                            "Left in its agent's input once it is up; Enter sends it, Shift+Enter is a new line."
                        }))
                }))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
impl Workspace {
    /// `text` in the draft of the task being made at `path`, as typed now (`typing`) or a while ago.
    pub(crate) fn type_in_pending(&mut self, path: &Path, text: &str, typing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.entry_mut(path).and_then(|e| e.live.pending.as_mut()) else { return };
        p.typed_at = typing.then(Instant::now);
        let draft = p.draft.clone();
        draft.update(cx, |d, cx| d.set_value(text.to_string(), window, cx));
        if let Some(p) = self.entry_mut(path).and_then(|e| e.live.pending.as_mut()) {
            p.typed_at = typing.then(Instant::now);
        }
    }

    /// Whether the draft of the task being made at `path` has the keyboard.
    pub(crate) fn pending_has_keys(&self, path: &Path, window: &Window, cx: &App) -> bool {
        self.entry(path).and_then(|e| e.live.pending.as_ref()).is_some_and(|p| p.draft.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Made, waiting for a pause in typing to come into view.
    pub(crate) fn pending_ready(&self, path: &Path) -> bool {
        self.entry(path).and_then(|e| e.live.pending.as_ref()).is_some_and(|p| p.ready.is_some())
    }
}

#[cfg(all(test, unix))]
#[path = "pending/tests.rs"]
mod tests;

/// An error told with what was typed for the agent of a task that could not
/// be made: put on the clipboard, not lost.
pub(super) fn with_draft(e: impl Into<String>, draft: Option<String>, cx: &mut App) -> String {
    let e = e.into();
    match draft {
        Some(draft) => {
            cx.write_to_clipboard(ClipboardItem::new_string(draft));
            format!("{e}\n\nWhat you typed for its agent is on the clipboard.")
        }
        None => e,
    }
}
