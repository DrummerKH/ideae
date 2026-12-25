//! The sidebar drawn as a narrow rail: a row per task, the one under the pointer shown whole, the whole
//! sidebar open over the task from it.

use super::*;

impl Workspace {
    /// The divider dragged, and let go when `done`: narrower than a sidebar
    /// goes it is a rail, wider than a rail goes the sidebar, at once.
    pub(crate) fn sidebar_dragged(&mut self, width: Pixels, done: bool, cx: &mut Context<Self>) {
        let was = self.sidebar.sidebar_rail;
        if self.sidebar.sidebar_rail && width > RAIL_MAX {
            self.sidebar.sidebar_rail = false;
        } else if !self.sidebar.sidebar_rail && width < RAIL_BELOW {
            self.sidebar.sidebar_rail = true;
        }
        if was != self.sidebar.sidebar_rail {
            self.rail_dismiss(cx);
        }
        if self.sidebar.sidebar_rail {
            self.sidebar.rail_width = width.clamp(RAIL_MIN, RAIL_MAX);
        } else {
            self.sidebar.sidebar_width = width;
        }
        if done {
            self.save_later(cx);
        }
        if done || was != self.sidebar.sidebar_rail {
            cx.notify();
        }
    }

    /// The sidebar as a rail when it was dragged that narrow, and while
    /// presenting: the tasks are there, their names are not.
    pub fn sidebar_is_rail(&self) -> bool {
        self.sidebar.sidebar_rail || (self.is_presenting() && crate::state::with_settings(|s| s.present_rail))
    }

    /// Opens or closes the whole sidebar over the task, after a while: the
    /// pointer that crosses the rail, or clicks a task on it, opens
    /// nothing, and one that slips off the edge for an instant closes nothing.
    pub fn peek_sidebar(&mut self, open: bool, window: &Window, cx: &mut Context<Self>) {
        self.sidebar.peek_hovered = open;
        // Not closed under a search being typed.
        let searching = !open && self.sidebar_search().read(cx).focus_handle(cx).is_focused(window);
        let rest = crate::state::with_settings(|s| s.rail_open_ms);
        // Set never to open: the rail alone, for going from task to task.
        if open == self.sidebar.sidebar_peek || searching || (open && rest == 0) {
            self.sidebar.peek_wait = Task::ready(());
            return;
        }
        // A while on the rail before it opens: until then the rail is for
        // going from task to task, and nothing moves under the pointer.
        let wait = std::time::Duration::from_millis(if open { u64::from(rest) } else { 300 });
        self.sidebar.peek_wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // A row's menu is drawn over the task, not over the sidebar: the pointer on it has
            // not left, and the sidebar going would take the menu with it. Waited out, for a
            // while at most; then it goes unless the pointer is back.
            if !open && menu_waited_out(cx).await && this.read_with(cx, |this, _| this.sidebar.peek_hovered).unwrap_or(false) {
                return;
            }
            // A menu of the rail is up: it is what was asked for, not the sidebar.
            if open && gpui_kit::component::menu::context_menu_open() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.sidebar.sidebar_peek = open;
                cx.notify();
            });
        });
    }

    /// The rail: a mark for each task that is shown, the one in hand lit,
    /// and how its agent is and how full its context.
    pub fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.sidebar.rail_geom.drawn.set(false);
        let muted = cx.theme().muted_foreground;
        let dialed = crate::state::with_settings(|s| s.context_dial);
        // The top's buttons stay; under them the rows scroll, as many projects as a laptop's height does not hold.
        let mut top: Option<AnyElement> = None;
        let mut rail = v_flex().id("sidebar-rail-rows").w_full().items_center().pb_2().gap_0p5();
        // As the list has them, above the projects: what waits for you, then what is starred.
        let small = self.rail_px(10., 11., cx);
        let heading = move |name: &'static str, color: Hsla| div().w_full().px_2().pt_1().text_size(small).font_weight(FontWeight::SEMIBOLD).text_color(color).child(name);
        let waiting = self.active_rows(cx);
        let proposals: Vec<_> = self.proposals().into_iter().filter(|p| self.find(&p.1).is_some_and(|(pi, ti)| self.shows(pi, ti))).collect();
        // What the sidebar's top has, in a row: the search (Recent tasks, which finds any), fold, ⋯, a project.
        if !self.is_presenting() {
            let mark = self.rail_px(14., 15., cx);
            let icon = move |name: &str| svg().path(SharedString::from(format!("side-icons/{name}.svg"))).size(mark).text_color(muted);
            top = Some(

                h_flex()
                    .w_full()
                    .px_1()
                    .pb_1()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("rail-search")
                            .xsmall()
                            .ghost()
                            .child(icon("search"))
                            .tooltip(format!("Find a task: Recent tasks ({})", crate::keymap::label("recent")))
                            .on_click(cx.listener(|this, _, window, cx| this.recent_tasks(window, cx))),
                    )
                    .child(
                        Button::new("rail-fold")
                            .xsmall()
                            .ghost()
                            .child(icon("chevrons-down-up"))
                            .tooltip("Fold the projects where nothing is at work; again, unfold all")
                            .on_click(cx.listener(|this, _, _, cx| this.fold_idle_projects(cx))),
                    )
                    .child(self.view_button("rail-view", cx))
                    .child(
                        Button::new("rail-add-project")
                            .xsmall()
                            .ghost()
                            .child(icon("folder-plus"))
                            .tooltip("Add a project")
                            .on_click(cx.listener(|this, _, window, cx| this.add_project_dialog(window, cx))),
                    )
                    .into_any_element(),
            );
        }
        if !waiting.is_empty() || !proposals.is_empty() {
            rail = rail.child(heading("NEEDS YOU", crate::theme::signals(cx).asks));
            // A task an agent proposes: its title; a click brings the list, where it is started or declined.
            for (id, parent, title, _) in proposals {
                let by = self.entry(&parent).map(|t| t.label()).unwrap_or_default();
                let told: SharedString = format!("{title}\nproposed by {by}: Start or Decline in the list").into();
                rail = rail.child(
                    v_flex()
                        .id(SharedString::from(format!("rail-proposal-{id}")))
                        .test_support()
                        .w_full()
                        .px_2()
                        .py_0p5()
                        .cursor_pointer()
                        .border_l_4()
                        .border_color(crate::theme::signals(cx).asks)
                        .hover(|row| row.bg(cx.theme().accent.opacity(0.6)))
                        .child(h_flex().w_full().gap_1().child(div().w(self.rail_px(10., 11., cx)).flex_none().text_xs().text_color(muted).child("+")).child(div().flex_1().min_w_0().truncate().text_size(self.rail_px(12., 13., cx)).child(title)))
                        .child(div().w_full().pl(self.rail_px(14., 15., cx)).text_size(self.rail_px(10., 11., cx)).line_height(self.rail_px(12., 14., cx)).text_color(muted).truncate().child("proposed"))
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(told.clone()).build(window, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar.peek_wait = Task::ready(());
                            this.sidebar.sidebar_peek = true;
                            cx.notify();
                        })),
                );
            }
            for &(pi, ti) in &waiting {
                rail = rail.child(self.render_rail_row(pi, ti, "waiting", dialed, cx));
                rail = self.render_rail_questions(rail, pi, ti, QuestionRows::Needed, "waiting", cx);
            }
        }
        let starred: Vec<(usize, usize)> = self
            .projects
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| p.tasks.iter().enumerate().filter(|(_, t)| t.starred && t.live.side.is_none()).map(move |(ti, _)| (pi, ti)))
            .filter(|&(pi, ti)| self.shows(pi, ti) && !waiting.contains(&(pi, ti)))
            .collect();
        if !starred.is_empty() {
            rail = rail.child(heading("STARRED", muted));
            for (pi, ti) in starred {
                rail = rail.child(self.render_rail_row(pi, ti, "starred", dialed, cx));
            }
        }
        for (pi, project) in self.projects.iter().enumerate() {
            let tasks: Vec<usize> = (0..project.tasks.len()).filter(|&ti| self.shows(pi, ti) && project.tasks[ti].live.side.is_none()).collect();
            if tasks.is_empty() {
                continue;
            }
            // As in the list: a folded project is its name, its paused tasks wait out of the way
            // unless its Paused line is open there.
            let folded = project.collapsed;
            let paused_open = self.sidebar.open_paused.contains(&project.path);
            let tasks: Vec<usize> = if folded {
                Vec::new()
            } else {
                let waiting = self.under_paused(pi);
                tasks.into_iter().filter(|ti| paused_open || !waiting.contains(ti) || self.active.as_deref() == Some(project.tasks[*ti].path.as_path())).collect()
            };
            let running = project.tasks.iter().filter(|t| t.live.view.as_ref().is_some_and(|v| v.read(cx).runs_own_agent())).count();
            // A name is cut where the rail ends, not after so many letters. Under the pointer the project's
            // archived tasks and its + are over the name's end, and a right click has its menu, as in the list:
            // a task is made and a project seen to without the sidebar opening.
            let (menu, this) = (self.project_menu(pi), cx.weak_entity());
            let (menu_a, this_a) = (menu.clone(), this.clone());
            let group = SharedString::from(format!("rail-project-{pi}"));
            let presenting = self.is_presenting();
            rail = rail.child(
                h_flex()
                    .id(("rail-project", pi))
                    .group(group.clone())
                    .relative()
                    .w_full()
                    .px_2()
                    .map(|head| match density() {
                        Density::Compact => head.pt_0p5(),
                        Density::Default => head.pt_1(),
                        Density::Comfortable => head.pt_2(),
                    })
                    .text_size(self.rail_px(10., 11., cx))
                    .text_color(muted)
                    .cursor_pointer()
                    .child(div().flex_1().min_w_0().truncate().child(project.name.clone()))
                    // Folded: how many run in it, and the mark that it opens.
                    .when(folded, |head| head.child(div().flex_none().pl_0p5().child(if running > 0 { format!("{running}▸") } else { "▸".into() })))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.rail_hover(RailKey::Project(pi), *hovered, cx)))
                    .when(self.rail_shows(RailKey::Project(pi)), |head| head.child(drawn_at(self.sidebar.rail_geom.row_setter())))
                    .children(self.rail_flyout(RailKey::Project(pi), cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.projects[pi].collapsed = !this.projects[pi].collapsed;
                        this.save_later(cx);
                        cx.notify();
                    }))
                    .when(!presenting, |head| {
                        head.child(
                            h_flex()
                                .absolute()
                                .right_0()
                                .top_0()
                                .bottom_0()
                                .pl_1()
                                .bg(cx.theme().background)
                                .invisible()
                                .group_hover(group, |buttons| buttons.visible())
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    Button::new(SharedString::from(format!("rail-archived-{pi}")))
                                        .xsmall()
                                        .ghost()
                                        .child(svg().path("side-icons/history.svg").size(self.rail_px(13., 14., cx)).text_color(muted))
                                        .tooltip("Archived tasks of the project")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.archived_dialog(Some(pi), window, cx)
                                        })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!("rail-add-{pi}")))
                                        .xsmall()
                                        .ghost()
                                        .child(svg().path("side-icons/plus.svg").size(self.rail_px(14., 15., cx)).text_color(muted))
                                        .dropdown_menu(move |m, _, _| menu_a(m, this_a.clone())),
                                ),
                        )
                    })
                    .context_menu(move |m, _, _| menu(m, this.clone())),
            );
            for ti in tasks {
                rail = rail.child(self.render_rail_row(pi, ti, "project", dialed, cx));
                rail = self.render_rail_questions(rail, pi, ti, QuestionRows::All, "project", cx);
                for row in self.kept_rows(pi, ti, true, cx) {
                    rail = rail.child(row);
                }
            }
        }
        // Its row not drawn (paused, archived, folded away, gone with a search): no whole of it either.
        if self.sidebar.rail_flyout.is_some() && !self.sidebar.rail_geom.drawn.get() {
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.sidebar.rail_flyout.is_some() && !this.sidebar.rail_geom.drawn.get() {
                        this.rail_dismiss(cx);
                    }
                });
            });
        }
        // Not the whole sidebar over the task for a pointer that rests: the row under it grows, as a dock's icon does.
        // Air: the sidebar's zoom, as the sidebar has it.
        let factor = if crate::style::look().cards { crate::zoom::sidebar_factor(cx) } else { 1. };
        crate::zoom::rem_scaled(factor, v_flex()
            .id("sidebar-rail")
            .child(self.rail_listener(cx))
            .test_support()
            .size_full()
            .pt_2()
            .border_r_1()
            .border_color(cx.theme().border)
            .children(top)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id("sidebar-rail-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.sidebar.rail_scroll)
                            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| this.rail_scrolled(cx)))
                            .child(rail),
                    )
                    .child(gpui_kit::component::scroll::Scrollbar::vertical(&self.sidebar.rail_scroll)),
            ))
    }

    /// A size in the rail: Classic's own pixels; Air's as its cards have them (a title 13, a line under it 11),
    /// with the sidebar's zoom, as the sidebar has it.
    pub(crate) fn rail_px(&self, classic: f32, air: f32, cx: &App) -> Pixels {
        match crate::style::look().cards {
            true => px(air * crate::zoom::sidebar_factor(cx)),
            false => px(classic),
        }
    }

    /// What a row of the rail is of: its key holds places in lists, which
    /// move as tasks pause, are archived or sorted; a whole shown for one
    /// is never drawn for another that took its place.
    fn rail_key_path(&self, key: RailKey) -> Option<&std::path::Path> {
        match key {
            RailKey::Task(pi, ti, _) => self.projects.get(pi)?.tasks.get(ti).map(|t| t.path.as_path()),
            RailKey::Project(pi) => self.projects.get(pi).map(|p| p.path.as_path()),
        }
    }

    fn rail_shows(&self, key: RailKey) -> bool {
        self.sidebar.rail_flyout == Some(key) && self.rail_key_path(key) == self.sidebar.rail_flyout_of.as_deref()
    }

    /// A row's whole shown, or none; where the last one was is forgotten.
    fn rail_show(&mut self, key: Option<RailKey>, cx: &mut Context<Self>) {
        self.sidebar.rail_flyout_of = key.and_then(|k| self.rail_key_path(k).map(std::path::Path::to_path_buf));
        if self.sidebar.rail_flyout != key {
            self.sidebar.rail_geom.row.set(None);
            self.sidebar.rail_geom.whole.set(None);
        }
        self.sidebar.rail_flyout = key;
        self.sidebar.rail_geom.shown.set(key.is_some());
        // Shown for a row under the pointer: on it until a move says otherwise.
        self.sidebar.rail_geom.inside.set(key.is_some());
        cx.notify();
    }

    /// No whole, and none coming: the pointer went out of the window, a
    /// click landed elsewhere, the rail scrolled or stopped being one.
    pub(crate) fn rail_dismiss(&mut self, cx: &mut Context<Self>) {
        self.sidebar.rail_flyout_wait = Task::ready(());
        self.sidebar.rail_flyout_coming = None;
        if self.sidebar.rail_flyout.is_some() {
            self.rail_show(None, cx);
        }
    }

    /// The pointer on a row of the rail: the row is shown whole at once
    /// when another was (going down the rail), else after a moment, so a
    /// pointer passing by brings nothing. Off the row that was to come, it
    /// does not; off the one shown is told by where the pointer is
    /// (`rail_pointer`), not by the row: a row gone from under it, as when a
    /// dialog opens, never says it was left.
    pub(crate) fn rail_hover(&mut self, key: RailKey, on: bool, cx: &mut Context<Self>) {
        if on {
            self.sidebar.rail_hovered = Some(key);
        } else if self.sidebar.rail_hovered == Some(key) {
            self.sidebar.rail_hovered = None;
        }
        // Scrolling: rows pass under the pointer; the one it rests on is shown when the rail stops.
        if self.sidebar.rail_scrolling {
            return;
        }
        if !on {
            if self.sidebar.rail_flyout_coming == Some(key) {
                self.sidebar.rail_flyout_coming = None;
                self.sidebar.rail_flyout_wait = Task::ready(());
            }
            return;
        }
        if self.rail_shows(key) {
            self.sidebar.rail_flyout_wait = Task::ready(());
            return;
        }
        if self.sidebar.rail_flyout.is_some() {
            self.sidebar.rail_flyout_wait = Task::ready(());
            self.sidebar.rail_flyout_coming = None;
            self.rail_show(Some(key), cx);
            return;
        }
        self.sidebar.rail_flyout_coming = Some(key);
        self.sidebar.rail_flyout_wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
            let _ = this.update(cx, |this, cx| {
                this.sidebar.rail_flyout_coming = None;
                this.rail_show(Some(key), cx);
            });
        });
    }

    /// The rail scrolled (a wheel, two fingers on a touchpad): the row goes
    /// from under a pointer that has not moved, so its whole goes too; the
    /// row the pointer is on when the scrolling stops is shown then.
    fn rail_scrolled(&mut self, cx: &mut Context<Self>) {
        self.rail_dismiss(cx);
        self.sidebar.rail_scrolling = true;
        self.sidebar.rail_flyout_wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(350)).await;
            let _ = this.update(cx, |this, cx| {
                this.sidebar.rail_scrolling = false;
                if let Some(key) = this.sidebar.rail_hovered {
                    this.rail_show(Some(key), cx);
                }
            });
        });
    }

    /// The pointer moved on or off the shown row and its whole: off both
    /// for a moment (the way from one to the other is short) and no menu
    /// up, the whole is gone. Where the pointer is then decides, not where
    /// it was when it left: a menu chosen from, it may be back.
    fn rail_pointer(&mut self, inside: bool, cx: &mut Context<Self>) {
        if self.sidebar.rail_flyout.is_none() || self.sidebar.rail_flyout_coming.is_some() {
            return;
        }
        if inside {
            self.sidebar.rail_flyout_wait = Task::ready(());
            return;
        }
        self.sidebar.rail_flyout_wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(180)).await;
            menu_waited_out(cx).await;
            let _ = this.update(cx, |this, cx| {
                if !this.sidebar.rail_geom.holds() {
                    this.rail_show(None, cx);
                }
            });
        });
    }

    /// The rail's ear for the pointer, wherever it is in the window, while a
    /// row is shown whole: listened to as events go down, before a menu or
    /// a dialog over the rail can keep one to itself.
    fn rail_listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (geom, this) = (self.sidebar.rail_geom.clone(), cx.weak_entity());
        canvas(|_, _, _| {}, move |_, _, window, _| {
            let moved = {
                let (geom, this) = (geom.clone(), this.clone());
                move |at: Option<Point<Pixels>>, cx: &mut App| {
                    geom.at.set(at);
                    if !geom.shown.get() {
                        return;
                    }
                    let inside = geom.holds();
                    if geom.inside.replace(inside) != inside {
                        let _ = this.update(cx, |w, cx| w.rail_pointer(inside, cx));
                    }
                }
            };
            window.on_mouse_event({
                let moved = moved.clone();
                move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() {
                        moved(Some(e.position), cx);
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                if phase.capture() {
                    moved(None, cx);
                }
            });
            // A click away from it: done with it, unless it is in a menu (one of its own, or chosen from).
            window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                if !phase.capture() || !geom.shown.get() || gpui_kit::component::menu::context_menu_open() {
                    return;
                }
                geom.at.set(Some(e.position));
                if !geom.holds() {
                    let _ = this.update(cx, |w, cx| w.rail_dismiss(cx));
                }
            });
        })
        .absolute()
        .size_0()
    }

    /// The row of the list for a row of the rail, over the task at its
    /// place: all of its title, what goes on, its links, its menu.
    fn rail_flyout(&self, key: RailKey, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.rail_shows(key) {
            return None;
        }
        self.sidebar.rail_geom.drawn.set(true);
        WHOLE_ROWS.with(|w| w.set(true));
        let whole = match key {
            RailKey::Task(pi, ti, section) => self.render_task(pi, ti, if section == "waiting" { Place::Front } else { Place::List }, cx),
            RailKey::Project(pi) => self.render_project(pi, true, true, cx),
        };
        WHOLE_ROWS.with(|w| w.set(false));
        let width = px(320.);
        let cards = crate::style::look().cards;
        let geom = self.sidebar.rail_geom.clone();
        // Beside the rail at the row's height, not over it: the rest of the rail stays under the pointer.
        Some(
            div().absolute().top_0().left_full().child(deferred(
                anchored().snap_to_window_with_margin(px(4.)).child(
                    div()
                        .id("rail-flyout")
                        .test_support()
                        .w(width)
                        // Air: the card itself comes out, its plaque alone: no frame, no shadow (on a dark ground a
                        // shadow reads as a frame, heavier below); Classic: its row in a frame.
                        .map(|d| match cards {
                            // The ground of a row under the pointer: the card's own when it is lit.
                            true => d.rounded(px(AIR_RADIUS)).bg(cx.theme().popover).child(div().absolute().inset_0().bg(cx.theme().accent.opacity(0.5))),
                            false => d.bg(cx.theme().background).border_1().border_color(cx.theme().border).rounded_md().shadow_lg(),
                        })
                        .overflow_hidden()
                        .occlude()
                        .child(drawn_at(move |bounds, _, _| geom.whole.set(Some(bounds))))
                        // Air: a task's card keeps the room it has in a block (at its sides, above it) here too: taken back.
                        .child(match (cards, key) {
                            (true, RailKey::Task(..)) => div().mx(px(-f32::from(air_inset(cx)))).mt(spx(-AIR_CARD_GAP)).child(whole).into_any_element(),
                            _ => whole,
                        }),
                ),
            )
            .with_priority(1))
            .into_any_element(),
        )
    }

    /// A task's open questions in the rail: its mark, what it does, as much
    /// of its name as there is room for; all of it in the tooltip.
    fn render_rail_questions(&self, mut rail: Stateful<Div>, pi: usize, ti: usize, rows: QuestionRows, section: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.projects[pi].tasks[ti];
        let muted = cx.theme().muted_foreground;
        let in_hand = self.active.as_deref() == Some(t.path.as_path());
        let front = t.live.view.as_ref().filter(|_| in_hand).map_or_else(Vec::new, |v| v.read(cx).questions_in_front());
        let focused = self.front_row(pi, ti, cx);
        for q in t.questions.iter().filter(|q| q.closed == 0) {
            let n = q.id;
            let QuestionFacts { asks, glyph, state, .. } = self.question_facts(pi, ti, q, cx);
            if rows == QuestionRows::Needed && !asks && !q.unread {
                continue;
            }
            // Not read yet, its mark says it in the question's color.
            let glyph = glyph.filter(|_| !q.unread);
            let state = state.unwrap_or_default();
            let told: SharedString = match (answer_shown(&q.answer), state.is_empty()) {
                (Some(answer), _) => format!("{}\n\n{answer}", q.title).into(),
                (None, true) => q.title.clone().into(),
                (None, false) => format!("{}\n{state}", q.title).into(),
            };
            let color = if front.contains(&n) { cx.theme().foreground } else { muted };
            let in_hand = focused == Some(crate::task::FrontRow::Question(n));
            let icon = if q.unread { crate::theme::signals(cx).accent } else { muted };
            let path = t.path.clone();
            rail = rail.child(
                h_flex()
                    .id(SharedString::from(format!("rail-question-{section}-{}-{n}", t.path.display())))
                    .test_support()
                    .w_full()
                    .pl(self.rail_px(12., 13., cx))
                    .pr_1()
                    .gap_1()
                    .items_center()
                    .text_size(self.rail_px(10., 11., cx))
                    .text_color(color)
                    .cursor_pointer()
                    .when(in_hand, |s| s.bg(cx.theme().accent))
                    .hover(|s| s.text_color(cx.theme().foreground))
                    .child(svg().path(if q.asked_by.as_deref() == Some(t.path.as_path()) { Kind::Subagent } else { Kind::Question }.icon()).size(self.rail_px(11., 12., cx)).flex_none().text_color(icon))
                    .children(glyph.map(|(glyph, mark)| div().flex_none().text_color(mark).child(glyph)))
                    .child(div().flex_1().min_w_0().truncate().child(q.title.clone()))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(told.clone()).build(window, cx))
                    .when(q.unread, |row| {
                        let path = t.path.clone();
                        row.on_hover(cx.listener(move |this, on: &bool, _, cx| this.hover_answer(&path, n, *on, cx)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.show_question(&path, n, window, cx)))
                    .context_menu(self.question_menu(&t.path, q, cx)),
            );
        }
        rail
    }

    /// A task's row in the rail. `section`: which part of the rail it is in,
    /// a task being in its project's and in Needs you or Starred as well.
    fn render_rail_row(&self, pi: usize, ti: usize, section: &'static str, dialed: bool, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let project = &self.projects[pi];
                let task = &project.tasks[ti];
                let path = task.path.clone();
                let title = self.task_title(pi, ti, cx);
                let fill = self.used.usage.get(&path).map_or(0., |(_, usage)| usage.fill());
                let in_hand = self.active.as_deref() == Some(path.as_path());
                // Paused: no agent runs for it. Told apart from one that rests, which has the same circle in the list.
                let paused = task.paused();
                let (glyph, unseen) = match &task.live.view {
                    Some(view) => {
                        let view = view.read(cx);
                        (crate::task::status_glyph(&view.agent.status, cx), view.unseen)
                    }
                    None => (None, false),
                };
                // Out of its project's own part of the rail, a task is told whose it is: "main" is in every one.
                let whose: Option<String> = (section != "project").then(|| project.name.chars().take(8).collect());
                let (doing, figures) = (self.rail_doing(pi, ti, cx), self.rail_figures(pi, ti, cx));
                let menu = self.task_menu(pi, ti, cx);
                // Compact, a task is its name; comfortable, its name has two lines and more room around it.
                let density = density();
                let key = RailKey::Task(pi, ti, section);
                let flyout = self.rail_flyout(key, cx);
                // Finished or asking while out of view: the line at its side has the color of that, as in the list.
                let side = match (in_hand, unseen, glyph) {
                    (true, ..) => cx.theme().primary,
                    (false, true, Some((_, color))) => color,
                    _ => transparent_black(),
                };
                (
                    v_flex()
                        .id(SharedString::from(format!("rail-{section}-{}", path.display())))
                        .test_support()
                        .w_full()
                        .px_2()
                        .map(|row| match density {
                            Density::Compact => row.py_px(),
                            Density::Default => row.py_0p5(),
                            Density::Comfortable => row.py_1(),
                        })
                        .cursor_pointer()
                        .border_l_4()
                        .border_color(side)
                        .when(in_hand && self.front_row(pi, ti, cx) == Some(crate::task::FrontRow::Own), |row| row.bg(cx.theme().accent))
                        .hover(|row| row.bg(cx.theme().accent.opacity(0.6)))
                        .child(
                            h_flex()
                                .w_full()
                                .gap_1()
                                // Paused, no mark: its name in grey says it, as in the list.
                                .child(div().w(self.rail_px(10., 11., cx)).flex_none().text_xs().map(|mark| match (glyph, paused) {
                                    (Some((glyph, color)), _) => mark.text_color(color).child(glyph),
                                    (None, true) => mark,
                                    (None, false) => mark.text_color(muted).child("○"),
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .map(|name| if density == Density::Comfortable { name.line_clamp(2).text_ellipsis() } else { name.truncate() })
                                        .text_size(self.rail_px(12., 13., cx))
                                        .when(paused, |name| name.text_color(muted))
                                        .when(unseen, |name| name.font_weight(FontWeight::SEMIBOLD))
                                        .child(title),
                                )
                                .when(dialed && fill > 0., |row| row.child(context_dial(fill, self.rail_px(12., 13., cx), cx))),
                        )
                        // What goes on in it, in a line of its own: the one thing most worth knowing, all the width its.
                        .when(density != Density::Compact && (doing.is_some() || whose.is_some()), |row| {
                            row.child(
                                h_flex()
                                    .w_full()
                                    .pl(self.rail_px(14., 15., cx))
                                    .gap_1()
                                    .text_size(self.rail_px(10., 11., cx))
                                    .line_height(self.rail_px(12., 14., cx))
                                    .text_color(muted)
                                    .when_some(whose, |line, whose| line.child(div().flex_none().child(whose)))
                                    .when_some(doing, |line, (doing, color)| line.child(div().flex_1().min_w_0().truncate().text_color(color.unwrap_or(muted)).child(doing))),
                            )
                        })
                        // Its figures in another: signs and numbers, short enough to be there together.
                        .when(density != Density::Compact && !figures.is_empty(), |row| {
                            row.child(
                                h_flex().w_full().pl(self.rail_px(14., 15., cx)).gap_1p5().overflow_hidden().text_size(self.rail_px(10., 11., cx)).line_height(self.rail_px(12., 14., cx)).children(
                                    figures.into_iter().map(|(figure, color)| div().flex_none().text_color(color.unwrap_or(muted)).child(figure)),
                                ),
                            )
                        })
                        .relative()
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.rail_hover(key, *hovered, cx)))
                        .when(self.rail_shows(key), |row| row.child(drawn_at(self.sidebar.rail_geom.row_setter())))
                        .children(flyout)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // Gone to a task: the rail did its work, and does not open over it.
                            this.sidebar.peek_wait = Task::ready(());
                            this.show_task(&path, window, cx);
                        }))
                        // The task's own menu, as on its row in the list.
                        .context_menu(menu)
                )
                .into_any_element()
    }

    /// What goes on in a task, for the rail's second line: one thing, the
    /// most pressing there is. Being made; asking; its setup or check
    /// failed; what its agent does now; setting up or checking; or how long
    /// ago it last moved.
    pub(crate) fn rail_doing(&self, pi: usize, ti: usize, cx: &App) -> Option<(String, Option<Hsla>)> {
        let task = &self.projects[pi].tasks[ti];
        if let Some(busy) = &task.live.busy {
            return Some((busy.to_string(), None));
        }
        // Paused is told by the sign before the name and its color: of these there can be many, and they keep to one line.
        let view = task.live.view.as_ref()?;
        let view = view.read(cx);
        if matches!(view.agent.status, AgentStatus::NeedsInput(_)) {
            return Some(("asks".into(), Some(crate::theme::signals(cx).asks)));
        }
        let marks = view.auto_marks(cx);
        if let Some((failed, color)) = marks.iter().find(|(mark, _)| mark.starts_with('✗')) {
            return Some((failed.to_string(), Some(*color)));
        }
        if let Some(activity) = view.agent.doing.clone().filter(|_| view.agent.status == AgentStatus::Working) {
            return Some((activity, None));
        }
        if let Some((running, _)) = marks.iter().find(|(mark, _)| mark.ends_with('…')) {
            return Some((running.to_string(), None));
        }
        Some(ago(task.last_active)).filter(|when| !when.is_empty()).map(|when| (when, None))
    }

    /// A task's figures, for the rail's third line: the check passed, files
    /// changed, commits not pushed, services running, review comments, its
    /// pull request, the star.
    pub(crate) fn rail_figures(&self, pi: usize, ti: usize, cx: &App) -> Vec<(String, Option<Hsla>)> {
        let task = &self.projects[pi].tasks[ti];
        let mut figures: Vec<(String, Option<Hsla>)> = Vec::new();
        if let Some(view) = &task.live.view {
            let view = view.read(cx);
            if view.auto_marks(cx).iter().any(|(mark, _)| *mark == "✓ check") {
                figures.push(("✓".into(), Some(crate::theme::signals(cx).good)));
            }
            if let Some((done, all)) = view.plan_progress() {
                figures.push((format!("{done}/{all}"), None));
            }
            let (changes, unpushed, services) = (view.change_count(), view.unpushed(), view.running_services(cx).len());
            if changes > 0 {
                figures.push((format!("±{changes}"), None));
            }
            if unpushed > 0 {
                figures.push((format!("↑{unpushed}"), None));
            }
            if services > 0 {
                figures.push((if services == 1 { "▶".into() } else { format!("▶{services}") }, Some(crate::theme::signals(cx).good)));
            }
        }
        if let Some(pr) = task.live.pr.as_ref().filter(|_| self.projects[pi].values().pull_requests) {
            use crate::pr::{Checks, PrState};
            if pr.open_feedback > 0 {
                figures.push((format!("{} rev", pr.open_feedback), None));
            }
            figures.push(match (pr.state, pr.checks) {
                (PrState::Open, Checks::Passed) => (format!("#{}✓", pr.number), Some(crate::theme::signals(cx).good)),
                (PrState::Open, Checks::Failed) => (format!("#{}✗", pr.number), Some(crate::theme::signals(cx).bad)),
                (PrState::Open, Checks::Pending) => (format!("#{}…", pr.number), None),
                _ => (format!("#{}", pr.number), None),
            });
        }
        if task.starred {
            figures.push(("★".into(), None));
        }
        figures
    }
}

/// The width of the sidebar as a rail, and how narrow the whole one is
/// dragged to become it.
pub const RAIL: Pixels = px(96.);

/// Where the shown row of the rail and its whole are, as last drawn.
#[derive(Default)]
pub(crate) struct RailGeom {
    row: std::cell::Cell<Option<Bounds<Pixels>>>,
    whole: std::cell::Cell<Option<Bounds<Pixels>>>,
    /// Where the pointer was last seen in the window; none once it left it.
    at: std::cell::Cell<Option<Point<Pixels>>>,
    inside: std::cell::Cell<bool>,
    /// A whole is shown, and whether this frame drew it.
    shown: std::cell::Cell<bool>,
    drawn: std::cell::Cell<bool>,
}

impl RailGeom {
    fn row_setter(self: &std::rc::Rc<Self>) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let geom = self.clone();
        move |bounds, _, _| geom.row.set(Some(bounds))
    }

    /// The pointer on the row, its whole or the way between them (the whole
    /// is moved up or down to stay in the window, away from the row's side).
    fn holds(&self) -> bool {
        let Some(at) = self.at.get() else {
            return false;
        };
        match (self.row.get(), self.whole.get()) {
            (Some(row), Some(whole)) => row.union(&whole).contains(&at),
            (row, whole) => row.or(whole).is_some_and(|b| b.contains(&at)),
        }
    }
}

/// Tells where its parent was laid out, as the frame is drawn.
fn drawn_at(f: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(move |bounds, window, cx| f(bounds, window, cx), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

/// How narrow and how wide a rail is dragged: past the widest it is the
/// sidebar; at the narrowest its top's four buttons still fit.
pub const RAIL_MIN: Pixels = px(96.);

pub const RAIL_MAX: Pixels = px(220.);

/// A row of the rail: a task in one of its parts, or a project's name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RailKey {
    Task(usize, usize, &'static str),
    Project(usize),
}

pub const RAIL_BELOW: Pixels = px(120.);
