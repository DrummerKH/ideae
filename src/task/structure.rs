//! The Structure panel: the outline of the file in view, sorted or not, the item at its cursor followed.

use super::*;

impl TaskView {
    pub(super) fn structure_target(&self) -> Option<(usize, Entity<FileView>)> {
        let id = self.structure_panel.structure_file?;
        self.tabs.iter().find_map(|t| match &t.kind {
            TabKind::File(f) if t.id == id => Some((id, f.clone())),
            _ => None,
        })
    }

    pub(super) fn structure_cursor(&self, cx: &App) -> u32 {
        self.structure_target().map_or(0, |(_, f)| f.read(cx).cursor_line)
    }

    /// The outline of the Structure file, parsed again only after edits;
    /// none until `refresh_structure` has made it (a long file takes tens of
    /// milliseconds).
    pub(super) fn structure_items(&self, _: &App) -> Rc<Vec<crate::finder::OutlineItem>> {
        let Some(id) = self.structure_panel.structure_file else { return Rc::default() };
        // While you type, the outline of a moment ago: `refresh_structure`
        // brings the new one once the typing pauses.
        let all: Rc<Vec<crate::finder::OutlineItem>> = self.structure_panel.structure.borrow().as_ref().filter(|(i, _, _)| *i == id).map(|(_, _, items)| items.clone()).unwrap_or_default();
        let (public, fields, sorted) = crate::state::with_settings(|s| (s.structure_public, !s.structure_no_fields, s.structure_sorted));
        if !public && fields && !sorted {
            return all;
        }
        // What the panel's buttons leave out, with all that is declared in it, and the order asked: made once for an outline, not with every frame.
        let made_of = (Rc::as_ptr(&all) as usize, public, fields, sorted);
        if let Some((_, shown)) = self.structure_panel.structure_shown.borrow().as_ref().filter(|(of, _)| *of == made_of) {
            return shown.clone();
        }
        let mut shown = Vec::new();
        let mut under: Option<usize> = None;
        for item in all.iter() {
            if under.is_some_and(|depth| item.depth > depth) {
                continue;
            }
            let field = crate::finder::kind_mark(&item.kind).0 == "v";
            under = ((public && item.private) || (!fields && field)).then_some(item.depth);
            if under.is_none() {
                shown.push(item.clone());
            }
        }
        if sorted {
            shown = sorted_by_name(shown);
        }
        let shown = Rc::new(shown);
        *self.structure_panel.structure_shown.borrow_mut() = Some((made_of, shown.clone()));
        shown
    }

    /// Whether the outline is that of the Structure file, if of an older text.
    pub(super) fn structure_ready(&self) -> bool {
        self.structure_panel.structure_file.is_some_and(|id| self.structure_panel.structure.borrow().as_ref().is_some_and(|(i, _, _)| *i == id))
    }

    /// Parses the Structure panel's file again, off the UI thread, when its
    /// text is not the one the outline was made from.
    fn refresh_structure(&self, cx: &mut Context<Self>) {
        let Some((id, file)) = self.structure_target() else { return };
        let (path, version) = {
            let f = file.read(cx);
            (f.path.clone(), f.edit_version)
        };
        let current = Some((id, version));
        if self.structure_panel.structure.borrow().as_ref().map(|(i, v, _)| (*i, *v)) == current || self.structure_panel.structure_job.borrow().0 == current {
            return;
        }
        // Another file's is made at once; the same file's once typing pauses.
        let typing = self.structure_ready();
        let job = cx.spawn(async move |this, cx| {
            if typing {
                cx.background_executor().timer(Duration::from_millis(200)).await;
            }
            let (version, text) = file.read_with(cx, |f, cx| (f.edit_version, f.editor.read(cx).text().to_string()));
            let items = cx.background_spawn(async move { outline(&path, &text) }).await;
            let _ = this.update(cx, |this, cx| {
                *this.structure_panel.structure.borrow_mut() = Some((id, version, Rc::new(items)));
                if this.structure_panel.structure_file == Some(id) && std::mem::take(&mut this.structure_panel.structure_select) && this.keyed == RightPane::Structure {
                    // In the outline as it is shown: some of it may be left out, or in another order.
                    this.side_selected = at_cursor(&this.structure_items(cx), this.structure_cursor(cx)).unwrap_or(0);
                }
                cx.notify();
            });
        });
        *self.structure_panel.structure_job.borrow_mut() = (current, job);
    }

    /// An agent's tab in view where no file is: its own if focused, else
    /// one beside, as `file_in_view` finds a file.
    pub(super) fn agent_in_view(&self) -> Option<usize> {
        if self.structure_panel.structure_file.is_some() {
            return None;
        }
        let agent = |id: usize| self.ix_of(id).filter(|&ix| self.tabs[ix].agent.is_some());
        let focused = self.shown_in(self.current).and_then(agent);
        focused.or_else(|| Pane::ALL.into_iter().filter(|&pane| pane != self.current).find_map(|pane| self.shown_in(pane).and_then(agent)))
    }

    /// The chat of the agent's tab in view: Structure lists your prompts in it.
    pub(super) fn chat_in_view(&self) -> Option<(usize, Entity<ChatView>)> {
        let ix = self.agent_in_view()?;
        match &self.tabs[ix].kind {
            TabKind::Chat(chat) => Some((ix, chat.clone())),
            _ => None,
        }
    }

    /// Your prompts of the chat in view, to go to.
    pub(super) fn structure_prompts(&self, cx: &App) -> Rc<Vec<(usize, SharedString)>> {
        self.chat_in_view().map(|(_, chat)| chat.read(cx).prompts()).unwrap_or_default()
    }

    /// The chat in view brought to the front, at prompt `n` of its list.
    pub(super) fn go_to_prompt(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, chat)) = self.chat_in_view() else { return };
        let Some(&(entry, _)) = chat.read(cx).prompts().get(n) else { return };
        self.activate(tab, window, cx);
        chat.update(cx, |chat, cx| chat.show_entry(entry, cx));
        cx.notify();
    }

    /// Over an agent's tab: a chat's prompts to go to, else its plan.
    fn render_agent_structure(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.agent_in_view()?;
        let Some((_, chat)) = self.chat_in_view() else {
            return Some(div().relative().flex_1().min_h_0().child(self.render_plan_panel(&self.structure_panel.plan_scroll, cx)).child(gpui_kit::component::scroll::Scrollbar::vertical(&self.structure_panel.plan_scroll)).into_any_element());
        };
        let (prompts, current) = {
            let chat = chat.read(cx);
            (chat.prompts(), chat.prompt_in_view())
        };
        if prompts.is_empty() {
            return Some(div().p_3().text_sm().text_color(cx.theme().muted_foreground).child("Your prompts in this chat, to go to").into_any_element());
        }
        let keyboard = self.side_has_focus.get();
        Some(
            div()
                .id("prompts")
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list(
                        "prompt-rows",
                        prompts.len(),
                        cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|ix| {
                                    let text = prompts[ix].1.clone();
                                    div()
                                        .id(("prompt", ix))
                                        .test_support()
                                        .w_full()
                                        .px_3()
                                        .py_0p5()
                                        .text_sm()
                                        .truncate()
                                        .cursor_pointer()
                                        .when(Some(ix) == current, |d| d.bg(cx.theme().accent))
                                        .when(keyboard && ix == this.side_selected, |d| d.border_l_2().border_color(cx.theme().primary))
                                        .hover(|d| d.bg(cx.theme().accent))
                                        .child(text.clone())
                                        .on_click(cx.listener(move |this, _, window, cx| this.go_to_prompt(ix, window, cx)))
                                        .context_menu(move |menu, _, _| menu.item(crate::copying::item("Copy", text.to_string())))
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .size_full()
                    .track_scroll(&self.structure_panel.prompts_scroll),
                )
                .child(gpui_kit::component::scroll::Scrollbar::vertical(&self.structure_panel.prompts_scroll))
                .into_any_element(),
        )
    }

    pub(super) fn render_structure(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(agent) = self.render_agent_structure(cx) {
            return agent;
        }
        let file = self.structure_panel.structure_file.and_then(|id| {
            self.tabs.iter().find_map(|t| match &t.kind {
                TabKind::File(f) if t.id == id => Some((id, f.clone())),
                _ => None,
            })
        });
        let Some((id, file)) = file else {
            return div()
                .p_3()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Open a file to see its structure")
                .into_any_element();
        };
        let (path, cursor) = {
            let f = file.read(cx);
            (f.path.clone(), f.cursor_line)
        };
        self.refresh_structure(cx);
        let items = self.structure_items(cx);
        let keyboard = self.side_has_focus.get();
        // The innermost declaration the cursor is in: the last one starting at or above it.
        let current = at_cursor(&items, cursor);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        v_flex()
            .id("structure")
            .flex_1()
            .min_h_0()
            .child(div().px_3().py_1().text_xs().text_color(cx.theme().muted_foreground).child(name))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // Only the declarations in view are laid out: a file can have thousands.
                    .child(
                        uniform_list(
                            "declarations",
                            items.len(),
                            cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|ix| {
                                        let item = &items[ix];
                                        let (file, line) = (file.clone(), item.line);
                                        // "function open" read slowly down a list: a colored
                                        // letter for the kind, the word in the tooltip.
                                        let name = item.name.as_str();
                                        let (mark, color) = crate::finder::kind_mark(&item.kind);
                                        let color = crate::theme::readable(color, cx);
                                        let kind = SharedString::from(item.kind.clone());
                                        div()
                                            .id(("decl", ix))
                                            .w_full()
                                            .pl(px(12. + 14. * item.depth as f32))
                                            .pr_2()
                                            .py_0p5()
                                            .text_sm()
                                            .truncate()
                                            .cursor_pointer()
                                            .when(Some(ix) == current, |d| d.bg(cx.theme().accent))
                                            .when(keyboard && ix == this.side_selected, |d| d.border_l_2().border_color(cx.theme().primary))
                                            .hover(|d| d.bg(cx.theme().accent))
                                            .when(!kind.is_empty(), |d| {
                                                let kind = kind.clone();
                                                d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(kind.clone()).build(window, cx))
                                            })
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .min_w_0()
                                                    .child(div().w(px(12.)).flex_none().text_xs().font_semibold().text_color(color).child(mark))
                                                    .child(div().min_w_0().truncate().child(name.to_string())),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(ix) = this.tabs.iter().position(|t| t.id == id) {
                                                    this.activate(ix, window, cx);
                                                }
                                                file.update(cx, |f, cx| f.go_to_line(line, 0, window, cx));
                                            }))
                                            .context_menu({
                                                let name = name.to_string();
                                                move |menu, _, _| menu.item(crate::copying::item("Copy name", name.clone()))
                                            })
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.structure_panel.structure_scroll),
                    )
                    .child(gpui_kit::component::scroll::Scrollbar::vertical(&self.structure_panel.structure_scroll)),
            )
            .into_any_element()
    }
}

/// The declaration the cursor is in: the last to begin at or above its
/// line, whatever order the outline is shown in.
pub(super) fn at_cursor(items: &[crate::finder::OutlineItem], cursor: u32) -> Option<usize> {
    items.iter().enumerate().filter(|(_, item)| item.line <= cursor).max_by_key(|(_, item)| item.line).map(|(ix, _)| ix)
}

/// An outline with what is declared side by side in the order of the
/// names, each still followed by what is declared in it.
pub(super) fn sorted_by_name(items: Vec<crate::finder::OutlineItem>) -> Vec<crate::finder::OutlineItem> {
    fn sort(items: &[crate::finder::OutlineItem], out: &mut Vec<crate::finder::OutlineItem>) {
        let Some(depth) = items.iter().map(|item| item.depth).min() else { return };
        // Each of this depth with all that follows it deeper.
        let starts: Vec<usize> = (0..items.len()).filter(|&ix| items[ix].depth == depth).collect();
        let mut groups: Vec<&[crate::finder::OutlineItem]> = starts.iter().enumerate().map(|(n, &at)| &items[at..starts.get(n + 1).copied().unwrap_or(items.len())]).collect();
        let name = |item: &crate::finder::OutlineItem| item.name.to_lowercase();
        groups.sort_by_cached_key(|group| name(&group[0]));
        // What comes before the first of this depth is deeper and has no one above it: it stays first.
        sort_rest(&items[..starts.first().copied().unwrap_or(0)], out);
        for group in groups {
            out.push(group[0].clone());
            sort(&group[1..], out);
        }
    }
    fn sort_rest(items: &[crate::finder::OutlineItem], out: &mut Vec<crate::finder::OutlineItem>) {
        out.extend(items.iter().cloned());
    }
    let mut out = Vec::with_capacity(items.len());
    sort(&items, &mut out);
    out
}

/// What the panel shows and of which file, read in the background.
pub(super) struct Panel {
    /// The file the Structure panel shows (tab id), and its outline cached by
    /// (tab id, edit version).
    pub(super) structure_file: Option<usize>,
    pub(super) structure_scroll: UniformListScrollHandle,
    pub(super) structure: std::cell::RefCell<Option<(usize, u64, Rc<Vec<crate::finder::OutlineItem>>)>>,
    /// The outline as the Structure panel shows it, some of it left out or
    /// in another order, by what it was made of.
    pub(super) structure_shown: std::cell::RefCell<Option<((usize, bool, bool, bool), Rc<Vec<crate::finder::OutlineItem>>)>>,
    /// The outline being made, by what it is of.
    pub(super) structure_job: std::cell::RefCell<(Option<(usize, u64)>, Task<()>)>,
    /// The panel opened before its file's outline was made: the cursor's
    /// declaration is selected when it comes.
    pub(super) structure_select: bool,
    /// The plan where an agent's tab is in view, scrolled apart from the Plan panel's.
    pub(super) plan_scroll: ScrollHandle,
    pub(super) prompts_scroll: UniformListScrollHandle,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            structure_file: Default::default(),
            structure_scroll: UniformListScrollHandle::new(),
            structure: Default::default(),
            structure_shown: Default::default(),
            structure_job: std::cell::RefCell::new((None, Task::ready(()))),
            structure_select: Default::default(),
            plan_scroll: ScrollHandle::new(),
            prompts_scroll: UniformListScrollHandle::new(),
        }
    }
}

#[cfg(test)]
#[path = "structure/tests.rs"]
mod structure_tests;
