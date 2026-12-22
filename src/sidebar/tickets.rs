//! The sidebar's Tickets (its model: workspace/tickets_view.rs): the switch
//! over the list, each list a block as a project is, a ticket's row with its
//! sessions under it, a step in, and, opened, its words, its fields and what
//! it does.

use super::*;
use gpui_kit::component::Disableable as _;
use crate::integrations::search::Listed;
use crate::ticket_lists_ui::Editing;
use crate::workspace::tickets_view::{Asked, Session, TicketFold};

/// Where a ticket's row is: in a list of yours (by its place), Starred, With sessions, or found by the search.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Shelf {
    List(usize),
    Starred,
    Working,
    Found,
}

impl std::fmt::Display for Shelf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Shelf::List(li) => write!(f, "{li}"),
            Shelf::Starred => f.write_str("starred"),
            Shelf::Working => f.write_str("working"),
            Shelf::Found => f.write_str("found"),
        }
    }
}

/// Under its ticket, how far a session's card is in from the ticket's (Air), its row (Classic).
pub(super) const UNDER_TICKET: f32 = 26.;

/// A ticket's type: its mark and color; its name is written beside it (a tracker's own icons are behind your token).
fn type_mark(kind: &str) -> (&'static str, fn(&App) -> Hsla) {
    match kind.to_lowercase().as_str() {
        "bug" | "defect" | "incident" => ("side-icons/bug.svg", |cx| cx.theme().red),
        "security" | "vulnerability" => ("side-icons/shield-alert.svg", |cx| cx.theme().red),
        "story" | "feature change" | "user story" => ("side-icons/bookmark.svg", |cx| cx.theme().green),
        "new feature" | "feature" | "improvement" => ("side-icons/square-plus.svg", |cx| cx.theme().green),
        "epic" => ("side-icons/zap.svg", |cx| cx.theme().magenta),
        "refactoring" | "technical debt" | "tech debt" => ("side-icons/wrench.svg", |cx| cx.theme().muted_foreground),
        "manual change" | "change" | "config change" => ("side-icons/pencil.svg", |cx| cx.theme().magenta),
        "question" | "support" => ("side-icons/message-circle-question-mark.svg", |cx| cx.theme().yellow),
        "sub-task" | "subtask" => ("side-icons/list-tree.svg", |cx| cx.theme().cyan),
        _ => ("side-icons/square-check.svg", |cx| cx.theme().blue),
    }
}

/// A priority's arrow and color, its name written after it; the usual one quiet. None for one not known.
fn priority_mark(priority: &str, cx: &App) -> Option<(&'static str, Hsla)> {
    let signals = crate::theme::signals(cx);
    Some(match priority.to_lowercase().as_str() {
        "highest" | "critical" | "blocker" | "urgent" => ("⇈", signals.bad),
        "high" | "major" => ("↑", signals.pending),
        "medium" | "normal" => ("=", cx.theme().muted_foreground),
        "low" | "minor" => ("↓", cx.theme().blue),
        "lowest" | "trivial" => ("⇊", cx.theme().blue),
        _ => return None,
    })
}

/// A session's title under its ticket: without the ticket's key it starts with, which the row above says.
pub(crate) fn without_key(title: &str) -> &str {
    const AFTER: [char; 8] = [' ', ':', '-', '–', '—', '_', ',', '.'];
    let trimmed = title.trim_start();
    let Some(first) = trimmed.split_whitespace().next() else { return title };
    // `DEV-12 Fix`, `DEV-12: Fix`.
    let key = first.trim_end_matches(AFTER);
    if crate::integrations::tickets::key_at_start(key).is_none() {
        return title;
    }
    let rest = trimmed.strip_prefix(key).unwrap_or(trimmed).trim_start_matches(AFTER);
    if rest.trim().is_empty() { title } else { rest }
}

/// Whether a session's title, its key left out, says only its ticket's title again (or the start of it).
fn repeats(rest: &str, ticket: &str) -> bool {
    let (rest, ticket) = (rest.trim().to_lowercase(), ticket.trim().to_lowercase());
    !rest.is_empty() && !ticket.is_empty() && (ticket.starts_with(&rest) || rest.starts_with(&ticket))
}

/// The first lines of a ticket's description, as Jira's wiki text has them:
/// its words, not its headings or marks of blocks, at most `most` lines.
pub(crate) fn opening_lines(text: &str, most: usize) -> Vec<String> {
    const MARKS: [&str; 9] = ["h1. ", "h2. ", "h3. ", "h4. ", "h5. ", "h6. ", "{code", "{noformat", "----"];
    text.lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty() && !MARKS.iter().any(|m| line.starts_with(m)))
        .take(most)
        .map(|line| line.chars().take(300).collect())
        .collect()
}

/// What waits for you in Sessions, told over its tab while Tickets is shown.
fn waiting_told(asking: usize, done: usize) -> String {
    let parts: Vec<String> = [(asking, "asking"), (done, "done")].into_iter().filter(|&(n, _)| n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    format!("Waiting for you in Sessions: {}", parts.join(", "))
}

impl Workspace {
    /// Sessions | Tickets, under the search: Air's two halves of one field, as wide as the projects' blocks;
    /// Classic's tabs.
    pub(super) fn render_view_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cards = crate::style::look().cards;
        let shown = self.tickets.shown;
        let (muted, fg) = (cx.theme().muted_foreground, cx.theme().foreground);
        let tab = |tickets: bool, cx: &mut Context<Self>| {
            let on = tickets == shown;
            let (id, icon, label) = if tickets { ("view-tickets", "side-icons/ticket.svg", "Tickets") } else { ("view-projects", "side-icons/messages-square.svg", "Sessions") };
            h_flex()
                .id(id)
                .test_support()
                .h_full()
                .items_center()
                .justify_center()
                .gap(spx(6.))
                .text_size(spx(12.))
                .cursor_pointer()
                .text_color(if on { fg } else { muted })
                .map(|s| match cards {
                    true => s
                        .flex_1()
                        .rounded(px(AIR_RADIUS_SMALL - 1.))
                        .when(on, |s| s.bg(crate::theme::air_head(cx)).font_weight(FontWeight::MEDIUM).border_1().border_color(crate::theme::air_frame(cx)))
                        .when(!on, |s| s.border_1().border_color(transparent_black()).hover(|s| s.text_color(fg))),
                    false => s.px(spx(8.)).border_b_2().border_color(if on { cx.theme().primary } else { transparent_black() }).hover(|s| s.text_color(fg)),
                })
                .when(cards, |s| s.child(svg().path(icon).size(spx(13.)).flex_none().text_color(if on { fg } else { muted })))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.tickets.shown != tickets {
                        this.show_tickets(tickets, window, cx);
                    }
                }))
        };
        // In Tickets, Needs you out of sight: a light on Sessions while something there waits, the color of the most
        // pressing (one asking holds its agent), what in its tooltip.
        let waiting = if shown { self.active_rows(cx) } else { Vec::new() };
        let asking = waiting.iter().filter(|&&(pi, ti)| self.task_asks(pi, ti, cx)).count();
        let sessions = tab(false, cx).when(!waiting.is_empty(), |tab| {
            let signals = crate::theme::signals(cx);
            let told = waiting_told(asking, waiting.len() - asking);
            tab.child(div().id("view-projects-waiting").test_support().size(spx(7.)).flex_none().rounded_full().bg(if asking > 0 { signals.asks } else { signals.good }))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(told.clone()).build(window, cx))
        });
        let tabs = [sessions.into_any_element(), tab(true, cx).into_any_element()];
        match cards {
            true => h_flex().flex_none().px(air_inset(cx)).pt(px(2.)).child(
                h_flex()
                    .id("view-switch")
                    .flex_1()
                    .h(px(30.))
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(AIR_RADIUS_SMALL))
                    .border_1()
                    .border_color(crate::theme::air_frame(cx))
                    .bg(fg.opacity(0.03))
                    .children(tabs),
            ),
            false => h_flex().flex_none().h(spx(28.)).px_2().gap(spx(2.)).border_b_1().border_color(cx.theme().border).children(tabs),
        }
    }

    /// Beside Tickets' search, in the projects' buttons' place: ⟳ and a new list; under the pointer, the lists
    /// folded and ⋯ (read again, folded, rows, Settings).
    pub(super) fn ticket_tools(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let reading = self.tickets_reading();
        let folded = self.ticket_lists_folded(cx);
        let this = cx.weak_entity();
        let working = crate::state::with_settings(|s| s.tickets_working);
        let any = crate::state::with_settings(|s| !s.ticket_lists.is_empty());
        let menu = Button::new("tickets-view")
            .xsmall()
            .ghost()
            .child(svg().path("side-icons/ellipsis.svg").size(spx(15.)).text_color(muted))
            .tooltip("The lists: read again, folded, rows, Settings")
            .dropdown_menu(move |menu, window, cx| {
                let now = density();
                let (read, fold, settings, active, export, import) = (this.clone(), this.clone(), this.clone(), this.clone(), this.clone(), this.clone());
                menu.item(PopupMenuItem::new("Read the lists again").disabled(reading).on_click(move |_, window, cx| {
                    let _ = read.update(cx, |w, cx| w.read_ticket_lists(window, cx));
                }))
                .item(PopupMenuItem::new(if folded { "Unfold the lists" } else { "Fold the lists" }).on_click(move |_, _, cx| {
                    let _ = fold.update(cx, |w, cx| w.fold_ticket_lists(cx));
                }))
                .item(PopupMenuItem::new("Export lists…").disabled(!any).on_click(move |_, window, cx| {
                    let _ = export.update(cx, |w, cx| w.export_ticket_lists(None, window, cx));
                }))
                .item(PopupMenuItem::new("Import lists…").on_click(move |_, window, cx| {
                    let _ = import.update(cx, |w, cx| w.import_ticket_lists(window, cx));
                }))
                .separator()
                .item(PopupMenuItem::new("With active sessions").checked(working).on_click(move |_, window, cx| {
                    let _ = active.update(cx, |w, cx| w.show_working_tickets(!working, window, cx));
                }))
                .separator()
                .submenu("Rows", window, cx, move |menu, _, _| rows_menu(menu, now))
                .separator()
                .item(PopupMenuItem::new("Ticket lists in Settings…").on_click(move |_, window, cx| {
                    let _ = settings.update(cx, |w, cx| w.open_settings_at(crate::settings_ui::INTEGRATIONS_PAGE, window, cx));
                }))
            });
        vec![
            div()
                .invisible()
                .group_hover("sidebar-top", |s| s.visible())
                .child(
                    Button::new("tickets-fold")
                        .xsmall()
                        .ghost()
                        .child(svg().path(if folded { "side-icons/chevrons-up-down.svg" } else { "side-icons/chevrons-down-up.svg" }).size(spx(15.)).text_color(muted))
                        .tooltip(if folded { "Unfold the lists" } else { "Fold the lists" })
                        .on_click(cx.listener(|this, _, _, cx| this.fold_ticket_lists(cx))),
                )
                .into_any_element(),
            div().invisible().group_hover("sidebar-top", |s| s.visible()).child(menu).into_any_element(),
            self.read_lists_button("tickets-read".into(), 15., cx).into_any_element(),
            Button::new("ticket-list-new")
                .xsmall()
                .ghost()
                .child(svg().path("side-icons/list-plus.svg").size(spx(16.)).text_color(muted))
                .tooltip("Add a list: its name, its Jira, its query")
                .on_click(cx.listener(|this, _, window, cx| this.ticket_list_dialog(Editing::New, window, cx)))
                .into_any_element(),
        ]
    }

    /// Starred, With sessions, a ticket the search names and your lists, each a block as a project's (Air) or
    /// under a head as a project's (Classic), as last read.
    pub(super) fn render_tickets(&self, mut list: Stateful<Div>, query: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let cards = crate::style::look().cards;
        let muted = cx.theme().muted_foreground;
        let lists = self.ticket_lists();
        let index = self.ticket_sessions();
        let now = crate::state::now();
        let said = |text: String, color: Hsla, cx: &App| div().px(if cards { air_inset(cx) + px(12.) } else { px(12.) }).py(spx(4.)).text_size(spx(12.)).text_color(color).child(text).into_any_element();
        let mut first = true;
        // Starred: each with all its sessions. With active sessions: those at work alone, of the tickets not starred.
        let sessions_of = |key: &str| index.sessions.get(key).map_or(&[][..], Vec::as_slice);
        let working = self.working_tickets(cx);
        let shelves = [
            (Shelf::Starred, TicketFold::Starred, self.starred_keys().into_iter().map(|key| (key, None)).collect::<Vec<_>>()),
            (Shelf::Working, TicketFold::Working, working.into_iter().map(|(key, at)| (key, Some(at))).collect()),
        ];
        for (shelf, fold, keys) in shelves {
            if keys.is_empty() {
                continue;
            }
            let folded = self.ticket_folds(cx).is_folded(&fold);
            let mut rows = Vec::new();
            let mut count = 0;
            for (key, at_work) in keys {
                let (t, integration) = self.ticket_shown(&key);
                if !t.found_by(query) {
                    continue;
                }
                count += 1;
                if !folded {
                    let sessions = at_work.as_deref().unwrap_or_else(|| sessions_of(&key));
                    rows.push(self.render_ticket(shelf, &integration, &t, sessions, now, cx));
                }
            }
            if count == 0 && !query.is_empty() {
                continue;
            }
            let label = match shelf {
                Shelf::Starred => h_flex().gap(spx(6.)).child(div().text_color(STAR).child("★")).child("Starred").into_any_element(),
                _ => div().child("With active sessions").into_any_element(),
            };
            let head = self
                .block_head(SharedString::from(format!("ticket-list-head-{shelf}")), label, Some(count.to_string()), folded, first, cx)
                .test_support()
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_ticket_fold(fold.clone(), cx)))
                .into_any_element();
            list = self.ticket_block(list, SharedString::from(format!("ticket-list-block-{shelf}")), head, rows, folded, first, cx);
            first = false;
        }
        // A ticket the search names by its key or its link, shown nowhere: found in Jira, to open or star.
        let typed = self.sidebar.ticket_search.read(cx).value().trim().to_string();
        if let Some(key) = (!typed.is_empty()).then(|| self.key_searched(&typed, cx)).flatten() {
            let looked_up = self.tickets.looked_up.as_deref() == Some(key.as_str());
            let row = match self.ticket_read(&key) {
                Some((t, integration)) => self.render_ticket(Shelf::Found, &integration, &t, sessions_of(&key), now, cx),
                None if looked_up => match self.ticket_asked(&key) {
                    None | Some(Asked::Reading) => said(format!("Asking Jira for {key}…"), muted, cx),
                    Some(Asked::Unknown) => said(format!("Jira does not know {key}."), muted, cx),
                    Some(Asked::Failed) => said(format!("Jira did not answer for {key}."), crate::theme::signals(cx).bad, cx),
                },
                None => {
                    let key = key.clone();
                    div()
                        .id("tickets-find")
                        .test_support()
                        .cursor_pointer()
                        .px(if cards { air_inset(cx) + px(12.) } else { px(12.) })
                        .py(spx(6.))
                        .text_size(spx(12.))
                        .text_color(cx.theme().link)
                        .hover(|s| s.underline())
                        .child(format!("Find {key} in Jira"))
                        .on_click(cx.listener(move |this, _, window, cx| this.look_up_ticket(&key, window, cx)))
                        .into_any_element()
                }
            };
            let head = self.block_head("ticket-list-head-found".into(), div().child("Not in your lists").into_any_element(), None, false, first, cx).test_support().into_any_element();
            list = self.ticket_block(list, "ticket-list-block-found".into(), head, vec![row], false, first, cx);
            first = false;
        }
        for (li, l) in lists.iter().enumerate() {
            let read = self.tickets.read.get(&(l.integration.clone(), l.asks()));
            let found = read.and_then(|r| r.found.as_ref().ok());
            let tickets: Vec<&Listed> = found.map(|f| f.tickets.iter().filter(|t| t.found_by(query)).collect()).unwrap_or_default();
            let count = found.map(|f| if f.more && query.is_empty() { format!("{}+", tickets.len()) } else { tickets.len().to_string() });
            let folded = self.ticket_folds(cx).lists.contains(&l.name);
            let mut rows: Vec<AnyElement> = Vec::new();
            if !folded {
                match read.map(|r| &r.found) {
                    None => rows.push(said(if self.tickets_reading() { "Reading…".into() } else { "Not read yet.".into() }, muted, cx)),
                    Some(Err(why)) => rows.push(said(why.clone(), crate::theme::signals(cx).bad, cx)),
                    Some(Ok(_)) if tickets.is_empty() => rows.push(said(if query.is_empty() { "None now.".into() } else { "None found.".into() }, muted, cx)),
                    Some(Ok(_)) => {}
                }
                for t in tickets {
                    rows.push(self.render_ticket(Shelf::List(li), &l.integration, t, sessions_of(&t.key), now, cx));
                }
            }
            let head = self.render_list_head(li, lists.len(), &l.name, count, folded, first, cx);
            list = self.ticket_block(list, SharedString::from(format!("ticket-list-block-{li}")), head, rows, folded, first, cx);
            first = false;
        }
        // Dropped below the last list, one goes to the end.
        let end = lists.len();
        list.child(
            div()
                .id("tickets-end")
                .test_support()
                .flex_1()
                .min_h(spx(24.))
                .drag_over::<DraggedRow>(|s, row, _, cx| match row {
                    DraggedRow::List { .. } => s.border_t_2().border_color(cx.theme().primary),
                    _ => s,
                })
                .on_drop(cx.listener(move |this, row: &DraggedRow, _, cx| {
                    if let DraggedRow::List { ix, .. } = row {
                        this.move_ticket_list(*ix, end, cx);
                    }
                })),
        )
    }

    /// ⟳: the lists read again (spinning while they are).
    fn read_lists_button(&self, id: SharedString, size: f32, cx: &mut Context<Self>) -> Button {
        let reading = self.tickets_reading();
        Button::new(id)
            .xsmall()
            .ghost()
            .disabled(reading)
            .child(svg().path(if reading { "side-icons/loader-circle.svg" } else { "side-icons/rotate-cw.svg" }).size(spx(size)).text_color(cx.theme().muted_foreground))
            .tooltip(if reading { "Reading the lists…" } else { "Read the lists again" })
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.read_ticket_lists(window, cx)
            }))
    }

    /// A ticket of Starred or With sessions as last read; till Jira answers, what its task knows of it, and why
    /// there is no more.
    fn ticket_shown(&self, key: &str) -> (Listed, String) {
        if let Some(read) = self.ticket_read(key) {
            return read;
        }
        let mut known = self.ticket_known(key);
        if known.title.is_empty() {
            known.title = match self.ticket_asked(key) {
                Some(Asked::Unknown) => "Jira does not know it".into(),
                Some(Asked::Failed) => "Jira did not answer: read again with ⟳".into(),
                None | Some(Asked::Reading) => "Reading…".into(),
            };
        }
        (known, String::new())
    }

    /// A block of Tickets: Air's card of its head and rows, as a project's; Classic's head over its rows.
    #[allow(clippy::too_many_arguments)]
    fn ticket_block(&self, list: Stateful<Div>, id: SharedString, head: AnyElement, rows: Vec<AnyElement>, folded: bool, first: bool, cx: &App) -> Stateful<Div> {
        if !crate::style::look().cards {
            return list.child(head).children(rows);
        }
        let gap = if first { crate::state::plate_gap() - 4. } else { crate::state::plate_gap() };
        list.child(
            v_flex()
                .id(id)
                .mx(air_inset(cx))
                .mt(px(gap))
                .when(!folded, |s| s.pb(spx(8.)))
                .rounded(px(AIR_RADIUS))
                .border_1()
                .border_color(crate::theme::air_frame(cx))
                .bg(cx.theme().background)
                .child(head)
                .children(rows),
        )
    }

    /// A block's head, as a project's: its chevron (Air) and name, how many it shows.
    fn block_head(&self, id: SharedString, label: AnyElement, count: Option<String>, folded: bool, first: bool, cx: &App) -> Stateful<Div> {
        let cards = crate::style::look().cards;
        let muted = cx.theme().muted_foreground;
        let head_corner = px(AIR_RADIUS - 1.);
        h_flex()
            .id(id)
            .relative()
            .cursor_pointer()
            .text_sm()
            .text_color(muted)
            .map(|s| match cards {
                true => s
                    .pl(spx(12.))
                    .pr(spx(6.))
                    .h(px(AIR_BAR - if folded { 2. } else { 1. }))
                    .gap(spx(8.))
                    .bg(crate::theme::air_head(cx))
                    .rounded_t(head_corner)
                    .map(|s| if folded { s.rounded_b(head_corner) } else { s.border_b_1().border_color(crate::theme::air_frame(cx)).mb(air_inset(cx) - sidebar_px(AIR_CARD_GAP, cx) + px(1.)) })
                    .child(svg().path(if folded { "side-icons/chevron-right.svg" } else { "side-icons/chevron-down.svg" }).size(spx(14.)).flex_none().text_color(cx.theme().foreground))
                    .child(div().flex_1().min_w_0().truncate().text_size(spx(14.)).line_height(spx(20.)).font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground).child(label)),
                false => s
                    .pl_3()
                    .pr_1()
                    .map(|s| match density() {
                        Density::Compact => s.py(px(3.)),
                        Density::Default => s.py_1p5(),
                        Density::Comfortable => s.py(px(9.)),
                    })
                    .bg(project_head_ground(cx))
                    .gap_1()
                    .when(!first, |s| s.border_t_1().border_color(cx.theme().border))
                    .child(div().flex_1().min_w_0().truncate().child(label)),
            })
            .children(count.map(|n| div().flex_none().text_xs().text_color(muted).when(!cards, |s| s.pr_2()).child(n)))
    }

    /// A list's head, as a project's: its name, how many it found; under the pointer ⟳ and its settings.
    #[allow(clippy::too_many_arguments)]
    fn render_list_head(&self, li: usize, lists: usize, name: &str, count: Option<String>, folded: bool, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let cards = crate::style::look().cards;
        let group = SharedString::from(format!("ticket-list-group-{li}"));
        let reading = self.tickets_reading();
        let name_kept = name.to_string();
        self.block_head(SharedString::from(format!("ticket-list-head-{li}")), div().child(name.to_string()).into_any_element(), count, folded, first, cx)
            .test_support()
            .group(group.clone())
            // Over its count's end under the pointer (or while reading), on its head's ground.
            .child(
                h_flex()
                    .absolute()
                    .right_1()
                    .pl_1()
                    .gap_0p5()
                    .invisible()
                    .when(reading, |s| s.visible())
                    .group_hover(group.clone(), |s| s.visible())
                    .map(|b| if cards { b.top_1().bottom_1().rounded(px(AIR_RADIUS - 1.)).bg(crate::theme::air_head(cx)) } else { b.top_0().bottom_0().bg(project_head_ground(cx)) })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().child(self.read_lists_button(SharedString::from(format!("ticket-list-read-{li}")), 14., cx)))
                    .child(
                        div().child(
                            Button::new(SharedString::from(format!("ticket-list-change-{li}")))
                                .xsmall()
                                .ghost()
                                .child(svg().path("side-icons/pencil.svg").size(spx(13.)).text_color(cx.theme().muted_foreground))
                                .tooltip("Change this list: its name, its Jira, its query")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.ticket_list_dialog(Editing::At(li), window, cx)
                                })),
                        ),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_ticket_fold(TicketFold::List(name_kept.clone()), cx)))
            // Dragged as a project is: dropped on another's head, it goes just before it.
            .on_drag(DraggedRow::List { ix: li, name: SharedString::from(name.to_string()) }, |row, _, _, cx| cx.new(|_| row.clone()))
            .drag_over::<DraggedRow>(move |s, row, _, cx| match row {
                DraggedRow::List { ix, .. } if *ix != li => s.border_t_2().border_color(cx.theme().primary),
                _ => s,
            })
            .on_drop(cx.listener(move |this, row: &DraggedRow, _, cx| {
                if let DraggedRow::List { ix, .. } = row {
                    this.move_ticket_list(*ix, li, cx);
                }
            }))
            // Its own menu: changed, moved, exported, removed.
            .context_menu({
                let (this, last) = (cx.weak_entity(), lists.saturating_sub(1));
                move |menu, _, _| {
                    let (change, up, down, share, remove) = (this.clone(), this.clone(), this.clone(), this.clone(), this.clone());
                    menu.item(PopupMenuItem::new("Change…").on_click(move |_, window, cx| {
                        let _ = change.update(cx, |w, cx| w.ticket_list_dialog(Editing::At(li), window, cx));
                    }))
                    .item(PopupMenuItem::new("Move up").disabled(li == 0).on_click(move |_, _, cx| {
                        let _ = up.update(cx, |w, cx| w.move_ticket_list(li, li.wrapping_sub(1), cx));
                    }))
                    .item(PopupMenuItem::new("Move down").disabled(li >= last).on_click(move |_, _, cx| {
                        let _ = down.update(cx, |w, cx| w.move_ticket_list(li, li + 2, cx));
                    }))
                    .item(PopupMenuItem::new("Export list").on_click(move |_, window, cx| {
                        let _ = share.update(cx, |w, cx| w.export_ticket_lists(Some(li), window, cx));
                    }))
                    .separator()
                    .item(PopupMenuItem::new("Remove…").on_click(move |_, window, cx| {
                        let _ = remove.update(cx, |w, cx| w.remove_ticket_list(li, window, cx));
                    }))
                }
            })
            .into_any_element()
    }

    /// A session's name under its ticket: its title without the key; its kind's (Task, Question, Review) when
    /// that only says the ticket's title again, as a task named from its ticket does.
    pub(super) fn session_name(&self, title: &str, keys: &[String], kind: &str) -> String {
        let rest = without_key(title);
        match keys.iter().filter_map(|key| self.listed_title(key)).any(|ticket| repeats(rest, ticket)) {
            true => kind.to_string(),
            false => rest.to_string(),
        }
    }

    /// A ticket's row (its type's mark, key, title, status, how long in it, priority) and under it `sessions` (With
    /// sessions': those at work) and its archived ones' line (not in With sessions); opened, its description and
    /// what it does.
    fn render_ticket(&self, shelf: Shelf, integration: &str, t: &Listed, sessions: &[Session], now: u64, cx: &mut Context<Self>) -> AnyElement {
        let cards = crate::style::look().cards;
        let muted = cx.theme().muted_foreground;
        let open = self.tickets.open.as_deref() == Some(t.key.as_str());
        let marked = open && self.tickets.marked;
        let (icon, tint) = type_mark(&t.kind);
        let tint = tint(cx);
        let days = t.days(now).map(|d| format!("{d}d"));
        let archived = self.tickets.archived.get(&t.key).filter(|_| shelf != Shelf::Working);
        // Its sessions folded at first: their marks on a button of its row, a click shows them.
        let unfolded = self.tickets.unfolded.contains(&t.key);
        let shown: Vec<(&Session, usize, usize)> = sessions
            .iter()
            .filter_map(|s| match s {
                Session::Task(path) | Session::Question(path, _) => self.find(path).map(|(pi, ti)| (s, pi, ti)),
            })
            .filter(|&(_, pi, ti)| self.shows(pi, ti))
            .collect();
        let fold = (!shown.is_empty() || archived.is_some()).then(|| {
            let key = t.key.clone();
            let n = shown.len();
            // Shown under it, its sessions need no marks on its row: the chevron alone.
            let marks: Vec<AnyElement> = shown.iter().take(5).filter(|_| !unfolded).map(|&(s, pi, ti)| self.session_mark(s, pi, ti, cx)).collect();
            let told = match n {
                0 => format!("Archived: {}", archived.map_or(0, Vec::len)),
                1 => "1 session".to_string(),
                n => format!("{n} sessions"),
            };
            h_flex()
                .id(SharedString::from(format!("ticket-fold-{shelf}-{}", t.key)))
                .test_support()
                .flex_none()
                .gap(spx(4.))
                .items_center()
                .px(spx(4.))
                .ml(spx(-4.))
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(muted)
                .hover(|s| s.bg(cx.theme().foreground.opacity(0.08)))
                .child(svg().path(if unfolded { "side-icons/chevron-down.svg" } else { "side-icons/chevron-right.svg" }).size(spx(11.)).flex_none().text_color(muted))
                .when(!unfolded, |s| if n > 0 { s.child(h_flex().gap(spx(3.)).items_center().children(marks)).when(n > 5, |s| s.child(format!("+{}", n - 5))) } else { s.child(told.clone()) })
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("{told}: {}", if unfolded { "hide them" } else { "show them" })).build(window, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_sessions(&key, cx);
                }))
        });
        let starred = self.is_starred(&t.key);
        let row_group = SharedString::from(format!("ticket-row-{shelf}-{}", t.key));
        let (key, integration_id) = (t.key.clone(), integration.to_string());
        let mark = if cards { 15. } else { 13. };
        // The second line under the key, past the type's mark and the room after it.
        let under = spx(mark + 8.);
        let priority = priority_mark(&t.priority, cx).map(|(arrow, color)| {
            let strong = color != muted;
            h_flex()
                .flex_none()
                .gap(spx(3.))
                .text_color(color)
                .when(strong, |s| s.font_weight(FontWeight::MEDIUM))
                .child(div().text_size(spx(12.)).child(arrow))
                .child(t.priority.clone())
        });
        // Starred: its ★ always; else ☆ under the pointer.
        let star = {
            let (key, integration_id) = (t.key.clone(), integration.to_string());
            div()
                .id(SharedString::from(format!("ticket-star-{shelf}-{}", t.key)))
                .test_support()
                .flex_none()
                .cursor_pointer()
                .text_size(spx(13.))
                .text_color(if starred { STAR } else { muted })
                .when(!starred, |s| s.invisible().group_hover(row_group.clone(), |s| s.visible()))
                .child(if starred { "★" } else { "☆" })
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(if starred { "Unstar" } else { "Star: above your lists, with all its sessions" }).build(window, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.star_ticket(&key, &integration_id, window, cx);
                }))
        };
        let row = v_flex()
            .id(SharedString::from(format!("ticket-{shelf}-{}", t.key)))
            .test_support()
            .group(row_group.clone())
            .cursor_pointer()
            .map(|s| match cards {
                true => s
                    .relative()
                    .mx(air_inset(cx))
                    .mt(spx(AIR_CARD_GAP))
                    .pl(spx(12.))
                    .pr(spx(10.))
                    .py(spx(AIR_CARD_PAD + 1.))
                    .rounded(px(AIR_RADIUS))
                    .when(open, |s| s.bg(cx.theme().accent))
                    .hover(|s| s.bg(cx.theme().accent.opacity(0.5)))
                    .when(marked, |s| s.child(air_stripe(cx.theme().primary))),
                false => s
                    .pl(spx(12.))
                    .pr_3()
                    .map(|s| match density() {
                        Density::Compact => s.py_0p5(),
                        Density::Default => s.py_1(),
                        Density::Comfortable => s.py_1p5(),
                    })
                    .border_l_4()
                    .border_color(if marked { cx.theme().primary } else { transparent_black() })
                    .when(open, |s| s.bg(cx.theme().accent))
                    .hover(|s| s.bg(cx.theme().accent.opacity(0.6))),
            })
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .items_center()
                    .child(svg().path(icon).size(spx(mark)).flex_none().text_color(tint))
                    .child(div().flex_none().text_size(spx(12.)).text_color(muted).child(t.key.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_size(spx(13.)).line_height(if cards { spx(20.) } else { spx(18.) }).font_weight(FontWeight::MEDIUM).text_color(cx.theme().foreground).child(t.title.clone()))
                    .child(star),
            )
            .child(
                h_flex()
                    .pl(under)
                    .gap(spx(6.))
                    .min_w_0()
                    .items_center()
                    .text_size(spx(11.))
                    .line_height(spx(16.))
                    .text_color(muted)
                    // Its type is its mark's: no name beside it.
                    .when(!t.status.is_empty(), |line| {
                        line.child(
                        div()
                            .flex_none()
                            .px(spx(5.))
                            .rounded(px(3.))
                            // Grey whatever its stage: the type's mark and the priority are colored enough.
                            .bg(cx.theme().foreground.opacity(0.08))
                            .text_color(cx.theme().foreground.opacity(0.75))
                            .child(t.status.clone()),
                    )
                    })
                    .children(days.clone().map(|d| div().flex_none().child(d)))
                    .children(fold)
                    .child(div().flex_1())
                    .children(priority),
            )
            .tooltip({
                let since = days.as_ref().map(|d| format!("\n{} for {d}", t.status)).unwrap_or_default();
                let text = format!("{} · {}\n{}\nType: {} · Priority: {}{since}", t.key, t.title, t.status, t.kind, t.priority);
                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_ticket(&key, &integration_id, window, cx)))
            .context_menu({
                let (this, key, integration) = (cx.weak_entity(), t.key.clone(), integration.to_string());
                move |menu, _, _| {
                    let (star, page) = (this.clone(), this.clone());
                    let (k1, i1, k2, i2) = (key.clone(), integration.clone(), key.clone(), integration.clone());
                    menu.item(PopupMenuItem::new(if starred { "Unstar" } else { "Star" }).icon(menu_icon(if starred { "star-off" } else { "star" })).on_click(move |_, window, cx| {
                        let _ = star.update(cx, |w, cx| w.star_ticket(&k1, &i1, window, cx));
                    }))
                    .item(PopupMenuItem::new("Open in Jira ↗").icon(menu_icon("external-link")).on_click(move |_, window, cx| {
                        let _ = page.update(cx, |w, cx| w.open_ticket_page_of(&k2, &i2, window, cx));
                    }))
                    .item(crate::copying::item("Copy ticket key", key.clone()))
                }
            });
        let mut block = v_flex().id(SharedString::from(format!("ticket-block-{shelf}-{}", t.key))).child(row);
        if open {
            block = block.child(self.render_ticket_open(shelf, integration, t, cx));
        }
        // Its sessions, each as in Projects, on a line down from the ticket's mark.
        let mut under_it = v_flex().id(SharedString::from(format!("ticket-sessions-{shelf}-{}", t.key))).relative();
        let mut any = false;
        for &(session, pi, ti) in shown.iter().filter(|_| unfolded) {
            any = true;
            under_it = match session {
                Session::Task(_) => under_it.child(self.render_task(pi, ti, Place::Ticket, cx)),
                Session::Question(_, n) => self.render_questions(under_it, pi, ti, QuestionRows::Only(*n), "", cx),
            };
        }
        if let Some(latest) = archived.filter(|_| unfolded).and_then(|all| all.iter().max_by_key(|a| a.meta.archived)) {
            any = true;
            let n = archived.map_or(0, Vec::len);
            let item = latest.clone();
            let titles = archived.into_iter().flatten().map(|a| format!("{} ({})", a.meta.title, a.meta.branch)).collect::<Vec<_>>().join("\n");
            under_it = under_it.child(
                h_flex()
                    .map(|s| if cards { s.pl(air_inset(cx) + sidebar_px(UNDER_TICKET + 12., cx)) } else { s.pl(spx(UNDER_TICKET + 4.)) })
                    .pt(spx(4.))
                    .gap(spx(6.))
                    .text_size(spx(11.))
                    .text_color(muted)
                    .child(svg().path("side-icons/archive.svg").size(spx(12.)).flex_none().text_color(muted))
                    .child(div().id(SharedString::from(format!("ticket-archived-{shelf}-{}", t.key))).child(format!("Archived: {n}")).tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(titles.clone()).build(window, cx)))
                    .child(div().child("·"))
                    .child(
                        div()
                            .id(SharedString::from(format!("ticket-restore-{shelf}-{}", t.key)))
                            .test_support()
                            .cursor_pointer()
                            .text_color(cx.theme().link)
                            .hover(|s| s.underline())
                            .child("Restore")
                            .on_click(cx.listener(move |this, _, window, cx| this.restore_dialog(item.clone(), window, cx))),
                    ),
            );
        }
        if any {
            // From under the ticket's mark down to the last session's middle.
            let x = if cards { air_inset(cx) + sidebar_px(12. + mark / 2., cx) } else { px(4.) + sidebar_px(12. + mark / 2., cx) };
            under_it = under_it.child(div().absolute().left(x - px(0.5)).top(px(0.)).bottom(spx(14.)).w(px(1.)).bg(muted.opacity(0.35)));
            block = block.child(under_it);
        }
        block.into_any_element()
    }

    /// A session's dot on its ticket's button: filled in its agent's status color; a ring paused or asleep.
    fn session_mark(&self, session: &Session, pi: usize, ti: usize, cx: &App) -> AnyElement {
        let view = self.projects[pi].tasks[ti].live.view.as_ref().map(|v| v.read(cx));
        let status = match session {
            Session::Task(_) => view.map(|v| task::status_glyph(&v.agent.status, cx)),
            Session::Question(_, id) => view.filter(|v| !v.question_asleep(*id)).map(|v| v.agent_of(crate::task::Who::Question(*id)).and_then(|a| task::status_glyph(&a.status, cx))),
        };
        let dot = div().flex_none().size(spx(7.)).rounded_full();
        match status {
            Some(status) => dot.bg(status.map_or(crate::theme::signals(cx).idle, |(_, color)| color)),
            None => dot.border_1().border_color(cx.theme().muted_foreground),
        }
        .into_any_element()
    }

    /// An opened ticket: the start of its description, its fields, and what
    /// it does in the project chosen (its latest session's first).
    fn render_ticket_open(&self, shelf: Shelf, integration: &str, t: &Listed, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let cards = crate::style::look().cards;
        let muted = cx.theme().muted_foreground;
        let words: Vec<(String, Hsla)> = match self.tickets.bodies.get(&t.key) {
            None if self.ticket_reader(&t.key, integration).is_some() => vec![("Reading its description…".into(), muted)],
            None => Vec::new(),
            Some(Err(why)) => vec![(why.clone(), crate::theme::signals(cx).bad)],
            Some(Ok(body)) => opening_lines(&body.description, 3).into_iter().map(|line| (line, cx.theme().foreground)).collect(),
        };
        let assignee = if t.assignee.is_empty() { String::new() } else { format!(" · {}", t.assignee) };
        let fields = format!("{}{assignee}", [&t.kind, &t.priority, &t.status].into_iter().filter(|f| !f.is_empty()).map(String::as_str).collect::<Vec<_>>().join(" · "));
        let projects = self.ticket_projects(&t.key);
        let chosen = projects.first().copied();
        let key = t.key.clone();
        let action = |id: &str, label: &'static str| Button::new(SharedString::from(format!("ticket-{id}-{shelf}-{key}"))).xsmall().outline().label(label);
        let chooser = chosen.map(|pi| {
            let name = self.projects[pi].name.clone();
            let button = Button::new(SharedString::from(format!("ticket-project-{shelf}-{key}"))).xsmall().ghost().label(if projects.len() > 1 { format!("{name} ▾") } else { name });
            if projects.len() < 2 {
                return button.into_any_element();
            }
            let choices: Vec<(PathBuf, String)> = projects.iter().map(|&pi| (self.projects[pi].path.clone(), self.projects[pi].name.clone())).collect();
            let (this, key) = (cx.weak_entity(), key.clone());
            button
                .dropdown_menu(move |menu, _, _| {
                    let mut menu = menu;
                    for (path, name) in &choices {
                        let (this, key, path) = (this.clone(), key.clone(), path.clone());
                        menu = menu.item(PopupMenuItem::new(name.clone()).icon(menu_icon("folder")).on_click(move |_, _, cx| {
                            let _ = this.update(cx, |w, cx| {
                                w.tickets.project_for.insert(key.clone(), path.clone());
                                cx.notify();
                            });
                        }));
                    }
                    menu
                })
                .into_any_element()
        });
        let (title, url) = (t.title.clone(), self.ticket_url(&t.key, integration).unwrap_or_default());
        let in_project = |f: fn(&mut Workspace, &str, &str, &str, usize, &mut Window, &mut Context<Workspace>)| {
            let (key, title, url) = (key.clone(), title.clone(), url.clone());
            cx.listener(move |this: &mut Workspace, _: &ClickEvent, window, cx| {
                if let Some(pi) = this.ticket_projects(&key).first().copied() {
                    f(this, &key, &title, &url, pi, window, cx);
                }
            })
        };
        let actions = h_flex()
            .flex_wrap()
            .gap(spx(4.))
            .items_center()
            .when(chosen.is_some(), |row| {
                row.child(action("task", "Task").tooltip("A task of its own: a worktree, its agent told the ticket").on_click(in_project(|w, key, _, _, pi, window, cx| w.ticket_task(key, pi, window, cx))))
                    .child(action("question", "Question").tooltip("A question beside the project's main thread: no worktree").on_click(in_project(|w, key, title, url, pi, window, cx| w.ticket_question(key, title, url, pi, window, cx))))
                    .child(action("review", "Review…").tooltip("Review its pull request: found by its key").on_click(in_project(|w, key, _, _, pi, window, cx| w.ticket_review(key, pi, window, cx))))
            });
        let page = (!url.is_empty()).then(|| {
            let (key, url) = (key.clone(), url.clone());
            Button::new(SharedString::from(format!("ticket-page-{shelf}-{key}")))
                .xsmall()
                .ghost()
                .label("Jira ↗")
                .tooltip("Its page: where this project's links open")
                .on_click(cx.listener(move |this, _, window, cx| this.open_ticket_page(&key, &url, window, cx)))
        });
        let star = {
            let (key, integration, starred) = (key.clone(), integration.to_string(), self.is_starred(&t.key));
            Button::new(SharedString::from(format!("ticket-star-open-{shelf}-{key}")))
                .xsmall()
                .ghost()
                .label(if starred { "★ Starred" } else { "☆ Star" })
                .tooltip(if starred { "Unstar it" } else { "Above your lists, with all its sessions, till unstarred" })
                .on_click(cx.listener(move |this, _, window, cx| this.star_ticket(&key, &integration, window, cx)))
        };
        let start_in = chooser.map(|chooser| h_flex().gap(spx(2.)).items_center().text_size(spx(11.)).text_color(muted).child("A new session in").child(chooser));
        v_flex()
            .id(SharedString::from(format!("ticket-open-{shelf}-{}", t.key)))
            .test_support()
            .map(|s| match cards {
                true => s.mx(air_inset(cx)).mt(spx(2.)).pl(spx(12. + 15. + 8.)).pr(spx(12.)).rounded(px(AIR_RADIUS)).bg(cx.theme().accent.opacity(0.5)),
                false => s.pl(spx(34.)).pr_3().border_l_4().border_color(transparent_black()).bg(cx.theme().accent.opacity(0.5)),
            })
            .py(spx(6.))
            .gap(spx(4.))
            .children(words.into_iter().map(|(line, color)| div().text_size(spx(12.)).line_height(spx(17.)).text_color(color).line_clamp(2).text_ellipsis().child(line)))
            .child(h_flex().gap(spx(4.)).items_center().child(div().flex_1().min_w_0().text_size(spx(11.)).text_color(muted).truncate().child(fields)).child(star).children(page))
            .children(start_in)
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::{opening_lines, repeats, waiting_told, without_key};

    #[test]
    fn what_waits_in_sessions_is_told() {
        assert_eq!(waiting_told(1, 2), "Waiting for you in Sessions: 1 asking, 2 done");
        assert_eq!(waiting_told(0, 1), "Waiting for you in Sessions: 1 done");
        assert_eq!(waiting_told(2, 0), "Waiting for you in Sessions: 2 asking");
    }

    #[test]
    fn a_session_under_its_ticket() {
        assert_eq!(without_key("DEV-102 Login form loses the typed email"), "Login form loses the typed email");
        assert_eq!(without_key("DEV-102: Вход теряет почту 🙁"), "Вход теряет почту 🙁");
        assert_eq!(without_key("DEV-102"), "DEV-102", "a title that is its key alone stays");
        assert_eq!(without_key("Hide the export button"), "Hide the export button");
        assert!(repeats("Login form loses the typed email", "Login form loses the typed email after a failed attempt"));
        assert!(repeats("ВХОД теряет почту", "Вход теряет почту 🙁"));
        assert!(!repeats("Hide the export button", "Reports: hide the export button when no account is chosen"));
        assert!(!repeats("", "Вход"));
    }

    #[test]
    fn a_description_s_first_lines() {
        let text = "h2. Steps\n\n  Open   the page  \n{code}\nx = 1\n----\nСтраница не открывается 🙁\nmore";
        assert_eq!(opening_lines(text, 3), ["Open the page", "x = 1", "Страница не открывается 🙁"]);
        assert_eq!(opening_lines("Страница не открывается 🙁", 3), ["Страница не открывается 🙁"]);
        assert_eq!(opening_lines(&"é".repeat(400), 1)[0].chars().count(), 300);
        assert!(opening_lines("", 3).is_empty());
    }
}
