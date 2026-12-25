//! The sidebar's rows: a project and its tasks, a group of variants, questions, subagents, kept tabs, an
//! agent's worktrees, the paused, chats' spaces.

use super::*;

impl Workspace {
    /// `alone`: Air, nothing under it in its block (folded, no question live).
    pub(super) fn render_project(&self, pi: usize, first: bool, alone: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.projects[pi];
        let name: SharedString = p.name.clone().into();
        let running = p.tasks.iter().filter(|t| t.live.view.as_ref().is_some_and(|v| v.read(cx).runs_own_agent())).count();
        let questions = p.tasks.iter().flat_map(|t| &t.questions).filter(|q| q.closed == 0).count();
        let new_insights = if self.is_presenting() { 0 } else { self.new_insights(pi) };
        let group = SharedString::from(format!("project-group-{pi}"));
        let muted = cx.theme().muted_foreground;
        let this = cx.weak_entity();
        let menu = self.project_menu(pi);
        let (menu_a, this_a) = (menu.clone(), this.clone());
        let (presenting, in_hand) = (self.is_presenting(), self.active_project() == Some(pi));
        let cards = crate::style::look().cards;
        let head_corner = px(AIR_RADIUS - 1.);
        h_flex()
            .id(SharedString::from(format!("project-{}", p.path.display())))
            .relative()
            .group(group.clone())
            .cursor_pointer()
            .text_sm()
            .text_color(muted)
            .map(|s| match cards {
                // The head of the project's block: a ground of its own, its name bold, a line under it
                // when rows follow; open or folded told by the chevron before it.
                true => s
                    .pl(spx(12.))
                    .pr(spx(6.))
                    // From its block's frame to the line under it (or to the frame's foot, folded), in pixels whatever
                    // the sidebar's zoom.
                    .h(px(AIR_BAR - if alone { 2. } else { 1. }))
                    .gap(spx(8.))
                    .bg(crate::theme::air_head(cx))
                    // Inside its block's frame: a pixel less round, the two curves one apart.
                    .rounded_t(head_corner)
                    // Room under the line, as much as at the block's sides and a pixel more, which the light head
                    // above it makes look less: a row lit right under it does not touch it.
                    .map(|s| if alone { s.rounded_b(head_corner) } else { s.border_b_1().border_color(crate::theme::air_frame(cx)).mb(air_inset(cx) - sidebar_px(AIR_CARD_GAP, cx) + px(1.)) })
                    .child(svg().path(if p.collapsed { "side-icons/chevron-right.svg" } else { "side-icons/chevron-down.svg" }).size(spx(14.)).flex_none().text_color(cx.theme().foreground))
                    .child(div().flex_1().min_w_0().truncate().text_size(spx(14.)).line_height(spx(20.)).font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground).child(name.clone())),
                false => s
                    .pl_3()
                    .pr_1()
                    // Its name in the middle of a ground of its own: apart from its tasks without being brighter than
                    // their agents' bars.
                    .map(|s| match density() {
                        Density::Compact => s.py(px(3.)),
                        Density::Default => s.py_1p5(),
                        Density::Comfortable => s.py(px(9.)),
                    })
                    .bg(project_head_ground(cx))
                    .gap_1()
                    // One thin line from what is above, no room before it: two folded projects, two grounds a line apart.
                    .when(!first, |s| s.border_t_1().border_color(cx.theme().border))
                    .child(div().flex_1().min_w_0().truncate().child(name.clone())),
            })
            // On another machine: which, and how its link is.
            .when_some(self.host_state(&p.path), |s, (host, state)| {
                use crate::workspace::HostState;
                let label = crate::hosts::label(&host);
                let text = match &state {
                    HostState::Up => label,
                    HostState::Connecting => format!("{label} · connecting…"),
                    HostState::Reconnecting => format!("{label} · reconnecting…"),
                    HostState::Failed(_) => format!("{label} · not reached"),
                };
                let why = match &state {
                    HostState::Failed(why) => Some(format!("{why}\n\nClick to try again.")),
                    HostState::Reconnecting => Some("The link is being made again; its agents go on there meanwhile.".to_string()),
                    _ => None,
                };
                let failed = matches!(state, HostState::Failed(_));
                s.child(
                    div()
                        .id(SharedString::from(format!("host-state-{}", p.path.display())))
                        .flex_shrink_0()
                        .max_w(spx(160.))
                        .truncate()
                        .text_xs()
                        .when(state != HostState::Up && state != HostState::Connecting, |s| s.text_color(cx.theme().warning))
                        .when_some(why, |s, why| s.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(why.clone()).build(window, cx)))
                        .when(failed, |s| {
                            s.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.retry_host(host.clone(), window, cx);
                            }))
                        })
                        .child(text),
                )
            })
            // Folded, what is inside it at the right edge; that it opens, the pointer tells.
            .when(p.collapsed, |s| {
                s.when(questions > 0, |s| s.child(div().text_xs().child(format!("? {questions}")))).when(running > 0, |s| s.child(div().text_xs().when(!cards, |d| d.pr_2()).child(format!("{running} running"))))
            })
            .child(
                h_flex()
                    .gap_0p5()
                    // Folded, its buttons are over that end under the pointer, not keeping room of their own.
                    .when(p.collapsed, |b| {
                        b.absolute()
                            .right_1()
                            .pl_1()
                            .invisible()
                            .when(!presenting, |b| b.group_hover(group.clone(), |b| b.visible()))
                            // Air: on its head's ground, inside its round corners.
                            .map(|b| if cards { b.top_1().bottom_1().rounded(px(AIR_RADIUS - 1.)).bg(crate::theme::air_head(cx)) } else { b.top_0().bottom_0().bg(project_head_ground(cx)) })
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Findings of Insights since its tab was last opened: a number, no color, under the pointer as the buttons.
                    .when(new_insights > 0, |s| {
                        s.child(
                            h_flex()
                                .id(SharedString::from(format!("project-insights-{pi}")))
                                .test_support()
                                .flex_none()
                                .gap_0p5()
                                .text_xs()
                                .text_color(muted)
                                .opacity(0.)
                                .group_hover(group.clone(), |s| s.opacity(1.))
                                .child(svg().path("side-icons/lightbulb.svg").size(spx(12.)).text_color(muted))
                                .child(new_insights.to_string())
                                .tooltip(move |window, cx| {
                                    let text = if new_insights == 1 { "1 new finding in Insights".to_string() } else { format!("{new_insights} new findings in Insights") };
                                    gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.insights(pi, window, cx);
                                })),
                        )
                    })
                    // The project's archived tasks: to find one and bring it back.
                    .child(
                        div().opacity(0.).when(!presenting, |s| s.group_hover(group.clone(), |s| s.opacity(1.))).child(
                            Button::new(SharedString::from(format!("project-archived-{pi}")))
                                .xsmall()
                                .ghost()
                                .child(svg().path("side-icons/history.svg").size(spx(15.)).text_color(muted))
                                .tooltip("Archived tasks of the project")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.archived_dialog(Some(pi), window, cx)
                                })),
                        ),
                    )
                    // A new task: always there for the project in hand, where the next one is most often made (Air: for every
                    // project, its head's); for the others under the pointer.
                    .child(
                        div().when((!in_hand && !cards) || presenting, |s| s.opacity(0.)).when(!presenting, |s| s.group_hover(group, |s| s.opacity(1.))).child(
                            Button::new(SharedString::from(format!("project-add-{pi}")))
                                .xsmall()
                                .ghost()
                                .child(svg().path("side-icons/plus.svg").size(spx(16.)).text_color(muted))
                                .dropdown_menu(move |m, _, _| menu_a(m, this_a.clone())),
                        ),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(p) = this.projects.get_mut(pi) {
                    p.collapsed = !p.collapsed;
                }
                cx.notify();
            }))
            .on_drag(DraggedRow::Project { ix: pi, name: name.clone() }, |row, _, _, cx| cx.new(|_| row.clone()))
            .drag_over::<DraggedRow>(move |s, row, _, cx| match row {
                DraggedRow::Project { .. } => s.border_t_2().border_color(cx.theme().primary),
                DraggedRow::Task { project, .. } if *project == pi => s.border_b_2().border_color(cx.theme().primary),
                _ => s,
            })
            .on_drop(cx.listener(move |this, row: &DraggedRow, _, cx| match row {
                DraggedRow::Project { ix, .. } => this.move_project(*ix, pi, cx),
                DraggedRow::Task { project, path, .. } => this.move_task(path, *project, Some(0), cx),
                DraggedRow::List { .. } => {}
            }))
            .context_menu(move |m, _, _| menu(m, this.clone()))
            .into_any_element()
    }

    /// The variants of one task as one row: its title, a glyph per
    /// variant, and how far they are. A click opens the group's screen.
    pub(super) fn render_group_row(&self, pi: usize, group: &str, in_active: bool, cx: &mut Context<Self>) -> AnyElement {
        let members = self.members(group);
        let Some(&(_, first)) = members.first() else { return div().into_any_element() };
        let project = &self.projects[pi];
        let head = &project.tasks[first];
        let muted = cx.theme().muted_foreground;
        let folded = self.sidebar.collapsed_groups.contains(group);
        let is_active = self.active_group.as_deref() == Some(group);
        // A variant in view keeps its group in sight.
        let holds_active = members.iter().any(|&(pi, ti)| self.active.as_deref() == Some(self.projects[pi].tasks[ti].path.as_path()));
        let (summary, asks) = self.group_summary(group, cx);
        let mut details = vec![summary];
        if in_active {
            details.push(project.name.clone());
        }
        let (open, fold, another, stop) = (group.to_string(), group.to_string(), head.path.clone(), group.to_string());
        let this = cx.weak_entity();
        let menu = move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            let (a, b, another, stop) = (this.clone(), this.clone(), another.clone(), stop.clone());
            let another_variant = crate::commands::TaskCommand::AnotherVariant;
            menu.item(PopupMenuItem::new(another_variant.in_row(false)).on_click(move |_, window, cx| {
                let _ = a.update(cx, |w, cx| w.task_command_at(&another, another_variant, window, cx));
            }))
            .item(PopupMenuItem::new(crate::commands::sentence(crate::commands::GroupCommand::Stop.name())).on_click(move |_, window, cx| {
                let _ = b.update(cx, |w, cx| w.group_command_at(&stop, crate::commands::GroupCommand::Stop, window, cx));
            }))
        };
        let cards = crate::style::look().cards;
        let stripe = (is_active || (holds_active && folded)).then_some(cx.theme().primary);
        v_flex()
            .id(SharedString::from(format!("{}group-{group}", if in_active { "active-" } else { "" })))
            .cursor_pointer()
            .map(|s| match cards {
                true => s
                    .relative()
                    .mx(air_inset(cx))
                    .mt(spx(AIR_CARD_GAP))
                    .px(spx(12.))
                    .py(spx(AIR_CARD_PAD))
                    .rounded(px(AIR_RADIUS))
                    .when(in_active && !is_active, |s| s.bg(cx.theme().green.opacity(0.1)))
                    .hover(|s| s.bg(cx.theme().accent.opacity(0.5)))
                    .children(stripe.map(air_stripe)),
                false => s.pl_3().pr_3().py_1().border_l_4().border_color(stripe.unwrap_or(transparent_black())).hover(|s| s.bg(cx.theme().accent.opacity(0.6))),
            })
            .when(is_active, |s| s.bg(cx.theme().accent))
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .id(SharedString::from(format!("fold-{group}-{in_active}")))
                            .flex_none()
                            .w(spx(10.))
                            .text_xs()
                            .text_color(muted)
                            .child(if in_active { "" } else if folded { "▸" } else { "▾" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.sidebar.collapsed_groups.remove(&fold) {
                                    this.sidebar.collapsed_groups.insert(fold.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1().min_w_0().text_sm().truncate().child(head.label()))
                    .child(h_flex().flex_none().gap_1().text_xs().children(
                        self.group_glyphs(group, cx).into_iter().map(|(glyph, color)| div().text_color(color).child(glyph)),
                    )),
            )
            .child(
                div()
                    .pl(spx(18.))
                    .text_xs()
                    .truncate()
                    .text_color(if asks { crate::theme::signals(cx).asks } else { muted })
                    .child(details.join(" · ")),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.open_group(&open, window, cx)))
            .context_menu(menu)
            .into_any_element()
    }

    /// A task's open questions, a row each under it: what its agent does,
    /// a click to its tab, × to close it.
    /// In Needs you (`waiting`), only those that ask something.
    /// `query`: the sidebar's search, lowercased.
    /// What a question's row tells, in the list and the rail alike.
    pub(crate) fn question_facts(&self, pi: usize, ti: usize, q: &crate::state::QuestionState, cx: &App) -> QuestionFacts {
        let t = &self.projects[pi].tasks[ti];
        let v = t.live.view.as_ref().map(|view| view.read(cx));
        let agent = v.and_then(|v| v.agent_of(crate::task::Who::Question(q.id)));
        let asks = agent.is_some_and(|a| matches!(a.status, AgentStatus::NeedsInput(_)));
        let works = agent.is_some_and(|a| a.status == AgentStatus::Working);
        let asleep = v.is_none_or(|v| v.question_asleep(q.id));
        // Asleep, what its agent last was is not what it is.
        let glyph = agent.and_then(|a| task::status_glyph(&a.status, cx)).filter(|_| !asleep);
        let doing = agent.and_then(|a| match &a.status {
            AgentStatus::Working => a.doing.clone(),
            AgentStatus::NeedsInput(message) => Some(message.clone()),
            _ => None,
        });
        // Asked by a task's agent, for it: whose, when nothing else is to say.
        // Another project's task: named with its project.
        let by = q.asked_by.as_ref().map(|by| match self.find(by) {
            Some((bi, bt)) if (bi, bt) == (pi, ti) => "subagent".to_string(),
            Some((bi, bt)) if bi == pi => format!("for {}", self.projects[bi].tasks[bt].label()),
            Some((bi, bt)) => format!("for {}: {}", self.projects[bi].name, self.projects[bi].tasks[bt].label()),
            None => "for an agent".to_string(),
        });
        let state = if q.unread && !asks && !works {
            Some("answered".to_string())
        } else if !asks && !works && by.is_some() {
            by
        } else if asleep {
            Some("asleep".to_string())
        } else {
            doing
        };
        QuestionFacts { asks, works, glyph, state }
    }

    pub(super) fn render_questions(&self, mut list: Stateful<Div>, pi: usize, ti: usize, rows: QuestionRows, query: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.projects[pi].tasks[ti];
        // Searching: all of a task or a project it finds, else those it finds by their own name; closed ones
        // too, by their name, to open again.
        let all = query.is_empty() || self.projects[pi].name.to_lowercase().contains(query) || self.task_matches(pi, ti, query, cx);
        let muted = cx.theme().muted_foreground;
        let front = self.front_row(pi, ti, cx);
        // Under its task's row, a step in.
        let nested = matches!(rows, QuestionRows::All);
        if nested {
            list = self.render_children(list, pi, ti, crate::task::Who::Main, cx);
        }
        // A paused task's are listed too: each goes on when it is opened.
        let found = (!query.is_empty()).then(|| self.searched(pi, ti, query, cx).1);
        let found_q = |n: u32| found.as_ref().is_some_and(|f| f.contains(&n));
        for q in t.questions.iter().filter(|q| q.closed == 0 || found_q(q.id)) {
            let closed = q.closed != 0;
            let (n, path) = (q.id, t.path.clone());
            let QuestionFacts { asks, works, glyph, state } = self.question_facts(pi, ti, q, cx);
            let wanted = match rows {
                QuestionRows::All => true,
                QuestionRows::Asked => true,
                QuestionRows::Needed => asks || q.unread,
                QuestionRows::Live => asks || works || q.unread,
                QuestionRows::Only(only) => only == n,
            };
            if !wanted || (closed && !nested) || !(all || found_q(n)) {
                continue;
            }
            let doing = if closed {
                Some(match ago(q.closed) {
                    when if when.is_empty() => "closed".to_string(),
                    when => format!("closed {when}"),
                })
            } else {
                state
            };
            let subagent = q.asked_by.as_deref() == Some(t.path.as_path());
            let kind = if subagent { Kind::Subagent } else { Kind::Question };
            let in_hand = !closed && front == Some(crate::task::FrontRow::Question(n));
            // Under its ticket, its title without the ticket's key.
            let title: SharedString = match rows {
                QuestionRows::Only(_) => {
                    let keys: Vec<String> = crate::integrations::tickets::key_at_start(&q.title).map(str::to_uppercase).into_iter().collect();
                    self.session_name(&q.title, &keys, "Question").into()
                }
                _ => q.title.clone().into(),
            };
            let group = SharedString::from(format!("{}question-{}-{n}", match rows { QuestionRows::All | QuestionRows::Asked => "", QuestionRows::Needed => "waiting-", QuestionRows::Live => "folded-", QuestionRows::Only(_) => "ticket-" }, t.path.display()));
            let (open, close) = (path.clone(), path);
            let closer = div().when(closed, |d| d.invisible()).opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)).child(
                Button::new(SharedString::from(format!("question-close-{n}")))
                    .xsmall()
                    .ghost()
                    .child(svg().path("side-icons/x.svg").size(spx(12.)).text_color(muted))
                    .tooltip(if subagent { "Close the subagent" } else { "Close the question" })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_question(&close, n, window, cx)
                    })),
            );
            let row = if crate::style::look().cards {
                // A card as a task's: its kind, its title, whose and what it does under it;
                // an answer not read yet, a bar and a dot of the question's color.
                let tint = kind.tint(cx);
                // Whose it is; under its task's row its task is not said again.
                let whose = Some(if t.main { "main".to_string() } else { self.task_title(pi, ti, cx) }).filter(|_| !nested);
                let second: Vec<String> = [whose, doing].into_iter().flatten().collect();
                v_flex()
                    .id(group.clone())
                    .group(group.clone())
                    .test_support()
                    .relative()
                    .mx(air_inset(cx))
                    // Under its ticket, a step in as the ticket's other sessions are.
                    .when(matches!(rows, QuestionRows::Only(_)), |s| s.ml(air_inset(cx) + sidebar_px(tickets::UNDER_TICKET, cx)))
                    .mt(spx(AIR_CARD_GAP))
                    // Under its task, a step in as a task's own worktrees are.
                    .pl(if nested { spx(28.) } else { spx(12.) })
                    .pr(spx(8.))
                    .py(spx(AIR_CARD_PAD))
                    .rounded(px(AIR_RADIUS))
                    .cursor_pointer()
                    .when(closed, |s| s.opacity(0.6))
                    .when(in_hand, |s| s.bg(cx.theme().accent))
                    .hover(|s| s.bg(cx.theme().accent.opacity(0.5)))
                    .children(if in_hand { Some(air_stripe(cx.theme().primary)) } else { q.unread.then(|| air_stripe(tint)) })
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .items_center()
                            .child(div().flex_none().w(spx(10.)).text_xs().children(glyph.map(|(glyph, color)| div().text_color(color).child(glyph))))
                            .child(kind_mark(kind, cx))
                            .child(div().flex_1().min_w_0().truncate().text_size(spx(13.)).line_height(spx(20.)).child(title.clone()))
                            .children(q.unread.then(|| div().flex_none().size(spx(6.)).rounded_full().bg(tint)))
                            .child(closer),
                    )
                    // Nothing to say under its title (its task said by its place): no line for it.
                    .when(!second.is_empty() && density() != Density::Compact, |card| {
                        card.child(div().pl(spx(AIR_UNDER)).h(spx(16.)).min_w_0().truncate().text_size(spx(11.)).line_height(spx(16.)).text_color(muted).child(second.join(" · ")))
                    })
            } else {
                // As a task's row under its task: its status, its kind's mark, its title as large as a task's, whose
                // and what it does on a line under it; an answer not read yet, a bar of the question's color.
                let compact = density() == Density::Compact;
                let tint = kind.tint(cx);
                let whose = Some(if t.main { "main".to_string() } else { self.task_title(pi, ti, cx) }).filter(|_| !nested);
                let second: Vec<String> = [whose, doing].into_iter().flatten().collect();
                let stripe = if in_hand { Some(cx.theme().primary) } else { q.unread.then_some(tint) };
                v_flex()
                    .id(group.clone())
                    .group(group.clone())
                    .test_support()
                    .when(closed, |s| s.opacity(0.6))
                    .pl(spx(26.))
                    .pr_3()
                    .map(|s| match density() {
                        Density::Compact => s.py_0p5(),
                        Density::Default => s.py_1(),
                        Density::Comfortable => s.py_1p5(),
                    })
                    .border_l_4()
                    .border_color(stripe.unwrap_or(transparent_black()))
                    .cursor_pointer()
                    .when(in_hand, |s| s.bg(cx.theme().accent))
                    .hover(|s| s.bg(cx.theme().accent.opacity(0.6)))
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .items_center()
                            .child(div().flex_none().w(spx(10.)).text_xs().children(glyph.map(|(glyph, color)| div().text_color(color).child(glyph))))
                            .child(kind_mark(kind, cx))
                            .child(div().flex_1().min_w_0().truncate().text_size(spx(13.)).line_height(spx(18.)).child(title.clone()))
                            // Compact, a row of one line: what it does at its end.
                            .when(compact && !second.is_empty(), |row| {
                                row.child(div().flex_shrink_0().max_w(spx(140.)).truncate().text_xs().text_color(muted).child(second.join(" · ")))
                            })
                            .child(closer),
                    )
                    .when(!compact && !second.is_empty(), |row| {
                        row.child(div().pl(spx(18.)).h(spx(15.)).min_w_0().truncate().text_size(spx(11.)).line_height(spx(15.)).text_color(muted).child(second.join(" · ")))
                    })
            };
            list = list.child(
                row
                    .tooltip({
                        let what = if subagent { "A subagent the task's agent asked" } else { "A question asked aside" };
                        let told = if closed {
                            format!("{what}, closed {}: a click opens it again, its conversation goes on", crate::local_time::full(q.closed))
                        } else {
                            answer_shown(&q.answer).unwrap_or_else(|| format!("{what}: a double click renames it"))
                        };
                        let told: SharedString = if q.memo.is_empty() { told.into() } else { format!("{told}\n\nNote: {}", q.memo).into() };
                        move |window, cx| gpui_kit::component::tooltip::Tooltip::new(told.clone()).build(window, cx)
                    })
                    .when(q.unread, |row| {
                        let path = t.path.clone();
                        row.on_hover(cx.listener(move |this, on: &bool, _, cx| this.hover_answer(&path, n, *on, cx)))
                    })
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if closed {
                            this.reopen_question(&open, n, window, cx)
                        } else if event.click_count() > 1 {
                            this.rename_question_dialog(&open, n, window, cx)
                        } else {
                            this.show_question(&open, n, window, cx)
                        }
                    }))
                    .context_menu(self.question_menu(&t.path, q, cx)),
            );
            if !closed && matches!(rows, QuestionRows::All | QuestionRows::Asked) {
                list = self.render_children(list, pi, ti, crate::task::Who::Question(n), cx);
            }
        }
        list
    }

    /// The subagents of one of a task's agents, a step in under its row
    /// (children.rs): those at work, and those done since it was last given a prompt.
    fn render_children(&self, mut list: Stateful<Div>, pi: usize, ti: usize, who: crate::task::Who, cx: &mut Context<Self>) -> Stateful<Div> {
        use crate::workspace::children::ChildState;
        let rows = self.children_of(pi, ti, who);
        if rows.is_empty() {
            return list;
        }
        let t = &self.projects[pi].tasks[ti];
        let theme = cx.theme();
        let (muted, signals) = (theme.muted_foreground, crate::theme::signals(cx));
        let cards = crate::style::look().cards;
        // Under a question's row, a step further in; one a subagent started, one more.
        let depth = |row: &crate::workspace::children::ChildRow| {
            // Under the row of them all, a step in.
            let mut depth = if who == crate::task::Who::Main { 2. } else { 3. };
            let mut parent = row.child.parent.clone();
            while let Some(id) = parent.take().filter(|_| depth < 5.) {
                depth += 1.;
                parent = rows.iter().find(|r| r.child.id == id).and_then(|r| r.child.parent.clone());
            }
            depth
        };
        let front = self.front_row(pi, ti, cx);
        // One row for them all, however many: opened to list them, folded to keep the list short.
        {
            let key = (t.path.clone(), who);
            let open = self.sidebar.children_folds.get(&key).copied().unwrap_or_else(|| crate::state::with_settings(|s| s.subagents_open));
            let working = rows.iter().filter(|r| r.state == ChildState::Running).count();
            let n = rows.len();
            let mut text = format!("{n} subagent{}", if n == 1 { "" } else { "s" });
            match working {
                0 => {}
                _ if n == 1 => text.push_str(" · at work"),
                _ => text.push_str(&format!(" · {working} at work")),
            }
            // Folded, what the one at work does, under it as a subagent's row has it.
            let doing = match (open, rows.iter().filter(|r| r.state == ChildState::Running).collect::<Vec<_>>().as_slice()) {
                (false, [row]) => row.doing.clone(),
                _ => None,
            };
            let in_hand = !open && rows.iter().any(|r| front == Some(crate::task::FrontRow::Child(crate::task::child_key(&r.child.id))));
            let base = if who == crate::task::Who::Main { 1. } else { 2. };
            list = list.child(
                v_flex()
                    .id(SharedString::from(format!("children-{}-{who:?}", t.path.display())))
                    .test_support()
                    .when(cards, |s| s.mx(air_inset(cx)).rounded(px(AIR_RADIUS)))
                    .pl(spx(12. + 14. * base))
                    .pr_3()
                    .py_0p5()
                    .text_xs()
                    .cursor_pointer()
                    .when(in_hand, |s| s.bg(cx.theme().accent))
                    .hover(|s| s.bg(cx.theme().accent.opacity(0.6)))
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .items_center()
                            .child(div().flex_none().w(spx(10.)).text_color(muted).child(if open { "▾" } else { "▸" }))
                            .child(div().flex_none().w(spx(10.)).text_color(if working > 0 { signals.working } else { signals.good }).child(if working > 0 { "●" } else { "✓" }))
                            .child(kind_mark(Kind::Subagent, cx))
                            .child(div().flex_1().min_w_0().truncate().text_color(muted).child(text)),
                    )
                    .when_some(doing.filter(|_| density() != Density::Compact), |s, doing| {
                        s.child(div().pl(spx(54.)).h(spx(15.)).min_w_0().truncate().text_size(spx(11.)).line_height(spx(15.)).text_color(muted).child(doing))
                    })
                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Subagents its agent started: a click lists or folds them. Folded or not at first: the ⋯ menu above").build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sidebar.children_folds.insert(key.clone(), !open);
                        cx.notify();
                    })),
            );
            if !open {
                return list;
            }
        }
        for row in &rows {
            let (glyph, color) = match row.state {
                ChildState::Running => ("●", signals.working),
                ChildState::Done => ("✓", signals.good),
                ChildState::Interrupted => ("○", signals.idle),
            };
            let second: Vec<String> = [
                // Its kind, unless it is what names the row.
                row.child.kind.clone().filter(|kind| *kind != row.title()),
                Some(row.took()),
                match row.state {
                    ChildState::Running => row.doing.clone().or_else(|| row.child.background.then(|| "in the background".to_string())),
                    ChildState::Interrupted => Some("ended with its agent".to_string()),
                    ChildState::Done => None,
                },
                row.child.worktree.as_ref().map(|_| "own worktree".to_string()),
            ]
            .into_iter()
            .flatten()
            .collect();
            let id = row.child.id.clone();
            let in_hand = front == Some(crate::task::FrontRow::Child(crate::task::child_key(&id)));
            let (path, open) = (t.path.clone(), id.clone());
            let told: SharedString = match (&row.said, row.state) {
                (Some(said), _) => said.chars().take(600).collect::<String>().into(),
                (None, ChildState::Running) => "A subagent its agent started: a click shows what it does".into(),
                (None, _) => "A subagent its agent started: a click shows what it did. Gone from here at your next prompt to its agent.".into(),
            };
            list = list.child(
                v_flex()
                    .id(SharedString::from(format!("child-{}-{id}", t.path.display())))
                    .test_support()
                    .when(cards, |s| s.mx(air_inset(cx)).rounded(px(AIR_RADIUS)))
                    .pl(spx(12. + 14. * depth(row)))
                    .pr_3()
                    .py_0p5()
                    .cursor_pointer()
                    .when(in_hand, |s| s.bg(cx.theme().accent))
                    .hover(|s| s.bg(cx.theme().accent.opacity(0.6)))
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .items_center()
                            .child(div().flex_none().w(spx(10.)).text_xs().text_color(color).child(glyph))
                            .child(kind_mark(Kind::Subagent, cx))
                            .child(div().flex_1().min_w_0().truncate().text_size(spx(12.)).line_height(spx(17.)).child(row.title())),
                    )
                    .when(!second.is_empty() && density() != Density::Compact, |s| {
                        s.child(div().pl(spx(18.)).h(spx(15.)).min_w_0().truncate().text_size(spx(11.)).line_height(spx(15.)).text_color(muted).child(second.join(" · ")))
                    })
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(told.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_child(&path, &open, window, cx))),
            );
        }
        list
    }

    /// Which of a task's rows stands for the tab in front, when it is the task in view.
    pub(super) fn front_row(&self, pi: usize, ti: usize, cx: &App) -> Option<crate::task::FrontRow> {
        let t = &self.projects[pi].tasks[ti];
        if self.active.as_deref() != Some(t.path.as_path()) {
            return None;
        }
        Some(t.live.view.as_ref().map_or(crate::task::FrontRow::Own, |v| v.read(cx).front_row(cx)))
    }

    /// A task's tabs shown under it (task/kept.rs), after its questions.
    pub(super) fn render_kept(&self, mut list: Stateful<Div>, pi: usize, ti: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        for row in self.kept_rows(pi, ti, false, cx) {
            list = list.child(row);
        }
        list
    }

    /// Its kept tabs' rows: those kept by the user or shown by its agent
    /// each on its own, then what was found in its results folder under one
    /// row of them all, folded at first.
    pub(super) fn kept_rows(&self, pi: usize, ti: usize, rail: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = &self.projects[pi].tasks[ti];
        // A paused task is one line: its tabs come back with it.
        if t.paused() {
            return Vec::new();
        }
        let front = self.front_row(pi, ti, cx);
        let all = t.kept(cx);
        let in_hand = |at: usize| front == Some(crate::task::FrontRow::Kept(at));
        let mut rows: Vec<AnyElement> = all.iter().enumerate().filter(|(_, k)| !k.found).map(|(at, k)| self.kept_row(pi, ti, k.clone(), in_hand(at), rail, false, cx)).collect();
        let found: Vec<(usize, crate::state::Kept)> = all.into_iter().enumerate().filter(|(_, k)| k.found).collect();
        if found.is_empty() {
            return rows;
        }
        let path = t.path.clone();
        let open = self.sidebar.results_open.contains(&path);
        let muted = cx.theme().muted_foreground;
        let n = found.len();
        let held = !open && found.iter().any(|(at, _)| in_hand(*at));
        let group = SharedString::from(format!("results-group-{}", path.display()));
        let id = SharedString::from(format!("{}results-{}", if rail { "rail-" } else { "" }, path.display()));
        let gone: Vec<crate::state::Kept> = found.iter().map(|(_, k)| k.clone()).collect();
        let size: Length = if rail { px(11.).into() } else { spx(12.).into() };
        rows.push(
            h_flex()
                .id(id)
                .group(group.clone())
                .test_support()
                .map(|row| if rail { row.w_full().pl(px(12.)).text_size(px(10.)) } else {
                    row.pl(spx(26.)).text_xs().map(|s| match density() {
                        Density::Compact => s,
                        Density::Default => s.py_0p5(),
                        Density::Comfortable => s.py_1(),
                    })
                })
                .pr_1()
                .gap_1p5()
                .items_center()
                .text_color(muted)
                .cursor_pointer()
                .when(held, |s| s.bg(cx.theme().accent).text_color(cx.theme().foreground))
                .hover(|s| s.text_color(cx.theme().foreground))
                .child(div().flex_none().w(size).child(if open { "▾" } else { "▸" }))
                .child(svg().path("side-icons/folder.svg").size(size).flex_none().text_color(muted))
                .child(div().min_w_0().truncate().child(format!("{n} result{}", if n == 1 { "" } else { "s" })))
                .child(div().flex_1())
                .when(!rail, |row| {
                    let (path, gone) = (path.clone(), gone.clone());
                    row.child(
                        div().opacity(0.).group_hover(group, |s| s.opacity(1.)).child(
                            Button::new(SharedString::from(format!("results-remove-{}", path.display())))
                                .xsmall()
                                .ghost()
                                .child(svg().path("side-icons/x.svg").size(spx(12.)).text_color(muted))
                                .tooltip("Remove them all from the sidebar (the files stay)")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    for kept in &gone {
                                        this.unkeep(&path, kept, cx);
                                    }
                                })),
                        ),
                    )
                })
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("What its agent wrote in {}/ and did not show you itself: a click lists or folds them", ideae_core::out::OUT)).build(window, cx))
                .on_click(cx.listener({
                    let path = path.clone();
                    move |this, _, _, cx| {
                        if !this.sidebar.results_open.remove(&path) {
                            this.sidebar.results_open.insert(path.clone());
                        }
                        cx.notify();
                    }
                }))
                .context_menu({
                    let this = cx.weak_entity();
                    move |menu, _, _| {
                        let (this, path, gone) = (this.clone(), path.clone(), gone.clone());
                        menu.item(PopupMenuItem::new("Remove all from sidebar").icon(menu_icon("x")).on_click(move |_, _, cx| {
                            let _ = this.update(cx, |w, cx| {
                                for kept in &gone {
                                    w.unkeep(&path, kept, cx);
                                }
                            });
                        }))
                    }
                })
                .into_any_element(),
        );
        if open {
            rows.extend(found.into_iter().map(|(at, k)| self.kept_row(pi, ti, k, in_hand(at), rail, true, cx)));
        }
        rows
    }

    /// A kept tab's row, in the list or the rail: its icon, its name and how
    /// its last run went; a click shows it, its × or menu removes it.
    fn kept_row(&self, pi: usize, ti: usize, kept: crate::state::Kept, in_hand: bool, rail: bool, inner: bool, cx: &mut Context<Self>) -> AnyElement {
        use crate::task::KeptState;
        let t = &self.projects[pi].tasks[ti];
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let view = t.live.view.as_ref().map(|v| v.read(cx));
        let state = view.map_or(KeptState::Quiet, |v| v.kept_state(&kept, cx));
        let name = kept.name();
        let size: Length = if rail { px(11.).into() } else { spx(12.).into() };
        let icon = view.and_then(|v| v.kept_icon(&kept, cx)).unwrap_or_else(|| match &kept.path {
            Some(path) => crate::file_icons::icon_of(crate::file_icons::file(path.rsplit('/').next().unwrap_or(path)), size, cx).into_any_element(),
            None => svg().path(if kept.url.is_some() { "side-icons/globe.svg" } else { "side-icons/bookmark.svg" }).size(size).flex_none().text_color(muted).into_any_element(),
        });
        let mark = match state {
            KeptState::Quiet => None,
            KeptState::Running => Some(("loader-circle", theme.primary, "Running")),
            KeptState::Failed => Some(("triangle-alert", theme.danger, "The last run failed")),
            KeptState::Done => Some(("check", theme.success, "The last run went through")),
            KeptState::Gone => Some(("file-x", muted, "Deleted or moved")),
        };
        let gone = state == KeptState::Gone;
        let place = kept.path.clone().or_else(|| kept.url.clone()).unwrap_or_default();
        // What its agent made for you, in the task's results folder.
        let made = kept.path.as_deref().is_some_and(|p| p.starts_with(&format!("{}/", ideae_core::out::OUT)));
        let tip: SharedString = match mark {
            Some((_, _, said)) => format!("{place}\n{said}"),
            None => place.clone(),
        }
        .into();
        let tip: SharedString = if made { format!("{tip}\nMade by its agent").into() } else { tip };
        let key = format!("{}-{place}", t.path.display());
        let group = SharedString::from(format!("kept-{key}"));
        let (path, shown, removed, menu_kept) = (t.path.clone(), kept.clone(), kept.clone(), kept.clone());
        let id = SharedString::from(format!("{}kept-{key}", if rail { "rail-" } else { "" }));
        h_flex()
            .id(id)
            .group(group.clone())
            .test_support()
            .map(|row| if rail { row.w_full().pl(px(if inner { 24. } else { 12. })).text_size(px(10.)) } else {
                row.pl(spx(if inner { 40. } else { 26. })).text_xs().map(|s| match density() {
                    Density::Compact => s,
                    Density::Default => s.py_0p5(),
                    Density::Comfortable => s.py_1(),
                })
            })
            .pr_1()
            .gap_1p5()
            .items_center()
            .text_color(muted)
            .cursor_pointer()
            .when(in_hand, |s| s.bg(cx.theme().accent).text_color(cx.theme().foreground))
            .hover(|s| s.text_color(cx.theme().foreground))
            .child(div().flex_none().size(size).flex().items_center().justify_center().child(icon))
            .child(div().min_w_0().truncate().when(gone, |n| n.line_through()).child(name))
            .when(made && !rail && !inner, |row| row.child(div().flex_none().text_size(spx(10.)).opacity(0.7).child("agent")))
            .children(mark.map(|(icon, color, _)| svg().path(SharedString::from(format!("side-icons/{icon}.svg"))).size(size).flex_none().text_color(color)))
            .child(div().flex_1())
            .when(!rail, |row| {
                let (path, kept) = (path.clone(), removed.clone());
                row.child(
                    div().opacity(0.).group_hover(group, |s| s.opacity(1.)).child(
                        Button::new(SharedString::from(format!("kept-remove-{key}")))
                            .xsmall()
                            .ghost()
                            .child(svg().path("side-icons/x.svg").size(spx(12.)).text_color(muted))
                            .tooltip("Remove from the sidebar")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.unkeep(&path, &kept, cx)
                            })),
                    ),
                )
            })
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener({
                let path = path.clone();
                move |this, _, window, cx| this.show_kept(&path, &shown, window, cx)
            }))
            .context_menu({
                let this = cx.weak_entity();
                let file = kept.path.as_ref().filter(|_| !gone && !crate::hosts::is_remote(&path)).map(|file| path.join(file));
                move |menu, _, _| {
                    let (this, path, kept) = (this.clone(), path.clone(), menu_kept.clone());
                    let menu = match &file {
                        Some(file) => crate::task::system_items(menu, file.clone()),
                        None => menu,
                    };
                    let copy = if kept.path.is_some() { "Copy relative path" } else { "Copy address" };
                    menu.item(crate::copying::item(copy, place.clone())).separator().item(PopupMenuItem::new("Remove from sidebar").icon(menu_icon("x")).on_click(move |_, _, cx| {
                        let _ = this.update(cx, |w, cx| w.unkeep(&path, &kept, cx));
                    }))
                }
            })
            .into_any_element()
    }

    /// A task an agent proposes: whose agent, its title, Start and Decline;
    /// its prompt in the tooltip.
    pub(super) fn render_proposal(&self, (id, parent, title, prompt): (u32, PathBuf, String, String), cx: &mut Context<Self>) -> AnyElement {
        let by = self.entry(&parent).map(|t| t.label()).unwrap_or_default();
        let tip = format!("The agent of {by} asks for a task of its own, with an agent of its own, told:\n\n{}", crate::said::cap(&prompt, 1200));
        v_flex()
            .id(SharedString::from(format!("proposal-{id}")))
            .test_support()
            .px_3()
            .py_1()
            .when(crate::style::look().cards, |s| s.mt(spx(AIR_CARD_GAP - 2.)))
            .gap_0p5()
            .border_l_4()
            .border_color(crate::theme::signals(cx).asks)
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .child(div().text_sm().truncate().child(format!("+ {title}")))
            .child(
                h_flex()
                    .gap_1()
                    .text_xs()
                    .child(div().flex_1().min_w_0().truncate().text_color(cx.theme().muted_foreground).child(format!("proposed by {by}")))
                    .child(Button::new(("proposal-start", id)).xsmall().primary().label("Start").on_click(cx.listener(move |this, _, window, cx| this.answer_proposal(id, true, window, cx))))
                    .child(Button::new(("proposal-decline", id)).xsmall().ghost().label("Decline").on_click(cx.listener(move |this, _, window, cx| this.answer_proposal(id, false, window, cx)))),
            )
            .into_any_element()
    }

    /// The agents' worktrees of one task, or of the project for those in
    /// temporary places (`what`): one folded row, and theirs when opened.
    pub(super) fn render_sides(&self, mut list: Stateful<Div>, pi: usize, key: PathBuf, what: &str, sides: Vec<usize>, cx: &mut Context<Self>) -> Stateful<Div> {
        if sides.is_empty() {
            return list;
        }
        let tasks = &self.projects[pi].tasks;
        let open = self.sidebar.open_sides.contains(&key);
        let changed = sides.iter().filter(|&&ti| tasks[ti].live.side.as_ref().is_some_and(|s| s.dirty || s.ahead > 0)).count();
        let mut text = format!("{} {} {what}agent worktree{}", if open { "▾" } else { "▸" }, sides.len(), if sides.len() == 1 { "" } else { "s" });
        if changed > 0 {
            text.push_str(&format!(" · {changed} changed"));
        }
        let fold = key.clone();
        list = list.child(
            div()
                .id(SharedString::from(format!("sides-{}", key.display())))
                .test_support()
                .pl(spx(26.))
                .pr_3()
                .py_0p5()
                .text_xs()
                .truncate()
                .text_color(cx.theme().muted_foreground)
                .cursor_pointer()
                .hover(|s| s.text_color(cx.theme().foreground))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Worktrees agents made for themselves: opened without an agent, a subagent's with its transcript").build(window, cx))
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.sidebar.open_sides.remove(&fold) {
                        this.sidebar.open_sides.insert(fold.clone());
                    }
                    cx.notify();
                })),
        );
        if open {
            for ti in sides {
                list = list.child(self.render_task(pi, ti, Place::List, cx));
            }
        }
        list
    }

    /// Whether a task has a question a folded project still lists
    /// (`QuestionRows::Live`): one that asks, works or has answered unread.
    pub(super) fn has_live_question(&self, pi: usize, ti: usize, cx: &App) -> bool {
        let t = &self.projects[pi].tasks[ti];
        let view = t.live.view.as_ref().map(|v| v.read(cx));
        t.questions.iter().filter(|q| q.closed == 0).any(|q| {
            q.unread || view.and_then(|v| v.agent_of(crate::task::Who::Question(q.id))).is_some_and(|a| matches!(a.status, AgentStatus::NeedsInput(_) | AgentStatus::Working))
        })
    }

    /// Paused, it waits under its project's Paused line. The main checkout,
    /// a variant, a task back from deferred, one coming back at the start and
    /// one whose question has answered unread stay in the list.
    pub(super) fn waits_paused(&self, pi: usize, ti: usize) -> bool {
        let t = &self.projects[pi].tasks[ti];
        t.paused() && !t.main && t.group.is_empty() && t.woke.is_none() && !self.coming_back(&t.path) && !t.questions.iter().any(|q| q.closed == 0 && q.unread)
    }

    /// Whether the tasks its agent started stay together with it. The main checkout and a variant never
    /// go under the Paused line: the ones they started would wait in the list for good.
    fn holds_started(&self, pi: usize, ti: usize) -> bool {
        let t = &self.projects[pi].tasks[ti];
        !t.main && t.group.is_empty()
    }

    /// A project's tasks under its Paused line, for the list and the rail. A task and those its agent
    /// started go there together, once all of them wait; not one an agent's worktree is listed under.
    pub(super) fn under_paused(&self, pi: usize) -> std::collections::HashSet<usize> {
        use std::{collections::HashSet, path::Path};
        let p = &self.projects[pi];
        let (sides, tasks): (Vec<usize>, Vec<usize>) = (0..p.tasks.len()).filter(|&ti| self.shows(pi, ti)).partition(|&ti| p.tasks[ti].live.side.is_some());
        let show_sides = crate::state::with_settings(|s| s.show_side_worktrees);
        let sided: HashSet<&Path> = sides.iter().filter(|_| show_sides).filter_map(|&s| p.tasks[s].live.side.as_ref()?.parent.as_deref()).collect();
        let holding: HashSet<&Path> = tasks.iter().filter(|&&ti| self.holds_started(pi, ti)).map(|&ti| p.tasks[ti].path.as_path()).collect();
        let with = |ti: usize| p.tasks[ti].spawned_by.as_deref().filter(|by| holding.contains(by)).unwrap_or(p.tasks[ti].path.as_path());
        let stay: HashSet<&Path> = tasks.iter().filter(|&&ti| !self.waits_paused(pi, ti) || sided.contains(p.tasks[ti].path.as_path())).map(|&ti| with(ti)).collect();
        tasks.iter().copied().filter(|&ti| !stay.contains(with(ti))).collect()
    }

    /// A project's paused tasks under one line, folded till it is clicked,
    /// the latest first. A click on one goes on with it, back in the list.
    pub(super) fn render_paused(&self, mut list: Stateful<Div>, pi: usize, paused: Vec<usize>, by_kind: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        if paused.is_empty() {
            return list;
        }
        let p = &self.projects[pi];
        let open = self.sidebar.open_paused.contains(&p.path);
        // As in the list, a task its agent started is under that one and not counted apart.
        let here: std::collections::HashSet<&std::path::Path> = paused.iter().map(|&ti| p.tasks[ti].path.as_path()).collect();
        let (started, mut paused): (Vec<usize>, Vec<usize>) = paused.iter().partition(|&&ti| p.tasks[ti].spawned_by.as_deref().is_some_and(|by| here.contains(by)));
        // A task and those under it are as late as the latest of them.
        let mut latest: std::collections::HashMap<&std::path::Path, u64> = std::collections::HashMap::new();
        for &ti in &started {
            if let Some(by) = p.tasks[ti].spawned_by.as_deref() {
                let at = latest.entry(by).or_default();
                *at = (*at).max(p.tasks[ti].last_active);
            }
        }
        paused.sort_by_key(|&ti| std::cmp::Reverse(p.tasks[ti].last_active.max(latest.get(p.tasks[ti].path.as_path()).copied().unwrap_or(0))));
        let fold = p.path.clone();
        list = list.child(
            div()
                .id(SharedString::from(format!("paused-{}", p.path.display())))
                .test_support()
                .pl(spx(12.))
                .pr_3()
                .py_0p5()
                // Air: the last line of the project's block, roomier.
                .when(crate::style::look().cards, |s| s.mx(air_inset(cx)).mt(spx(8.)).pt(spx(4.)).pb(spx(2.)))
                .text_xs()
                .truncate()
                .text_color(cx.theme().muted_foreground)
                .cursor_pointer()
                .hover(|s| s.text_color(cx.theme().foreground))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Paused tasks, the latest first: a click goes on with one where it stopped").build(window, cx))
                .child(format!("{} Paused · {}", if open { "▾" } else { "▸" }, paused.len()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.sidebar.open_paused.remove(&fold) {
                        this.sidebar.open_paused.insert(fold.clone());
                    }
                    cx.notify();
                })),
        );
        if open {
            for ti in paused.into_iter().flat_map(|ti| std::iter::once(ti).chain(started.iter().copied().filter(move |&s| p.tasks[s].spawned_by.as_deref() == Some(p.tasks[ti].path.as_path())))) {
                list = list.child(self.render_task(pi, ti, Place::Paused, cx));
                // Grouped, they are under Questions.
                if !by_kind {
                    list = self.render_questions(list, pi, ti, QuestionRows::All, "", cx);
                }
                list = self.render_kept(list, pi, ti, cx);
            }
        }
        list
    }

    /// Air's compact card: its pull request as a quiet mark that one is open (dimmer a draft, purple merged), and
    /// apart, as they come seldomer, what needs the user: review comments left open, checks failed. Each opens it;
    /// checks still running change nothing, so the card does not flicker at every push.
    fn pr_marks(&self, pr: &crate::pr::Pr, path: &std::path::Path, muted: Hsla, cx: &mut Context<Self>) -> PrMarks {
        use crate::pr::{Checks, PrState, Review};
        let purple = crate::theme::signals(cx).merged;
        let orange = crate::theme::signals(cx).asks;
        // An open one's says what its reviewers decided by its color alone: nothing yet, approved, changes asked for.
        let reviewed = match pr.review {
            Review::Waiting => muted,
            Review::Approved => cx.theme().green,
            Review::ChangesRequested => orange,
        };
        let (icon, ink) = match pr.state {
            PrState::Open => ("side-icons/git-pull-request.svg", reviewed),
            PrState::Draft => ("side-icons/git-pull-request-draft.svg", muted.opacity(0.6)),
            PrState::Merged => ("side-icons/git-merge.svg", purple),
            PrState::Closed => ("side-icons/git-pull-request-closed.svg", muted.opacity(0.6)),
        };
        let open = matches!(pr.state, PrState::Open | PrState::Draft);
        let failed = open && pr.checks == Checks::Failed;
        let comments = if open { pr.open_threads } else { 0 };
        let checks = match pr.checks {
            Checks::Passed => "checks passed",
            Checks::Failed => "checks failed",
            Checks::Pending => "checks running",
            Checks::None => "no checks",
        };
        let state = match pr.state {
            PrState::Open => "open",
            PrState::Draft => "a draft",
            PrState::Merged => "merged",
            PrState::Closed => "closed",
        };
        let decided = match pr.review {
            Review::Waiting => "no review yet",
            Review::Approved => "approved",
            Review::ChangesRequested => "changes requested",
        };
        let mut told = format!("Pull request #{} {state}, {checks}", pr.number);
        if open {
            told.push_str(&format!(", {decided}"));
        }
        if open && pr.conflicts {
            told.push_str(", conflicts with its base");
        }
        if comments > 0 {
            told.push_str(&format!(", {comments} review thread{} open", if comments == 1 { "" } else { "s" }));
        }
        let linked = |what: &str, mark: Div| {
            let (url, path, told) = (pr.url.clone(), path.to_path_buf(), told.clone());
            mark.id(SharedString::from(format!("pr{what}-{}", pr.url)))
                .flex_none()
                .hover(|s| s.opacity(0.8))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(told.clone()).build(window, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_link(&path, &url, window, cx);
                }))
                .into_any_element()
        };
        let mark = linked(
            "",
            h_flex()
                .gap(spx(5.))
                .items_center()
                .child(svg().path(icon).size(spx(12.)).flex_none().text_color(ink))
                .when(pr.state == PrState::Merged, |s| s.child(div().text_color(purple).child("merged"))),
        );
        let comments = (comments > 0).then(|| {
            linked(
                "-comments",
                h_flex()
                    .gap(spx(3.))
                    .items_center()
                    .text_color(orange)
                    .child(svg().path("side-icons/message-square.svg").size(spx(11.)).flex_none().text_color(orange))
                    .child(comments.to_string()),
            )
        });
        let red = crate::theme::signals(cx).bad;
        let failed = failed.then(|| linked("-ci", div().text_color(red).child("✗ CI")));
        let conflicts = (open && pr.conflicts).then(|| linked("-conflict", div().text_color(red).child("conflict")));
        PrMarks { mark, comments, failed, conflicts }
    }

    /// While a chat is dragged, over the chats: All and each space, to drop
    /// it on: it is then seen in that space (and All), or in All alone.
    pub(super) fn render_chat_spaces(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let all = (None, crate::workspace::spaces::ALL.to_string(), 0, "All alone".to_string());
        let spaces = std::iter::once(all).chain(self.spaces.iter().map(|s| (Some(s.id.clone()), s.mark(), s.color, s.name.clone())));
        let mut row = h_flex().id("chat-spaces").test_support().flex_wrap().gap_1().px_3().py_1().items_center().child(div().text_xs().text_color(muted).child("Into a space:"));
        for (id, mark, color, name) in spaces {
            let key = id.clone().unwrap_or_else(|| "all".into());
            row = row.child(
                h_flex()
                    .id(SharedString::from(format!("chat-space-{key}")))
                    .gap_1()
                    .px_1p5()
                    .py_0p5()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .child(crate::workspace::spaces::chip(&mark, color))
                    .child(name)
                    .drag_over::<DraggedRow>(|s, _, _, cx| s.border_color(cx.theme().primary).bg(cx.theme().accent))
                    .on_drop(cx.listener(move |this, row: &DraggedRow, window, cx| {
                        this.sidebar.chat_dragged.set(false);
                        if let DraggedRow::Task { project, path, .. } = row
                            && this.projects.get(*project).is_some_and(|p| p.chats)
                        {
                            this.set_chat_space(path, id.clone(), window, cx);
                        }
                    }))
                    .test_support(),
            );
        }
        row.into_any_element()
    }

    pub(super) fn render_task(&self, pi: usize, ti: usize, place: Place, cx: &mut Context<Self>) -> AnyElement {
        // Out of the project's list: at the top (Needs you, Starred), or under its ticket in Tickets.
        let in_active = matches!(place, Place::Front | Place::Starred | Place::Ticket);
        let in_front = matches!(place, Place::Front | Place::Starred);
        let project = &self.projects[pi];
        let t = &project.tasks[ti];
        let path = t.path.clone();
        // Under its group a variant is its letter and what sets it apart.
        let listed = !t.group.is_empty() && !in_active && self.sidebar.search.read(cx).value().trim().is_empty();
        let label: SharedString = if listed {
            let letter = crate::workspace::variants::letter(t.variant);
            if t.note.is_empty() { letter } else { format!("{letter} · {}", t.note) }.into()
        } else if place == Place::Ticket {
            let keys = crate::workspace::tickets_view::keys_of(&t.links, &t.title, &t.branch);
            self.session_name(&self.task_title(pi, ti, cx), &keys, if t.review { "Review" } else { "Task" }).into()
        } else {
            self.task_title(pi, ti, cx).into()
        };
        let in_view = self.active.as_deref() == Some(path.as_path());
        // A question's or a kept tab's in front: its row has the mark, the task's only its line.
        let is_active = in_view && self.front_row(pi, ti, cx) == Some(crate::task::FrontRow::Own);
        let cards = crate::style::look().cards;
        // Air's rows, as Rows has them: compact, a card of one line; default, a card with what needs the user on it
        // (the rest in its tooltip); comfortable, all of it, a title on two lines.
        let compact = cards && density() != Density::Comfortable;
        // A question opened in a paused task does not make its own agent run.
        let running = t.live.view.as_ref().is_some_and(|v| v.read(cx).runs_own_agent());
        // With more than one agent: which one it runs, in its tooltip, and as a letter where that says something.
        let several = crate::state::with_settings(|s| s.several_agents());
        let profile = if several && t.live.side.is_none() { self.task_profile_at(pi, ti, cx) } else { None };
        let agent_mark = profile.as_ref().filter(|p| self.marks_agent(pi, ti, &p.id, cx));
        let guessed = t.live.view.as_ref().is_some_and(|v| v.read(cx).agent.guessed);

        let ((glyph, changes, unseen, needs), unpushed) = match &t.live.view {
            Some(view) => {
                let v = view.read(cx);
                let needs = match &v.agent.status {
                    AgentStatus::NeedsInput(message) => Some(message.clone()),
                    _ => None,
                };
                ((task::status_glyph(&v.agent.status, cx), v.change_count(), v.unseen, needs), v.unpushed())
            }
            None => ((None, 0, false, None), 0),
        };
        let muted = cx.theme().muted_foreground;
        // Second line: when it was last busy, and where (the project in the
        // inbox, the branch when the title is not it).
        let mut details: Vec<String> = Vec::new();
        // A working agent's latest step says more than when it last moved.
        let activity = t.live.view.as_ref().and_then(|v| {
            let v = v.read(cx);
            if let Some(doing) = &v.agent.looping {
                return Some(format!("↻ round in circles: {doing}"));
            }
            if v.agent_slept() {
                return Some("asleep".to_string());
            }
            (v.agent.status == AgentStatus::Working).then(|| v.agent.doing.clone()).flatten()
        });
        // A deferred task come back on its own stays marked till it is opened.
        let woke = t.woke.is_some();
        let since = Some(ago(t.last_active)).filter(|when| !when.is_empty());
        // A compact card always says when (and where, out of its project's list), first; a full one, what is newer in its place.
        let mut always: Vec<String> = Vec::new();
        if compact {
            always.extend(since.clone());
        }
        match activity {
            Some(activity) => details.push(activity),
            None if woke => details.push("back from deferred".into()),
            None if compact => {}
            None => details.extend(since),
        }
        // Under its ticket a paused session says so, first: no Paused line holds it there.
        let paused_here = place == Place::Ticket && t.paused();
        if paused_here {
            if compact { &mut always } else { &mut details }.insert(0, "paused".into());
        }
        let pr_status = project.values().pull_requests;
        // Its ticket's mark: the first one's key, and how many more; with none of its own, the one Tickets puts it under.
        // Under its ticket in Tickets, the ticket is said by the row above.
        let ticket = crate::state::with_settings(|s| s.tickets)
            .then(|| t.ticket().cloned().zip(crate::integrations::tickets::mark(&t.links)).or_else(|| self.found_ticket(t)))
            .flatten()
            .filter(|_| place != Place::Ticket);
        // A compact card names its ticket once: not again by a branch named after it, nor beside a title holding it.
        let key = ticket.as_ref().map(|(l, _)| l.key.to_lowercase());
        let names_key = |text: &str| key.as_ref().is_some_and(|key| text.to_lowercase().contains(key.as_str()));
        // Tickets holds it: a click shows it there.
        let in_lists = ticket.as_ref().is_some_and(|(l, _)| self.in_tickets(&l.key));
        // A compact card whose title holds the key: no mark at its end, unless Tickets holds it (a click shows it there).
        let title_names_key = compact && names_key(label.as_ref());
        let key_right = compact && ticket.is_some() && (!title_names_key || in_lists);
        // What stays whole at the end of the second line.
        let mut fixed: Vec<String> = Vec::new();
        // Air: the branch after a branch's mark (the main checkout's house is by its title already).
        let mut branched = false;
        if in_active && compact {
            always.push(project.name.clone());
        } else if in_active {
            details.push(project.name.clone());
        } else if t.main && cards && !t.branch.is_empty() {
            fixed.push(t.branch.clone());
            branched = true;
        } else if t.main {
            fixed.push(if t.branch.is_empty() { "⌂".to_string() } else { format!("⌂ {}", t.branch) });
        } else if !listed && !project.chats && !branch_follows(label.as_ref(), &t.branch) && !(compact && names_key(&t.branch)) {
            // A branch named after the task says nothing its title does not.
            fixed.push(t.branch.clone());
            branched = cards;
        }
        // Its worktree not on its branch: detached, on another, mid-rebase.
        if let Some(off) = t.live.head.as_ref().and_then(|h| h.off(&t.branch)) {
            fixed.push(off);
        }
        // How far its agent's plan is.
        if let Some((done, all)) = t.live.view.as_ref().and_then(|v| v.read(cx).plan_progress()).filter(|_| !compact) {
            fixed.push(format!("{done}/{all} steps"));
        }
        if let Some(info) = self.groups.variant_info.get(&path).filter(|i| listed && i.files > 0) {
            details.push(format!("+{} −{}", info.additions, info.deletions));
        }
        // Started by another task's agent: whose, where it is not listed under that task; of another project, always.
        let by = t.spawned_by.as_ref().and_then(|by| self.find(by));
        match by {
            Some((bi, bt)) if bi != pi => details.push(format!("← {}: {}", self.projects[bi].name, self.projects[bi].tasks[bt].label())),
            Some((bi, bt)) if in_active => details.push(format!("↳ by {}", self.projects[bi].tasks[bt].label())),
            _ => {}
        }
        let mut clash: Option<String> = None;
        if let Some(view) = &t.live.view {
            if let Some(base) = view.read(cx).base_clash() {
                match compact {
                    true => clash = Some(base.to_string()),
                    false => fixed.push(format!("⚠ conflicts with {base}")),
                }
            }
            for (name, port) in view.read(cx).running_services(cx) {
                details.push(match port {
                    Some(port) => format!("▶ {name} :{port}"),
                    None => format!("▶ {name}"),
                });
            }
        }
        // Why its link goes where it does: the integration owning it, and the layer it came from.
        let why = ticket.as_ref().and_then(|(l, _)| project.resolved.integrations.iter().find(|(e, _)| e.id == l.integration)).map(|(e, from)| {
            let name = e.name.clone().unwrap_or_else(|| e.id.clone());
            format!("\nIts link: integration {name} ({}), set in {}", e.kind.as_deref().unwrap_or("?"), self.source_label(pi, *from))
        });
        // Air's cards count the open threads on the request's mark.
        if let Some(pr) = t.live.pr.as_ref().filter(|p| p.open_feedback > 0 && pr_status && !cards) {
            details.push(format!("{} review comment{}", pr.open_feedback, if pr.open_feedback == 1 { "" } else { "s" }));
        }
        // How full its agent's context is, once that is worth knowing.
        let fill = self.used.usage.get(&path).map_or(0., |(_, usage)| usage.fill());
        let dialed = crate::state::with_settings(|s| s.context_dial);
        if t.live.locked.is_some() {
            details.push("locked".into());
        }
        // What an agent's own worktree holds beyond where it came from.
        if let Some(side) = &t.live.side {
            if side.ahead > 0 {
                details.push(format!("{} commit{} ahead", side.ahead, if side.ahead == 1 { "" } else { "s" }));
            }
            if side.dirty {
                details.push("uncommitted".into());
            }
        }
        if let Some(busy) = &t.live.busy {
            details.push(busy.to_string());
        }
        // How the project's setup and check went in it.
        let auto_marks = t.live.view.as_ref().map(|v| v.read(cx).auto_marks(cx)).unwrap_or_default();
        // A compact card's failures at its end, the rarest.
        let (auto_alarms, auto_marks): (Vec<_>, Vec<_>) = auto_marks.into_iter().partition(|(mark, _)| compact && mark.starts_with('✗'));
        // Under its ticket as in its project's list: what its agent asks, under it.
        let needs = if in_front { None } else { needs };
        // What its agent said: the start under the task in Needs you, the whole in its tooltip.
        let said = t.live.view.as_ref().and_then(|v| self.said_shown(v, cx));
        let lead = t.live.view.as_ref().filter(|_| in_front && said.is_some()).and_then(|v| {
            let agent = &v.read(cx).agent;
            let asks = matches!(agent.status, AgentStatus::NeedsInput(_));
            agent.shown_said().map(|said| (said.lead.clone(), asks))
        });
        let pr = t.live.pr.clone().filter(|_| pr_status);
        let pr_marks = pr.as_ref().filter(|_| compact).map(|pr| self.pr_marks(pr, &path, muted, cx));
        let (pr_mark, pr_comments, pr_failed, pr_conflicts) = match pr_marks {
            Some(PrMarks { mark, comments, failed, conflicts }) => (Some(mark), comments, failed, conflicts),
            None => (None, None, None, None),
        };
        // A compact card's conflict is one mark, the rarest, at the end: its request's (the host's) or its own
        // with the base (found here before a request would).
        let clash = clash.filter(|_| pr_conflicts.is_none()).map(|base| {
            div()
                .id(SharedString::from(format!("clash-{}", path.display())))
                .flex_none()
                .text_color(crate::theme::signals(cx).bad)
                .child("conflict")
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("Conflicts with {base}: a merge or a rebase would stop on the same lines")).build(window, cx))
                .into_any_element()
        });
        let overlaps = self.overlaps(&path);
        let whole_branch = t.branch.clone();

        let grouped = !t.group.is_empty();
        let menu = self.task_menu(pi, ti, cx);
        // Its kind's mark before its title (Classic: a review's alone, a task is the most of the list); the main
        // checkout its house; a variant or an agent's worktree none.
        let kind = (!t.main && !listed && t.live.side.is_none() && (cards || t.review)).then_some(if t.review { Kind::Review } else { Kind::Task });
        // Under its ticket (Air): its card a step in, the line from the ticket's mark beside it.
        let under_ticket = cards && place == Place::Ticket;
        let indented = listed
            || (place == Place::Ticket && !cards)
            || ((t.live.side.is_some() || t.spawned_by.is_some()) && place == Place::List)
            || (place == Place::Paused && by.is_some_and(|(bi, bt)| bi == pi && self.shows(bi, bt) && self.holds_started(bi, bt)));
        // Air: a question's or a kept tab's row in front, this one is lit only as its parent, without the bar.
        let parent_front = cards && in_view && !is_active;
        let stripe = if in_view {
            (!parent_front).then_some(cx.theme().primary)
        } else if woke {
            Some(cx.theme().primary)
        } else if unseen {
            Some(glyph.map(|g| g.1).unwrap_or(cx.theme().border))
        } else {
            None
        };
        let under = if cards { spx(AIR_UNDER) } else { spx(18.) };

        let click_path = path.clone();
        let drop_path = path.clone();
        // Its ticket's mark, a link: on the left of a full card's second line, on the right of a compact one's.
        let ticket_chip = {
            // Air: a ticket's key in the theme's cyan, the links' blue is Classic's.
            let link = if cards { cx.theme().cyan } else { cx.theme().link };
            let (bad, this, at, path) = (crate::theme::signals(cx).bad, cx.weak_entity(), click_path.clone(), path.clone());
            let why = why.clone().unwrap_or_default();
            move |(ticket, mark): (crate::state::TaskLink, String)| {
                // Without a link it only looks like a ticket: grey, and a click says how to give it one; a link's
                // color when Tickets holds it, a click shows it there.
                // Read and not found: red, its key mistyped or the ticket gone.
                let linked = !ticket.url.is_empty();
                let missing = ticket.missing;
                // Its key alone: its status is in Tickets, a click away.
                let mark = if missing { format!("{mark} not found") } else { mark };
                let (this, at, why, shown, key) = (this.clone(), at.clone(), why.clone(), in_lists && !missing, ticket.key.clone());
                div()
                    .id(SharedString::from(format!("ticket-{}", path.display())))
                    .test_support()
                    .flex_none()
                    .text_color(if missing { bad } else if linked || shown { link } else { muted })
                    .hover(|s| s.underline())
                    .child(mark)
                    .tooltip(move |window, cx| {
                        let read = if ticket.title.is_empty() { String::new() } else { format!("{}: {} ({})\n", ticket.key, ticket.title, ticket.status) };
                        let say = if missing {
                            format!("{} was not found by its tracker: a mistyped key, or a ticket gone", ticket.key)
                        } else if shown {
                            format!("{read}Show it in Tickets, with its sessions")
                        } else if linked {
                            format!("{read}Open {} in the browser{why}", ticket.url)
                        } else {
                            format!("{} looks like a ticket: no integration owns its prefix", ticket.key)
                        };
                        gpui_kit::component::tooltip::Tooltip::new(say).build(window, cx)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        let _ = this.update(cx, |w, cx| match shown {
                            true => w.show_ticket_of(&key, window, cx),
                            false => w.open_ticket(&at, window, cx),
                        });
                    })
            }
        };
        let id = SharedString::from(format!("{}task-{}", if in_active { "active-" } else { "" }, path.display()));
        let density = density();
        let mut row = v_flex()
            .id(id)
            .cursor_pointer()
            .map(|s| match cards {
                // A card: room around it, round corners, a bar at its left.
                true => s
                    .relative()
                    .mx(air_inset(cx))
                    .when(under_ticket, |s| s.ml(air_inset(cx) + sidebar_px(tickets::UNDER_TICKET, cx)))
                    .mt(spx(AIR_CARD_GAP))
                    .pl(if indented { spx(28.) } else { spx(12.) })
                    .pr(spx(12.))
                    .py(spx(AIR_CARD_PAD))
                    .rounded(px(AIR_RADIUS))
                    .when(is_active, |s| s.bg(cx.theme().accent))
                    .when(parent_front, |s| s.bg(cx.theme().accent.opacity(0.45)))
                    // Tinted in Needs you alone, as Classic's band is.
                    .when(place == Place::Front && !is_active, |s| s.bg(cx.theme().green.opacity(0.1)))
                    .hover(|s| s.bg(cx.theme().accent.opacity(0.5)))
                    .children(stripe.map(air_stripe)),
                false => s
                    .pl(if indented { spx(26.) } else { spx(12.) })
                    .pr_3()
                    .map(|s| match density {
                        Density::Compact => s.py_0p5(),
                        Density::Default => s.py_1(),
                        Density::Comfortable => s.py_1p5(),
                    })
                    .border_l_4()
                    .border_color(stripe.unwrap_or(transparent_black()))
                    .when(is_active, |s| s.bg(cx.theme().accent))
                    .hover(|s| s.bg(cx.theme().accent.opacity(0.6))),
            })
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .flex_none()
                            .w(spx(10.))
                            .text_xs()
                            .when_some(glyph, |s, (g, color)| s.text_color(color).child(g))
                            // Paused: two short bars, as a pause is drawn, in the middle of the title's line.
                            .when(paused_here && glyph.is_none(), |s| {
                                let bar = || div().w(px(2.5)).h(spx(9.)).rounded_full().bg(muted);
                                s.child(h_flex().h(if cards { spx(20.) } else { spx(18.) }).items_center().gap(px(2.5)).child(bar()).child(bar()))
                            }),
                    )
                    .when(cards && t.main, |s| s.child(svg().path("side-icons/house.svg").size(spx(15.)).flex_none().text_color(muted)))
                    .children(kind.map(|kind| kind_mark(kind, cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(spx(13.))
                            .line_height(if cards { spx(20.) } else { spx(18.) })
                            .map(|s| if density == Density::Comfortable { s.line_clamp(2).text_ellipsis() } else { s.truncate() })
                            .when(cards && is_active, |s| s.font_weight(FontWeight::MEDIUM))
                            .when(!running, |s| s.text_color(muted))
                            .child(label.clone()),
                    )
                    .when(t.starred, |s| s.child(div().flex_none().text_xs().text_color(STAR).child("★")))
                    .when_some(agent_mark, |s, profile| {
                        let name = profile.name.clone();
                        s.child(
                            crate::workspace::spaces::agent_chip(&profile.letter(), profile.color, muted)
                                .id(SharedString::from(format!("agent-mark-{}", path.display())))
                                .test_support()
                                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("Runs {name}")).build(window, cx)),
                        )
                    })
                    // How full the agent's context is, as a dial.
                    .when(dialed && fill > 0. && (!compact || fill >= 0.7), |s| s.child(context_dial(fill, spx(12.), cx)))
                    .when(unpushed > 0 && !compact, |s| {
                        s.child(
                            div()
                                .id(SharedString::from(format!("unpushed-{}", path.display())))
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .child(format!("↑{unpushed}"))
                                .tooltip(move |window, cx| {
                                    let n = if unpushed == 1 { "1 commit".into() } else { format!("{unpushed} commits") };
                                    gpui_kit::component::tooltip::Tooltip::new(format!("{n} not pushed")).build(window, cx)
                                }),
                        )
                    })
                    .when(changes > 0 && !compact, |s| {
                        s.child(
                            div()
                                .id(SharedString::from(format!("changes-{}", path.display())))
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .child(changes.to_string())
                                .tooltip(move |window, cx| {
                                    let n = if changes == 1 { "1 file".into() } else { format!("{changes} files") };
                                    gpui_kit::component::tooltip::Tooltip::new(format!("{n} with uncommitted changes")).build(window, cx)
                                }),
                        )
                    }),
            )
            // Always there, and of one height: the list does not jump as agents start and stop.
            // Air: the card's second line; Classic: its density's. Compact, a task is its one line in either.
            .map(|s| if cards && density == Density::Compact {
                s
            } else if cards {
                s.child(
                    h_flex()
                        .pl(under)
                        .gap_1p5()
                        .min_w_0()
                        .h(spx(16.))
                        .text_size(spx(11.))
                        .line_height(spx(16.))
                        // A compact card's, left to right: what is always there to what seldom is.
                        .when(!always.is_empty(), |row| row.child(div().flex_none().text_color(muted).child(always.join(" · "))))
                        .children(pr_mark)
                        .when_some(pr.filter(|_| !compact), |row, pr| {
                            use crate::pr::{Checks, PrState};
                            let color = match (pr.state, pr.checks) {
                                (PrState::Merged, _) => crate::theme::signals(cx).merged,
                                (PrState::Open, Checks::Passed) => crate::theme::signals(cx).good,
                                (PrState::Open, Checks::Failed) => crate::theme::signals(cx).bad,
                                (PrState::Open, _) => crate::theme::signals(cx).pending,
                                _ => muted,
                            };
                            let url = pr.url.clone();
                            row.child(
                                div()
                                    .id(SharedString::from(format!("pr-{}", pr.url)))
                                    .flex_none()
                                    .text_color(color)
                                    .hover(|s| s.underline())
                                    .child(pr.label())
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click({
                                        let path = path.clone();
                                        cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.open_link(&path, &url, window, cx);
                                        })
                                    }),
                            )
                        })
                        .when_some(ticket.clone().filter(|_| !compact), |row, ticket| row.child(ticket_chip(ticket)))
                        .when_some(overlaps.clone().filter(|_| !compact), |row, overlaps| {
                            // Merges cleanly: told, and quietly. Would conflict: red, those counted.
                            let (alarm, warn) = (crate::theme::signals(cx).bad, crate::theme::signals(cx).pending);
                            let (n, clashing) = (overlaps.files, overlaps.conflicts);
                            let workspace = cx.weak_entity();
                            row.child(
                                h_flex()
                                    .id(SharedString::from(format!("overlap-{}", path.display())))
                                    .flex_none()
                                    .gap_1()
                                    .when_some(clashing.filter(|k| *k > 0), |chip, k| chip.child(div().text_color(alarm).child(format!("⚠ {k}"))))
                                    .when(clashing.is_none_or(|k| k < n), |chip| {
                                        chip.child(div().text_color(if clashing.is_some() { muted } else { warn }).child(format!("⇄ {n}")))
                                    })
                                    .tooltip(move |window, cx| {
                                        let label = |task: &std::path::Path| {
                                            workspace
                                                .upgrade()
                                                .and_then(|w| w.read(cx).find(task).map(|(pi, ti)| w.read(cx).projects[pi].tasks[ti].label()))
                                                .unwrap_or_else(|| task.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                                        };
                                        let tip = overlaps.tip(label);
                                        gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                                    }),
                            )
                        })
                        .children(auto_marks.into_iter().map(|(mark, color)| div().flex_none().text_color(color).child(mark)))
                        // What may be cut off, then what may not.
                        .when(!compact, |row| row.child(div().flex_1().min_w_0().truncate().text_color(muted).child(details.join(" · "))))
                        .when(compact, |row| {
                            row.when(!details.is_empty(), |row| row.child(div().min_w_0().truncate().text_color(muted).child(details.join(" · "))))
                                .children(pr_comments)
                                .children(pr_failed)
                                .children(auto_alarms.into_iter().map(|(mark, color)| div().flex_none().text_color(color).child(mark)))
                                .children(pr_conflicts)
                                .children(clash)
                                .child(div().flex_1())
                        })
                        .when_some(ticket.clone().filter(|_| key_right), |row, ticket| row.child(ticket_chip(ticket)))
                        .when(!fixed.is_empty() && !branched, |row| row.child(div().flex_none().max_w(relative(0.6)).truncate().text_color(muted).child(fixed.join(" · "))))
                        .when(branched, |row| {
                            row.child(
                                h_flex()
                                    .flex_none()
                                    .max_w(relative(0.6))
                                    .min_w_0()
                                    .gap(spx(3.))
                                    .text_color(muted)
                                    .child(svg().path("side-icons/git-branch.svg").size(spx(11.)).flex_none().text_color(muted))
                                    .child(div().min_w_0().truncate().child(fixed.join(" · "))),
                            )
                        }),
                )
            } else {
                s.when(density != Density::Compact, |s| {
                let line = || h_flex().pl(spx(18.)).gap_1p5().min_w_0().h(spx(15.)).text_size(spx(11.)).line_height(spx(15.));
                // Comfortable, the links (request, ticket, checks) are a line of their own, cut by nothing.
                let links = pr.is_some() || ticket.is_some() || overlaps.is_some() || !auto_marks.is_empty();
                let chips = |row: Div| {
                    row
                        .when_some(pr, |row, pr| {
                            use crate::pr::{Checks, PrState};
                            let color = match (pr.state, pr.checks) {
                                (PrState::Merged, _) => crate::theme::signals(cx).merged,
                                (PrState::Open, Checks::Passed) => crate::theme::signals(cx).good,
                                (PrState::Open, Checks::Failed) => crate::theme::signals(cx).bad,
                                (PrState::Open, _) => crate::theme::signals(cx).pending,
                                _ => muted,
                            };
                            let url = pr.url.clone();
                            row.child(
                                div()
                                    .id(SharedString::from(format!("pr-{}", pr.url)))
                                    .flex_none()
                                    .text_color(color)
                                    .hover(|s| s.underline())
                                    .child(pr.label())
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click({
                                        let path = path.clone();
                                        cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.open_link(&path, &url, window, cx);
                                        })
                                    }),
                            )
                        })
                        .when_some(ticket.clone().filter(|_| !compact), |row, ticket| row.child(ticket_chip(ticket)))
                        .when_some(overlaps.clone().filter(|_| !compact), |row, overlaps| {
                            // Merges cleanly: told, and quietly. Would conflict: red, those counted.
                            let (alarm, warn) = (crate::theme::signals(cx).bad, crate::theme::signals(cx).pending);
                            let (n, clashing) = (overlaps.files, overlaps.conflicts);
                            let workspace = cx.weak_entity();
                            row.child(
                                h_flex()
                                    .id(SharedString::from(format!("overlap-{}", path.display())))
                                    .flex_none()
                                    .gap_1()
                                    .when_some(clashing.filter(|k| *k > 0), |chip, k| chip.child(div().text_color(alarm).child(format!("⚠ {k}"))))
                                    .when(clashing.is_none_or(|k| k < n), |chip| {
                                        chip.child(div().text_color(if clashing.is_some() { muted } else { warn }).child(format!("⇄ {n}")))
                                    })
                                    .tooltip(move |window, cx| {
                                        let label = |task: &std::path::Path| {
                                            workspace
                                                .upgrade()
                                                .and_then(|w| w.read(cx).find(task).map(|(pi, ti)| w.read(cx).projects[pi].tasks[ti].label()))
                                                .unwrap_or_else(|| task.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                                        };
                                        let tip = overlaps.tip(label);
                                        gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                                    }),
                            )
                        })
                        .children(auto_marks.into_iter().map(|(mark, color)| div().flex_none().text_color(color).child(mark)))
                };
                // What may be cut off, then what may not.
                let tail = |row: Div| {
                    row.child(div().flex_1().min_w_0().truncate().text_color(muted).child(details.join(" · ")))
                        .when(!fixed.is_empty(), |row| row.child(div().flex_none().max_w(relative(0.6)).truncate().text_color(muted).child(fixed.join(" · "))))
                };
                if density == Density::Comfortable {
                    s.child(tail(line())).when(links, |s| s.child(chips(line().mt_0p5())))
                } else {
                    s.child(tail(chips(line())))
                }
                })
            })
            .when_some(needs, |s, message| {
                s.child(div().pl(under).text_xs().truncate().text_color(crate::theme::signals(cx).asks).child(message))
            })
            .when_some(lead, |s, (lead, asks)| {
                s.child(
                    div()
                        .id(SharedString::from(format!("said-{}", path.display())))
                        .pl(under)
                        .pb_0p5()
                        .min_w_0()
                        .text_size(spx(11.))
                        .line_height(spx(15.))
                        .line_clamp(if asks { 2 } else { 3 } + usize::from(density == Density::Comfortable))
                        .text_ellipsis()
                        .text_color(if asks { crate::theme::signals(cx).asks.opacity(0.9) } else { muted.opacity(0.9) })
                        .child(lead),
                )
            })
            // A click on a task, current or not, lands in its agent; with none running, on the tab it was left at.
            .on_click(cx.listener(move |this, _, window, cx| this.show_task(&click_path, window, cx)));
        // A variant keeps its place in its group.
        // Under Paused, in the order last worked in: not where a drop would put it.
        if place == Place::List && !grouped {
            let (dragged, chat) = (self.sidebar.chat_dragged.clone(), project.chats);
            row = row
                .on_drag(DraggedRow::Task { project: pi, at: ti, path: path.clone(), name: label }, move |row, _, window, cx| {
                    // A chat's drag shows the spaces it can go to.
                    dragged.set(chat);
                    window.refresh();
                    cx.new(|_| row.clone())
                })
                // Dragged down, a task goes after the one it is dropped on;
                // up, before it: either way to where the line shows.
                .drag_over::<DraggedRow>(move |s, row, _, cx| match row {
                    DraggedRow::Task { project, at, .. } if *project == pi && *at < ti => s.border_b_2().border_color(cx.theme().primary),
                    DraggedRow::Task { project, .. } if *project == pi => s.border_t_2().border_color(cx.theme().primary),
                    _ => s,
                })
                .on_drop(cx.listener(move |this, row: &DraggedRow, _, cx| {
                    if let DraggedRow::Task { project, path, .. } = row
                        && let (Some((_, from)), Some((_, to))) = (this.find(path), this.find(&drop_path))
                    {
                        this.move_task(path, *project, Some(if from < to { to + 1 } else { to }), cx);
                    }
                }));
        }
        // Under the row, how full the agent's context is: yellow when it
        // will soon be squeezed, red when that is about to happen.
        // What the row leaves out, when the pointer rests on the task: its
        // branch, and what its agent has used.
        let mut told = format!("⎇ {whole_branch}");
        if !t.memo.is_empty() {
            told.push_str(&format!("\n\n{}\n", t.memo));
        }
        // What a compact card leaves out of itself.
        if compact {
            if unpushed > 0 {
                told.push_str(&format!("\n↑ {unpushed} commit{} not pushed", if unpushed == 1 { "" } else { "s" }));
            }
            if changes > 0 {
                told.push_str(&format!("\n{changes} file{} with uncommitted changes", if changes == 1 { "" } else { "s" }));
            }
            if let Some(overlaps) = &overlaps {
                let n = overlaps.files;
                told.push_str(&format!("\n⇄ {n} file{} changed in other tasks too", if n == 1 { "" } else { "s" }));
                if let Some(k) = overlaps.conflicts.filter(|k| *k > 0) {
                    told.push_str(&format!(", {k} of them would conflict"));
                }
            }
        }
        if let Some(profile) = &profile {
            told.push_str(&format!("\nAgent: {}", profile.name));
        }
        if guessed {
            told.push_str("\nIts status is guessed from its terminal: this agent does not report it.");
        }
        if let Some((_, usage)) = self.used.usage.get(&path).filter(|(_, usage)| usage.context > 0) {
            let window = match usage.window() {
                1_000_000 => "1M".to_string(),
                w => crate::usage::tokens(w),
            };
            told.push_str(&format!(
                "\nContext {:.0}% full: {} of {window} tokens{}\nThis session: {} tokens{} · last 24 hours: {}",
                fill * 100.,
                crate::usage::tokens(usage.context),
                if usage.window_told() { "" } else { " (the window guessed from the model)" },
                crate::usage::tokens(usage.spent()),
                usage.cost.map(|usd| format!(", ≈ ${usd:.2}")).unwrap_or_default(),
                crate::usage::tokens(usage.recent)
            ));
        }
        // Its reviewer's runs: agent runs of their own, paid as any.
        if let Some(reviews) = t.live.view.as_ref().and_then(|view| view.read(cx).reviews_told()) {
            told.push_str(&format!("\n{reviews}"));
        }
        if t.last_active > 0 {
            told.push_str(&format!("\nLast active {}", crate::local_time::full(t.last_active)));
        }
        // Its last words, the start of them: a whole answer would cover the window.
        if let Some(said) = said {
            told.push_str("\n\n");
            let lines: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).take(8).collect();
            let mut short: String = lines.join("\n").chars().take(400).collect();
            if short.len() < said.trim().len() {
                short.push('…');
            }
            told.push_str(&short);
        }
        let (pressed, left) = (path.clone(), path.clone());
        row = row
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| {
                this.sidebar.menu_on = Some(pressed.clone());
                cx.notify();
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !hovered && this.sidebar.menu_on.as_ref() == Some(&left) {
                    this.sidebar.menu_on = None;
                    cx.notify();
                }
            }));
        if self.sidebar.menu_on.as_ref() != Some(&path) {
            row = row.tooltip(move |window, cx| {
                let told = told.clone();
                gpui_kit::component::tooltip::Tooltip::element(move |_, _| div().max_w(px(420.)).child(told.clone())).build(window, cx)
            });
        }
        row.test_support().context_menu(menu).into_any_element()
    }
}

impl Workspace {
    /// A line under a task for a task its agent started in another project:
    /// that project and task, its agent's state; a click goes there, to its
    /// space when it is another.
    pub(super) fn render_elsewhere(&self, bi: usize, bt: usize, cx: &mut Context<Self>) -> AnyElement {
        let (project, t) = (&self.projects[bi], &self.projects[bi].tasks[bt]);
        let muted = cx.theme().muted_foreground;
        let status = t.live.view.as_ref().and_then(|v| task::status_glyph(&v.read(cx).agent.status, cx));
        let (glyph, color) = status.unwrap_or(("", muted));
        let path = t.path.clone();
        let cards = crate::style::look().cards;
        h_flex()
            .id(SharedString::from(format!("elsewhere-{}", path.display())))
            .test_support()
            .when(cards, |s| s.mx(air_inset(cx)).rounded(px(AIR_RADIUS)))
            .pl(spx(26.))
            .pr_3()
            .py_0p5()
            .gap_2()
            .min_w_0()
            .items_center()
            .cursor_pointer()
            .hover(|s| s.bg(cx.theme().accent.opacity(0.6)))
            .child(div().flex_none().w(spx(10.)).text_xs().text_color(color).child(glyph))
            .child(div().flex_1().min_w_0().truncate().text_size(spx(12.)).line_height(spx(17.)).child(format!("→ {}: {}", project.name, t.label())))
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("A task its agent started in another project").build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.go_to_task_anywhere(&path, window, cx)))
            .into_any_element()
    }
}
