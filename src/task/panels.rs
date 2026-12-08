use super::*;
use gpui_kit::component::menu::PopupMenuItem;

/// Air: a card over the task's content (the branch's, a pane's): a little lighter than the ground, framed as the
/// sidebar's blocks are.
pub(super) fn pane_card(cx: &App) -> Div {
    v_flex().bg(crate::theme::air_head(cx)).border_1().border_color(crate::theme::air_frame(cx)).rounded(px(5.))
}

/// Air: a path in a tab's head, from the task's folder: its folders quieter than its name.
pub(super) fn path_words(path: &std::path::Path, root: &std::path::Path, cx: &App) -> Div {
    let within = path.strip_prefix(root).unwrap_or(path);
    let name = within.file_name().unwrap_or_default().to_string_lossy().to_string();
    let folders = within.parent().filter(|dir| !dir.as_os_str().is_empty()).map(|dir| format!("{}/", dir.display()));
    h_flex()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_sm()
        .children(folders.map(|dir| div().flex_shrink_1().min_w_0().truncate().text_color(cx.theme().muted_foreground).child(crate::copying::text("head-folders", dir))))
        .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(crate::copying::text("head-name", name)))
}

/// Air: a card's lower tier, the head of the tab in front, parted from the tabs by the frame's line.
pub(super) fn head_tier(cx: &App) -> Div {
    div().min_h(px(35.)).flex().items_center().border_t_1().border_color(crate::theme::air_frame(cx))
}

impl TaskView {
    pub(super) fn render_tabs(&self, pane: Pane, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.shown_in(pane);
        let look = crate::style::look();
        let mut in_pane = self.in_pane(pane);
        // Air: the left pane's row (the one in focus mode's) has the task's own first, the agent, Changes and History,
        // wherever they are shown, apart from what is open (files, terminals, pages), which comes after a line as it
        // was put, and scrolls. Another pane has only what was moved to it, one of the task's own a tab as the others.
        let holds_views = look.tab_heads && pane == self.views_pane();
        let mut views: Vec<usize> = Vec::new();
        if holds_views {
            views = (0..self.tabs.len()).filter(|&ix| view_rank(&self.tabs[ix]).is_some()).collect();
            views.sort_by_key(|&ix| view_rank(&self.tabs[ix]));
            in_pane.retain(|ix| !views.contains(ix));
        }
        let selected = in_pane.iter().position(|&ix| Some(self.tabs[ix].id) == shown).unwrap_or(0);
        // Where the keys go: the only pane, or the one worked in of several.
        let in_focus = self.current == pane || !self.tabs.iter().any(|t| t.pane != Pane::MAIN);
        let right = pane.right;
        // The tab in front to the right column, the one it opens when there is none.
        let to_right = shown.and_then(|id| self.ix_of(id)).and_then(|ix| {
            self.moves_of(ix).into_iter().find(|(_, to)| to.right && !to.below).map(|_| (ix, Pane { right: true, below: false }))
        });
        let map = in_pane.clone();
        let menu_tab = self.menu_tab.clone();
        // Air: the row is on the pane's card, under the branch's: the tabs its segments, the one in front lighter.
        let theme = cx.theme();
        // The toolbar's words; the tab in front of the ground of what it shows, a step into the card, and in the
        // pane the keys go to its line too, the sidebar's stripe laid under the words. Under the pointer, a step up.
        let (seg_text, seg_front, clear) = (theme.foreground, theme.background, theme.transparent);
        let seg_hover = crate::theme::air_hover(cx);
        let seg_line = theme.primary;
        let underline = move |front: bool| {
            (front && in_focus).then(|| div().absolute().left(px(10.)).right(px(10.)).bottom(px(2.)).h(px(2.)).rounded_full().bg(seg_line))
        };
        let group_ground = crate::theme::air_group(cx);
        // Air: buttons, as bright as what can be clicked.
        let icon_color = crate::theme::air_ink(cx);
        let icon = move |path: &'static str| svg().path(path).size(px(14.)).text_color(icon_color);
        let new_terminal = Button::new("new-terminal")
            .small()
            .ghost()
            .map(|button| match look.icons {
                true => button.child(icon("side-icons/square-terminal.svg")),
                false => button.label("+"),
            })
            .tooltip("New terminal here")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.current = pane;
                this.new_terminal(window, cx)
            }));
        let new_browser = {
            let this = cx.entity().downgrade();
            let root = self.root.clone();
            Button::new("new-browser")
                .small()
                .ghost()
                .child(svg().path("side-icons/globe.svg").size(px(14.)).text_color(if look.icons { crate::theme::air_ink(cx) } else { cx.theme().muted_foreground }))
                .tooltip("New browser tab here")
                .dropdown_menu(move |menu, _, _| {
                    let open = |user: bool| {
                        let this = this.clone();
                        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                            let _ = this.update(cx, |t, cx| {
                                t.current = pane;
                                if user { t.new_user_browser(window, cx) } else { t.new_browser(window, cx) }
                            });
                        }
                    };
                    let whose = crate::browser::user_mark(&root).name;
                    menu.item(PopupMenuItem::new("The task's browser: for its stands, driven by its agent too").on_click(open(false)))
                        .item(PopupMenuItem::new(format!("Your own browser ({whose}): your logins, out of agents' reach")).on_click(open(true)))
                })
        };
        // Air: the task's own, each a tab as the open ones, then a line of the frame's color: what is open after it.
        let frame = crate::theme::air_frame(cx);
        let context_on_tab = crate::state::with_settings(|s| s.context_on_tab);
        let task_block = (look.tab_heads && !views.is_empty()).then(|| {
            h_flex()
                .id("task-views")
                .flex_none()
                .h_full()
                // As far apart as from the card's edges above and below; twice that from the line.
                .gap(px(2.))
                .items_center()
                .children(views.iter().map(|&ix| {
                    let tab = &self.tabs[ix];
                    let (id, front, label) = (tab.id, shown == Some(tab.id), self.tab_label(tab));
                    let menu_tab = self.menu_tab.clone();
                    let content: AnyElement = if tab.agent == Some(Who::Main) {
                        let (root, who, fill) = (self.root.clone(), self.agent.session_ref(), self.context_fill);
                        let asleep = matches!(tab.kind, TabKind::Asleep);
                        h_flex()
                            .id("agent-usage")
                            .gap_1p5()
                            .when(asleep, |agent| agent.text_color(cx.theme().muted_foreground))
                            .child(label.clone())
                            .when(fill > 0. && context_on_tab, |agent| agent.child(crate::sidebar::context_dial(fill, px(12.), cx)))
                            .tooltip(move |_, cx| cx.new(|cx| crate::usage::UsageTooltip::new(root.clone(), who.clone(), cx)).into())
                            .into_any_element()
                    } else {
                        div().child(label.clone()).into_any_element()
                    };
                    let dragged = DraggedTab { tab_id: id, title: label };
                    let closes = closable(tab);
                    let group = SharedString::from(format!("view-tab-{id}"));
                    // As the other tabs': a cross over the segment's end under the pointer, keeping no room of its own.
                    let cross = closes.then(|| {
                        h_flex()
                            .absolute()
                            .top(px(2.))
                            .bottom(px(2.))
                            .right(px(0.))
                            .rounded_r(px(4.))
                            .pl_1()
                            .pr_0p5()
                            .bg(if front { seg_front } else { seg_hover })
                            .invisible()
                            .group_hover(group.clone(), |cross| cross.visible())
                            .child(Button::new(("close-view", id)).xsmall().ghost().label("×").on_click(crate::learn::clicked(
                                "close_tab",
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(ix) = this.ix_of(id) {
                                        this.close_tab_in(ix, pane, window, cx);
                                    }
                                }),
                            )))
                    });
                    div()
                        .id(("view-tab", id))
                        .group(group)
                        .relative()
                        .h(px(30.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .text_sm()
                        .text_color(seg_text)
                        .when(front, |segment| segment.bg(seg_front))
                        .when(!front, |segment| segment.bg(group_ground).hover(|s| s.bg(seg_hover)))
                        .child(content)
                        .children(underline(front))
                        .children(cross)
                        .on_mouse_down(MouseButton::Right, move |_, _, _| menu_tab.set(Some(id)))
                        .when(closes, |segment| {
                            segment.on_mouse_down(
                                MouseButton::Middle,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(ix) = this.ix_of(id) {
                                        this.close_tab_in(ix, pane, window, cx);
                                    }
                                }),
                            )
                        })
                        // Shown in another pane, it comes back.
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let Some(ix) = this.ix_of(id) else { return };
                            if this.tabs[ix].pane == pane {
                                this.activate(ix, window, cx);
                            } else {
                                this.move_to(ix, pane, window, cx);
                            }
                        }))
                        .on_drag(dragged, |dragged, _, _, cx| {
                            start_drag(Drag::Tab);
                            cx.new(|_| dragged.clone())
                        })
                }))
                .child(div().flex_none().w(px(1.)).h(px(16.)).ml(px(2.)).mr(px(4.)).bg(frame))
        });
        // Air: a new terminal or page from the row with the task's own; Classic's from each pane's.
        let (mut new_terminal, mut new_browser) = match look.tab_heads && !holds_views {
            true => (None, None),
            false => (Some(new_terminal), Some(new_browser)),
        };
        let bar = TabBar::new(["tabs-left", "tabs-left-below", "tabs-right", "tabs-right-below"][pane.ix()])
            // Its buttons 2 from the card's edges all round, as from its top and bottom; as high with no tab of its own as with some.
            .when(look.tab_heads, |bar| bar.underline().line(clear).px(px(2.)).h(px(34.)))
            // In Air the pane out of focus is told by its row's words, the card stays as it is.
            .when(look.tab_heads && !in_focus, |bar| bar.opacity(0.7))
            // Air: a new terminal or page comes after the last tab, where they open.
            .when(look.tab_heads, |bar| bar.last_empty_space(h_flex().gap(px(2.)).children(new_terminal.take()).children(new_browser.take())))
            // Air: the task's own before the open ones, standing while they scroll.
            .when_some(task_block, |bar, block| bar.prefix(block))
            // Air draws the one in front in its segment, not with the bar's sliding line.
            .when(!look.tab_heads, |bar| bar.selected_index(selected))
            .on_click(cx.listener(move |this, pos: &usize, window, cx| {
                let Some(&ix) = map.get(*pos) else { return };
                // The tab bar takes the clicks for itself, so a double click is
                // told apart here: the same tab again within 400 ms.
                let id = this.tabs[ix].id;
                let now = std::time::Instant::now();
                let double = this.last_tab_click.is_some_and(|(last, at)| last == id && now - at < Duration::from_millis(400));
                this.last_tab_click = Some((id, now));
                this.activate(ix, window, cx);
                if double {
                    this.last_tab_click = None;
                    // A preview tab double-clicked is kept, as in other editors.
                    if std::mem::take(&mut this.tabs[ix].preview) {
                        cx.notify();
                    } else {
                        this.toggle_zoom(pane, window, cx);
                    }
                }
            }))
            .suffix(
                h_flex()
                    .when(look.tab_heads, |row| row.gap(px(2.)))
                    .child(
                        Button::new("zoom")
                            .small()
                            .ghost()
                            .map(|button| match look.icons {
                                true => button.child(icon(if self.zoomed.is_some() { "side-icons/minimize-2.svg" } else { "side-icons/maximize-2.svg" })),
                                false => button.label(if self.zoomed.is_some() { "⤡" } else { "⤢" }),
                            })
                            .selected(self.zoomed.is_some())
                            .tooltip(match crate::keymap::label("focus_mode") {
                                keys if keys.is_empty() => "Focus mode: this pane over everything (double-click a tab)".to_string(),
                                keys => format!("Focus mode: this pane over everything ({keys}, or double-click a tab)"),
                            })
                            .on_click(crate::learn::clicked("focus_mode", cx.listener(move |this, _, window, cx| this.toggle_zoom(pane, window, cx)))),
                    )
                    .children(new_terminal)
                    .children(new_browser)
                    .when(!right && !pane.below, |bar| {
                        bar.child(
                            Button::new("split")
                                .small()
                                .ghost()
                                .map(|button| match look.icons {
                                    true => button.child(icon("side-icons/columns-2.svg")),
                                    false => button.label("◫"),
                                })
                                .disabled(to_right.is_none())
                                .tooltip("Move this tab to the right (or down, by dragging it to a pane's lower edge or from its right-click menu)")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some((ix, to)) = to_right {
                                        this.move_to(ix, to, window, cx)
                                    }
                                })),
                        )
                    })
                    .when(right || pane.below, |bar| {
                        let tip = match (look.icons, pane.below) {
                            (true, true) => "Close this pane: its tabs go to the pane above",
                            (true, false) => "Close this pane: its tabs go to the left",
                            (false, true) => "Join: move these tabs to the pane above",
                            (false, false) => "Join: move these tabs back to the left",
                        };
                        bar.child(
                            Button::new("join")
                                .small()
                                .ghost()
                                .map(|button| match look.icons {
                                    true => button.child(icon(if pane.below { "side-icons/panel-bottom-close.svg" } else { "side-icons/panel-right-close.svg" })),
                                    false => button.label("▣"),
                                })
                                .tooltip(tip)
                                .on_click(cx.listener(move |this, _, window, cx| this.join_pane(pane, window, cx))),
                        )
                    }),
            )
            .children(in_pane.into_iter().map(|ix| (ix, &self.tabs[ix])).map(|(ix, tab)| {
                let label = self.tab_label(tab);
                let closable = closable(tab);
                let dragged = DraggedTab { tab_id: tab.id, title: label.clone() };
                let front = shown == Some(tab.id);
                let wrap = |content: AnyElement| -> AnyElement {
                    match look.tab_heads {
                        true => h_flex()
                            .relative()
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(4.))
                            .text_color(seg_text)
                            .when(front, |segment| segment.bg(seg_front))
                            // The others on the ground of the Changes and History group: tabs to click, not words.
                            .when(!front, |segment| segment.bg(group_ground).hover(|s| s.bg(seg_hover)))
                            .child(content)
                            .children(underline(front))
                            .into_any_element(),
                        // The one in front of the pane worked in underlined, as wide as the tab.
                        false => h_flex()
                            .relative()
                            .h(px(30.))
                            .child(content)
                            .children((front && in_focus).then(|| div().absolute().left(px(-12.)).right(px(-12.)).bottom_0().h(px(2.)).bg(seg_line)))
                            .into_any_element(),
                    }
                };
                // The agent's own: in Air, moved to another pane than the left one, a tab of that pane's.
                let item = if tab.agent == Some(Who::Main) {
                    let root = self.root.clone();
                    let who = self.agent.session_ref();
                    let fill = self.context_fill;
                    let dialed = fill > 0. && crate::state::with_settings(|s| s.context_on_tab);
                    Tab::new().child(wrap(
                        h_flex()
                            .id("agent-usage")
                            .gap_1p5()
                            .child(label)
                            .when(dialed, |tab| tab.child(crate::sidebar::context_dial(fill, px(12.), cx)))
                            .tooltip(move |_, cx| cx.new(|cx| crate::usage::UsageTooltip::new(root.clone(), who.clone(), cx)).into())
                            .into_any_element(),
                    ))
                } else if let TabKind::File(file) = &tab.kind {
                    // As in the Files panel: the icon of its kind, and its name in the color of what git knows of it.
                    let mark = file.read(cx).path.strip_prefix(&self.root).ok().and_then(|path| self.tree_marks.get(path.to_string_lossy().as_ref()).copied());
                    let name = match mark {
                        Some(_) => marked_label(label, mark, false, cx),
                        None => StyledText::new(label),
                    };
                    Tab::new().child(wrap(h_flex().gap_1p5().child(crate::file_icons::icon(crate::file_icons::file_kept(&tab.title), cx)).child(name).into_any_element())).when(tab.preview, |tab| tab.italic())
                } else if matches!(tab.agent, Some(Who::Question(_))) {
                    // Its own name, not what its terminal calls itself; what it does by a mark of its own.
                    let name: SharedString = tab.title.trim_start_matches("? ").to_string().into();
                    let asleep = matches!(tab.kind, TabKind::Asleep);
                    let color = cx.theme().muted_foreground;
                    let status = tab.agent.and_then(|who| self.agent_of(who)).and_then(|a| status_glyph(&a.status)).filter(|_| !asleep);
                    // As on the agent's tab, for whoever keeps the dial there: a question started
                    // from a long conversation is full from its first message.
                    let fill = match tab.agent {
                        Some(Who::Question(n)) => self.questions.iter().find(|q| q.id == n).map_or(0., |q| q.context_fill),
                        _ => 0.,
                    };
                    let dialed = fill > 0. && crate::state::with_settings(|s| s.context_on_tab);
                    let (root, who) = (self.root.clone(), tab.agent.and_then(|who| self.agent_of(who)).and_then(|a| a.session_ref()));
                    Tab::new().child(wrap(
                        h_flex()
                            .id(("question-usage", tab.id))
                            .tooltip(move |_, cx| cx.new(|cx| crate::usage::UsageTooltip::new(root.clone(), who.clone(), cx)).into())
                            .gap_1p5()
                            .child(svg().path("side-icons/message-circle-question-mark.svg").size(px(14.)).flex_none().text_color(color))
                            .children(status.map(|(glyph, mark)| div().text_color(mark).child(glyph)))
                            .child(div().when(asleep, |d| d.text_color(color)).child(name))
                            .when(dialed, |tab| tab.child(crate::sidebar::context_dial(fill, px(12.), cx)))
                            .into_any_element(),
                    ))
                } else if matches!(tab.kind, TabKind::Asleep) {
                    Tab::new().child(wrap(div().text_color(cx.theme().muted_foreground).child(label).into_any_element()))
                } else if let Some(icon) = self.tab_icon(tab, cx) {
                    // A page's whole title under the pointer: its tab has room for its start only.
                    let whole = match &tab.kind {
                        TabKind::Browser(view) => Some(view.read(cx).whole_title()),
                        _ => None,
                    };
                    Tab::new()
                        .child(wrap(
                            h_flex()
                                .id(("tab-face", tab.id))
                                .gap_1p5()
                                .child(icon)
                                .child(label)
                                .when_some(whole, |face, whole| face.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(whole.clone()).build(window, cx)))
                                .into_any_element(),
                        ))
                        .when(tab.preview, |tab| tab.italic())
                } else {
                    Tab::new().child(wrap(div().child(label).into_any_element())).when(tab.preview, |tab| tab.italic())
                };
                let id = tab.id;
                let menu_tab = self.menu_tab.clone();
                let item = item
                    .on_mouse_down(MouseButton::Right, move |_, _, _| menu_tab.set(Some(id)))
                    .when(closable, |tab| {
                        tab.on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(ix, window, cx)
                            }),
                        )
                    })
                    .on_drag(dragged, |dragged, _, _, cx| {
                        start_drag(Drag::Tab);
                        cx.new(|_| dragged.clone())
                    })
                    .drag_over::<DraggedTab>(|style, _, _, cx| style.bg(cx.theme().accent))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| this.reorder_tab(dragged.tab_id, id, window, cx)));
                if closable {
                    // The cross is there under the pointer only, over the tab's end: it keeps no room
                    // of its own, so the tabs are as wide as their names and the row is quieter.
                    // A tab is closed without it too: the middle button, its menu, the key.
                    let group = SharedString::from(format!("tab-{}", tab.id));
                    let ground = match look.tab_heads {
                        // Shown under the pointer, on the segment as the pointer makes it.
                        true if front => seg_front,
                        true => seg_hover,
                        false if self.is_shown(tab.id) => cx.theme().tab_active,
                        false => cx.theme().tab_bar,
                    };
                    item.group(group.clone()).suffix(
                        h_flex()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            // Air: over the segment's end, inside its round corners.
                            .when(look.tab_heads, |cross| cross.top(px(2.)).bottom(px(2.)).right(px(0.)).rounded_r(px(4.)))
                            .pl_1()
                            .pr_0p5()
                            .bg(ground)
                            .invisible()
                            .group_hover(group, |cross| cross.visible())
                            .child(Button::new(("close", ix)).xsmall().ghost().label("×").on_click(crate::learn::clicked("close_tab", cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(ix, window, cx)
                            })))),
                    )
                } else {
                    item
                }
            }));
        let menu = tab_menu(cx.weak_entity(), menu_tab, pane);
        let id = ["tab-bar-left", "tab-bar-left-below", "tab-bar-right", "tab-bar-right-below"][pane.ix()];
        if !look.tab_heads {
            return div().id(id).w_full().child(bar).context_menu(menu).into_any_element();
        }
        // Air: a card of the pane's own under the branch's, as far from it as from what it shows: the tabs, and
        // under a line the head of the one in front (who the agent is and what it does, a file's path).
        let head = self.render_head(pane, cx);
        let (left, right) = self.pane_insets(pane);
        div()
            .id(id)
            .w_full()
            .bg(crate::theme::air_ground(cx))
            .pl(left)
            .pr(right)
            .pt(self.over_pane(pane))
            .pb(super::panes::gap())
            .child(pane_card(cx).child(div().id(("tabs-tier", pane.ix())).child(bar).context_menu(menu)).children(head.map(|head| head_tier(cx).child(head))))
            .into_any_element()
    }

    /// Air: the head of the tab a pane shows, under its tabs.
    pub(super) fn render_head(&self, pane: Pane, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ix = self.shown_in(pane).and_then(|id| self.ix_of(id))?;
        self.head_of(ix, cx)
    }

    /// The head of a tab: the agent's line, a question's, a picture's path, a file's path and its language server,
    /// the Changes toolbar. None for a tab that has no more to say than its name.
    pub(super) fn head_of(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = &self.tabs[ix];
        match (&tab.kind, tab.agent) {
            (TabKind::Changes, _) => Some(self.changes.update(cx, |changes, cx| changes.render_head(cx))),
            (TabKind::File(file), _) => Some(file.update(cx, |file, cx| file.render_header(true, cx))),
            (TabKind::Binary(binary), _) => {
                let binary = binary.read(cx);
                let path = binary.picture.is_some().then(|| binary.path.clone())?;
                Some(self.render_picture_head(&path, cx))
            }
            (TabKind::Asleep, Some(Who::Main)) => None,
            (_, Some(Who::Main)) => self.render_agent_head(ix, cx),
            (_, Some(Who::Question(_))) => self.render_question_bar(ix, cx),
            _ => None,
        }
    }

    /// An image's head: its path, and where else to open it.
    fn render_picture_head(&self, path: &std::path::Path, cx: &mut Context<Self>) -> AnyElement {
        let (open, reveal) = (path.to_path_buf(), path.to_path_buf());
        super::agent_tab::head_line()
            .justify_between()
            .child(path_words(path, &self.root, cx))
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .child(Button::new("open-system").xsmall().ghost().label("Open in the system app").on_click(move |_, _, cx| cx.open_with_system(&open)))
                    .child(Button::new("reveal").xsmall().ghost().label("Reveal in file manager").on_click(move |_, _, cx| super::file_tree::reveal(reveal.clone(), false, cx))),
            )
            .into_any_element()
    }

    /// What a tab is called in its row: the agent's status and letter and a word (the rest is said in its head),
    /// what a terminal or a page shows, a file's unsaved edits, a pin.
    pub(super) fn tab_label(&self, tab: &TabItem) -> SharedString {
        let main = tab.agent == Some(Who::Main);
        let mut label = if main { SharedString::from("Agent") } else { tab.title.clone() };
        if matches!(tab.kind, TabKind::Terminal(_)) && !tab.shown.is_empty() && !main {
            label = format!("{}: {}", tab.title, short_title(title_text(&tab.shown))).into();
        }
        if tab.agent == Some(Who::Main) {
            // Which agent, when there are several.
            if let Some(letter) = self.agent_letter() {
                label = format!("[{letter}] {label}").into();
            }
        }
        if let Some((glyph, _)) = tab.agent.and_then(|who| self.agent_of(who)).and_then(|a| status_glyph(&a.status)) {
            label = format!("{glyph} {label}").into();
        }
        if matches!(tab.kind, TabKind::Browser(_)) && !tab.shown.is_empty() && tab.shown != "about:blank" {
            // Its start: a page's title is no path, and its end is mostly the site's name.
            label = truncate(tab.shown.trim(), 28).into();
        }
        if matches!(tab.kind, TabKind::File(_)) {
            if tab.dirty {
                label = format!("● {label}").into();
            }
        }
        if tab.pinned {
            label = format!("⚑ {label}").into();
        }
        label
    }

    /// The icon of a tab that is not a file's nor an agent's: a page's own, else what it is.
    pub(super) fn tab_icon(&self, tab: &TabItem, cx: &App) -> Option<AnyElement> {
        let drawn = |path: &'static str| svg().path(path).size(px(14.)).flex_none().text_color(cx.theme().muted_foreground).into_any_element();
        if tab.agent.is_some() {
            return None;
        }
        Some(match &tab.kind {
            TabKind::Browser(view) => match view.read(cx).icon() {
                Some(icon) => img(icon).size_4().flex_none().into_any_element(),
                None => drawn("side-icons/globe.svg"),
            },
            TabKind::Changes => drawn("side-icons/diff.svg"),
            TabKind::History => drawn("side-icons/history.svg"),
            TabKind::Diff(_) => drawn("side-icons/git-compare.svg"),
            TabKind::ServerLog(_) => drawn("side-icons/server.svg"),
            TabKind::Resources(_) => drawn("side-icons/activity.svg"),
            _ => return None,
        })
    }

    pub(super) fn render_structure(&self, cx: &mut Context<Self>) -> AnyElement {
        let file = self.structure_file.and_then(|id| {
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
                        .track_scroll(&self.structure_scroll),
                    )
                    .child(gpui_kit::component::scroll::Scrollbar::vertical(&self.structure_scroll)),
            )
            .into_any_element()
    }
}

/// The menu of a tab: the one the pointer pressed last (`menu_tab`), in `pane`.
pub(super) fn tab_menu(
    task: WeakEntity<TaskView>,
    menu_tab: std::rc::Rc<std::cell::Cell<Option<usize>>>,
    pane: Pane,
) -> impl Fn(gpui_kit::component::menu::PopupMenu, &mut Window, &mut Context<gpui_kit::component::menu::PopupMenu>) -> gpui_kit::component::menu::PopupMenu + 'static {
    move |menu, _, cx| {
        let Some(view) = task.upgrade() else { return menu };
        let clicked = menu_tab.take();
        let t = view.read(cx);
        let tab = clicked.and_then(|id| t.tabs.iter().find(|t| t.id == id));
        let reopen = !t.closed.is_empty();
        let moves = tab.and_then(|tab| t.ix_of(tab.id)).map(|ix| t.moves_of(ix)).unwrap_or_default();
        let (pinned, id) = (tab.is_some_and(|t| t.pinned), tab.map(|t| t.id));
        let kept = tab.and_then(|tab| t.kept_of(tab, cx)).map(|k| (t.is_kept(&k), k));
        // Each shown only when it would close something.
        let from = tab.and_then(|tab| t.ix_of(tab.id)).unwrap_or(usize::MAX);
        // The task's own views sent back count (Air).
        let any = |which: &dyn Fn(usize, &TabItem) -> bool| !t.closed_together(pane, which, cx).is_empty() || !t.sent_home_together(pane, which).is_empty();
        let others = any(&|_, other| Some(other.id) != id);
        let to_right = any(&|ix, _| ix > from);
        let all = any(&|_, _| true);
        let close = tab.is_some_and(closable);
        // The task's own agent's tab stands for the task: it is renamed from there too.
        let renames = tab.is_some_and(|tab| tab.agent == Some(Who::Main));
        let paths = tab.and_then(|tab| match &tab.kind {
            TabKind::File(file) => {
                let path = file.read(cx).path.clone();
                let relative = path.strip_prefix(&t.root).unwrap_or(&path).display().to_string();
                Some((path, relative))
            }
            _ => None,
        });
        let act = |label: &'static str, f: fn(&mut TaskView, Option<usize>, Pane, &mut Window, &mut Context<TaskView>)| {
            let view = view.downgrade();
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                let _ = view.update(cx, |t, cx| f(t, id, pane, window, cx));
            })
        };
        let icon = crate::sidebar::menu_icon;
        let menu = match id {
            Some(_) => menu
                .when(renames, |menu| {
                    let view = view.downgrade();
                    menu.item(PopupMenuItem::new("Rename task…").icon(icon("pencil")).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |_, cx| cx.emit(TaskEvent::Rename));
                    }))
                    .separator()
                })
                .when(close, |menu| {
                    menu.item(act("Close", |t, id, pane, window, cx| {
                        if let Some(ix) = id.and_then(|id| t.ix_of(id)) {
                            t.close_tab_in(ix, pane, window, cx);
                            crate::learn::used("close_tab", window, cx);
                        }
                    }).icon(icon("x")))
                })
                .when(others, |menu| menu.item(act("Close others", |t, id, pane, window, cx| t.close_many(pane, |_, tab| Some(tab.id) != id, window, cx))))
                .when(to_right, |menu| {
                    menu.item(act("Close to the right", |t, id, pane, window, cx| {
                        let from = id.and_then(|id| t.ix_of(id)).unwrap_or(usize::MAX);
                        t.close_many(pane, |ix, _| ix > from, window, cx)
                    }))
                })
                .when(all, |menu| menu.item(act("Close all", |t, _, pane, window, cx| t.close_many(pane, |_, _| true, window, cx))))
                .when(close || others || to_right || all, |menu| menu.separator())
                .when_some(paths, |menu, (path, relative)| {
                    let (shown, revealed) = (path.clone(), path.clone());
                    let view = view.downgrade();
                    menu.item(crate::copying::item("Copy path", path.display().to_string()).icon(icon("copy")))
                        .item(crate::copying::item("Copy relative path", relative))
                        .item(PopupMenuItem::new("Show in Files").icon(icon("locate-fixed")).on_click(move |_, _, cx| {
                            let _ = view.update(cx, |t, cx| t.show_in_files(&shown, cx));
                        }))
                        .item(PopupMenuItem::new("Reveal in file manager").icon(icon("folder-open")).on_click(move |_, _, cx| {
                            super::file_tree::reveal(revealed.clone(), false, cx)
                        }))
                        .separator()
                })
                .when_some(kept, |menu, (shown, kept)| {
                    let view = view.downgrade();
                    menu.item(PopupMenuItem::new(if shown { "Remove from sidebar" } else { "Show in sidebar" }).icon(icon("bookmark")).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |t, cx| t.toggle_kept(kept.clone(), cx));
                    }))
                })
                .item(act(if pinned { "Unpin" } else { "Pin" }, |t, id, _, _, cx| {
                    if let Some(id) = id {
                        t.toggle_pin(id, cx)
                    }
                }).icon(icon(if pinned { "pin-off" } else { "pin" })))
                .map(|mut menu| {
                    for (label, to) in moves {
                        let view = view.downgrade();
                        let mark = match label.as_ref() {
                            "Split down" => Some(icon("rows-2")),
                            "Split right" => Some(icon("columns-2")),
                            _ => None,
                        };
                        menu = menu.item(PopupMenuItem::new(label).when_some(mark, |item, mark| item.icon(mark)).on_click(move |_, window, cx| {
                            let _ = view.update(cx, |t, cx| {
                                if let Some(ix) = id.and_then(|id| t.ix_of(id)) {
                                    t.move_to(ix, to, window, cx)
                                }
                            });
                        }));
                    }
                    menu
                }),
            None => menu.when(all, |menu| menu.item(act("Close all", |t, _, pane, window, cx| t.close_many(pane, |_, _| true, window, cx)))),
        };
        menu.when(reopen, |menu| menu.separator().item(act("Reopen closed tab", |t, _, _, window, cx| t.reopen_closed(window, cx)).icon(icon("rotate-ccw"))))
    }
}
