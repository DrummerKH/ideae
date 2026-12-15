//! A note of the user's own on a task, a question or an archived task (who
//! asked, a letter, tags such as #support): written in a dialog, shown in
//! their rows and tooltips, archived and restored with the task. What a
//! search finds a task or a question by, field by field (crate::found).

use gpui_kit::component::{
    ActiveTheme as _,
    input::{Textarea, TextareaState},
};

use super::*;

/// The first line of a note with text, to show in a row.
pub(crate) fn first_line(memo: &str) -> Option<&str> {
    memo.lines().map(str::trim).find(|l| !l.is_empty())
}

/// Asks for a note, `current` in it; `save` is given what is written,
/// empty for none.
pub(crate) fn memo_dialog(title: String, current: String, window: &mut Window, cx: &mut App, save: impl Fn(String, &mut Window, &mut App) + 'static) {
    let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 14).placeholder("Who asked, a letter, what was decided, #tags"));
    text.update(cx, |t, cx| t.set_value(current, window, cx));
    let save = Rc::new(save);
    let focused = Rc::new(std::cell::Cell::new(false));
    window.open_dialog(cx, move |dialog, _, _| {
        let (text, save, focused) = (text.clone(), save.clone(), focused.clone());
        let apply = {
            let text = text.clone();
            move |window: &mut Window, cx: &mut App| {
                let memo = text.read(cx).value().trim().to_string();
                window.close_dialog(cx);
                save(memo, window, cx);
            }
        };
        dialog
            .title(title.clone())
            .w(px(560.))
            .content(move |content, window, cx| {
                if !focused.replace(true) {
                    let text = text.clone();
                    window.defer(cx, move |window, cx| text.read(cx).focus_handle(cx).focus(window, cx));
                }
                let muted = cx.theme().muted_foreground;
                content.child(
                    v_flex()
                        .gap_2()
                        .child(div().id("memo-text").test_support().child(Textarea::new(&text)))
                        .child(div().text_xs().text_color(muted).child("Shown with it in the sidebar and among the archived tasks; their searches find it by any word of it.")),
                )
            })
            .footer(h_flex().justify_end().child(Button::new("memo-save").primary().label("Save").on_click(move |_, window, cx| apply(window, cx))))
    });
}

impl Workspace {
    /// A note on a task, its variants' too: they are one task.
    pub fn task_memo_dialog(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let current = self.projects[pi].tasks[ti].memo.clone();
        let title = format!("Note on \"{}\"", self.task_title(pi, ti, cx));
        let (this, path) = (cx.weak_entity(), path.to_path_buf());
        memo_dialog(title, current, window, cx, move |memo, _, cx| {
            let _ = this.update(cx, |this, cx| this.set_task_memo(&path, memo, cx));
        });
    }

    pub fn set_task_memo(&mut self, path: &Path, memo: String, cx: &mut Context<Self>) {
        let group = self.entry_mut(path).map(|e| e.group.clone()).unwrap_or_default();
        for entry in self.projects.iter_mut().flat_map(|p| &mut p.tasks) {
            if entry.path == path || (!group.is_empty() && entry.group == group) {
                entry.memo = memo.clone();
            }
        }
        self.save_later(cx);
        cx.notify();
    }

    pub fn question_memo_dialog(&mut self, path: &Path, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(q) = self.entry_mut(path).and_then(|e| e.questions.iter().find(|q| q.id == n)) else { return };
        let (title, current) = (format!("Note on \"{}\"", q.title), q.memo.clone());
        let (this, path) = (cx.weak_entity(), path.to_path_buf());
        memo_dialog(title, current, window, cx, move |memo, _, cx| {
            let _ = this.update(cx, |this, cx| this.set_question_memo(&path, n, memo, cx));
        });
    }

    pub fn set_question_memo(&mut self, path: &Path, n: u32, memo: String, cx: &mut Context<Self>) {
        let Some(q) = self.entry_mut(path).and_then(|e| e.questions.iter_mut().find(|q| q.id == n)) else { return };
        q.memo = memo;
        self.save_later(cx);
        cx.notify();
    }

    /// What a search finds a task by.
    pub(crate) fn task_fields(&self, pi: usize, ti: usize, cx: &App) -> crate::found::Fields {
        let t = &self.projects[pi].tasks[ti];
        let mut f = crate::found::Fields::new();
        f.add("title", self.task_title(pi, ti, cx)).add("note", &*t.memo).add("branch", &*t.branch);
        for l in &t.links {
            let what = if l.is_ticket() { "ticket" } else { "link" };
            f.add(what, [&l.key, &l.title, &l.url].into_iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" "));
        }
        if let Some(pr) = &t.live.pr {
            f.add("PR", format!("PR #{} {}", pr.number, pr.url));
        }
        f.add("prompt", &*t.prompt);
        f
    }
}

/// What a search finds a question by.
pub(crate) fn question_fields(q: &state::QuestionState) -> crate::found::Fields {
    crate::found::Fields::new()
        .with("title", &*q.title)
        .with("note lead", first_line(&q.memo).unwrap_or_default())
        .with("note", &*q.memo)
        .with("asked", &*q.prompt)
        .with("answer", &*q.answer)
}
