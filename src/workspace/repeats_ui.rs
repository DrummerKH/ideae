//! A prompt you sent to a task's agent, heard by its hook or its chat, or
//! one being written in a chat: what you wrote again across the project's
//! tasks is offered over the agent's tab to keep (task/repeats.rs). A task's
//! variants and its questions are one task. What ideae put in its input (a
//! new task's prompt, a ticket's, a review asked) is not counted, nor what
//! a rules file, a snippet or a skill holds already.

use std::path::Path;

use gpui_kit::*;

use super::Workspace;
use crate::layers::{Layer, Snippet};
use crate::task::Who;

impl Workspace {
    /// The key a prompt's task is counted by: its variants' group, so that
    /// the tries at one task are one, else the task.
    fn prompt_key(&self, pi: usize, ti: usize) -> String {
        let t = &self.projects[pi].tasks[ti];
        if t.group.is_empty() { t.path.display().to_string() } else { format!("group:{}", t.group) }
    }

    /// `text` sent to `who` of the task at `task` (`draft`: still being
    /// written in its chat): its own part looked for in the project's
    /// earlier prompts, off the UI thread.
    pub(super) fn prompt_sent(&mut self, task: &Path, who: Who, text: &str, draft: bool, cx: &mut Context<Self>) {
        if !crate::state::with_settings(|s| s.offer_rules) {
            return;
        }
        let Some((pi, ti)) = self.find(task) else { return };
        let Some(view) = self.projects[pi].tasks[ti].view.clone() else { return };
        let own = if draft { view.read(cx).own_part_of_draft(text) } else { view.update(cx, |t, _| t.own_part(text)) };
        let Some(own) = own.filter(|o| crate::prompts::words(o).is_some()) else {
            if draft {
                view.update(cx, |t, cx| t.offer_draft(who, None, cx));
            }
            return;
        };
        let p = &self.projects[pi];
        let project = p.path.display().to_string();
        let key = self.prompt_key(pi, ti);
        let space = self.space_name(p.space.as_deref());
        // What is kept already: the snippets that apply here, the skills it may read.
        let snippets: Vec<String> = p.resolved.prompts.iter().map(|(s, _)| s.text.clone()).collect();
        let skill_dirs = view.read(cx).skill_dirs();
        let root = task.to_path_buf();
        // Once a run, the project's prompts of before are given first: said before this one.
        let before = if crate::session_files::backfill_due(&self.projects[pi].path) { self.sessions_wanted(pi) } else { None };
        cx.spawn(async move |_, cx| {
            let (store_key, words) = (project.clone(), own.clone());
            let found = cx
                .background_spawn(async move {
                    if let Some(before) = before {
                        crate::session_files::backfill_once(&before, None);
                    }
                    let mut known: Vec<String> = ["CLAUDE.md", "AGENTS.md"].iter().filter_map(|f| crate::hostfs::read_to_string(&root.join(f)).ok()).collect();
                    known.extend(snippets);
                    known.extend(crate::task::read_skills(&skill_dirs));
                    let store = crate::prompts::Store::here();
                    let today = crate::prompts::today();
                    if draft { store.would_offer(&store_key, &key, &words, today, &known) } else { store.heard(&store_key, &key, &words, today, &known) }
                })
                .await;
            let offer = found.map(|repeat| crate::task::Offer { kind: crate::prompts::kind_of(&own), text: own, tasks: repeat.tasks, since: repeat.since, project, who, draft, space });
            let _ = view.update(cx, |t, cx| match offer {
                Some(offer) => t.offer_rule(offer, cx),
                None => t.offer_draft(who, None, cx),
            });
        })
        .detach();
    }

    /// A snippet into the input of the agent of the task at `task`, for you
    /// to finish and send: its `$1`…`$n` asked first, each one left empty
    /// left to fill there.
    pub fn insert_snippet(&mut self, task: &Path, text: String, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::{
            ActiveTheme as _, Sizable as _, WindowExt as _,
            button::{Button, ButtonVariants as _},
            h_flex,
            input::{Input, InputState},
            v_flex,
        };
        let Some(view) = self.find(task).and_then(|(pi, ti)| self.projects[pi].tasks[ti].view.clone()) else { return };
        let holes = crate::prompts::placeholders(&text);
        if holes.is_empty() {
            return view.update(cx, |t, cx| t.paste_to_agent(text, window, cx));
        }
        let inputs: Vec<(u32, Entity<InputState>)> = holes.iter().map(|&n| (n, cx.new(|cx| InputState::new(window, cx).placeholder(format!("${n}: empty is left to fill"))))).collect();
        let focused = std::rc::Rc::new(std::cell::Cell::new(false));
        window.open_dialog(cx, move |dialog, _, _| {
            let (inputs, view, text, focused) = (inputs.clone(), view.clone(), text.clone(), focused.clone());
            let insert = {
                let (inputs, view, text) = (inputs.clone(), view.clone(), text.clone());
                move |all_left: bool, window: &mut Window, cx: &mut App| {
                    let values: Vec<(u32, String)> = if all_left { Vec::new() } else { inputs.iter().map(|(n, i)| (*n, i.read(cx).value().to_string())).collect() };
                    window.close_dialog(cx);
                    let filled = crate::prompts::fill(&text, &values);
                    view.update(cx, |t, cx| t.paste_to_agent(filled, window, cx));
                }
            };
            let insert = std::rc::Rc::new(insert);
            let (on_ok, on_insert, on_leave) = (insert.clone(), insert.clone(), insert);
            dialog
                .title("Insert snippet")
                .w(px(560.))
                .on_ok(move |_, window, cx| {
                    on_ok(false, window, cx);
                    false
                })
                .content(move |content, window, cx| {
                    if !focused.replace(true)
                        && let Some((_, first)) = inputs.first()
                    {
                        let first = first.clone();
                        window.defer(cx, move |window, cx| first.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    let muted = cx.theme().muted_foreground;
                    let mut form = v_flex().gap_2().child(div().id("snippet-text").test_support().text_xs().text_color(muted).child(text.clone()));
                    for (n, input) in &inputs {
                        form = form.child(h_flex().gap_3().child(div().w(px(40.)).flex_none().text_sm().child(format!("${n}"))).child(div().id(SharedString::from(format!("snippet-hole-{n}"))).test_support().flex_1().child(Input::new(input))));
                    }
                    content.child(form)
                })
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("snippet-leave").ghost().label("Leave them to fill").on_click(move |_, window, cx| on_leave(true, window, cx)))
                        .child(Button::new("snippet-insert").primary().small().label("Insert").on_click(move |_, window, cx| on_insert(false, window, cx))),
                )
        });
    }

    /// A snippet kept from a task at `task`: into Settings, its project's
    /// space or the project's own layer, an id another snippet there has
    /// for other words made new.
    pub(super) fn keep_snippet(&mut self, task: &Path, layer: Layer, mut snippet: Snippet, cx: &mut Context<Self>) {
        let Some((pi, _)) = self.find(task) else { return };
        let unique = |list: &[Snippet], snippet: &mut Snippet| {
            if list.iter().any(|s| s.id == snippet.id && s.text != snippet.text) {
                let taken: Vec<&str> = list.iter().map(|s| s.id.as_str()).collect();
                snippet.id = crate::layers::new_snippet_id(&snippet.id, &taken);
            }
        };
        match layer {
            Layer::Global => {
                let mut settings = crate::state::settings();
                unique(&settings.prompts, &mut snippet);
                crate::layers::put_snippet(&mut settings.prompts, snippet);
                self.apply_settings(settings, cx);
            }
            Layer::Space => {
                let Some(space) = self.projects[pi].space.clone().and_then(|id| self.spaces.iter_mut().find(|s| s.id == id)) else { return };
                unique(&space.settings.prompts, &mut snippet);
                crate::layers::put_snippet(&mut space.settings.prompts, snippet);
                self.resolve_projects(cx);
                self.save_later(cx);
            }
            _ => {
                let mut own = self.projects[pi].settings.clone();
                unique(&own.prompts, &mut snippet);
                crate::layers::put_snippet(&mut own.prompts, snippet);
                self.set_project_settings(pi, own, cx);
            }
        }
    }
}
