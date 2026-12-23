//! The left sidebar: a search, the tasks that need you, then each project
//! with its tasks. Rows drag to reorder; right-click for the rest.

use std::{path::PathBuf, rc::Rc};

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    h_flex, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{agent::AgentStatus, task, workspace::Workspace};

mod menus;
mod rail;
mod rows;
pub(crate) mod tickets;
pub(crate) use menus::*;
pub(crate) use rail::*;

#[derive(Clone)]
pub enum DraggedRow {
    Project { ix: usize, name: SharedString },
    /// `at`: its place in its project when the drag began.
    Task { project: usize, at: usize, path: PathBuf, name: SharedString },
    /// A list of Tickets, by its place.
    List { ix: usize, name: SharedString },
}

impl Render for DraggedRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = match self {
            DraggedRow::Project { name, .. } | DraggedRow::Task { name, .. } | DraggedRow::List { name, .. } => name.clone(),
        };
        div()
            .px_3()
            .py_1()
            .text_sm()
            .rounded_md()
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().primary)
            .child(name)
    }
}

/// A length given at the sidebar's usual size, in rems (the theme's are
/// 16 px) so that it grows with the sidebar's text.
fn spx(px: f32) -> Rems {
    rems(px / 16.)
}

/// The head of a list in the sidebar; a line parts it from the list above.
fn section_header(label: impl IntoElement, first: bool, cx: &App) -> Div {
    h_flex()
        .px_3()
        .pt_3()
        .pb_1()
        .justify_between()
        .when(!first, |s| s.mt_1().border_t_1().border_color(cx.theme().border))
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

/// What a row is, by how it was opened: a question asked aside, a task,
/// a colleague's request to review.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Question,
    Task,
    Review,
    Subagent,
}

impl Kind {
    fn icon(self) -> &'static str {
        match self {
            Kind::Question => "side-icons/message-circle-question-mark.svg",
            Kind::Task => "side-icons/notepad-text.svg",
            Kind::Review => "side-icons/eye.svg",
            Kind::Subagent => "side-icons/bot.svg",
        }
    }

    /// Its color, of the theme's: a hint beside its mark's shape, not the only sign.
    fn tint(self, cx: &App) -> Hsla {
        match self {
            Kind::Question => cx.theme().yellow,
            Kind::Task => cx.theme().muted_foreground,
            Kind::Review => cx.theme().cyan,
            Kind::Subagent => cx.theme().blue,
        }
    }
}

/// Air's compact card: its pull request's mark, then what needs the user, the seldomer the later.
struct PrMarks {
    mark: AnyElement,
    comments: Option<AnyElement>,
    failed: Option<AnyElement>,
    conflicts: Option<AnyElement>,
}

/// A row's kind, its mark in its color (no word: the marks tell them apart); Classic's as large as its text.
fn kind_mark(kind: Kind, cx: &App) -> impl IntoElement {
    let size = if crate::style::look().cards { spx(15.) } else { spx(13.) };
    svg().path(kind.icon()).size(size).flex_none().text_color(kind.tint(cx))
}

/// Air: where a row's second line starts, under its title (after its status and its kind's mark).
const AIR_UNDER: f32 = 41.;

/// Air: the head of a list: its name in capitals, how many after it.
fn air_head(label: impl IntoElement, count: Option<usize>, cx: &App) -> Div {
    h_flex()
        .px(spx(16.))
        .pt(spx(14.))
        .pb(spx(6.))
        .mb(spx(2. - AIR_CARD_GAP))
        .gap(spx(6.))
        .text_size(spx(11.))
        .line_height(spx(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(label)
        .children(count.map(|n| div().flex_none().child(format!("· {n}"))))
}

/// `spx` in pixels: as large as the sidebar draws it, its zoom and the window's text size in.
pub(crate) fn sidebar_px(px_at_16: f32, cx: &App) -> Pixels {
    cx.theme().font_size * (px_at_16 / 16. * crate::zoom::sidebar_factor(cx))
}

/// Air: the room between a card and the edges round it (a block's sides, the line under a project's head), in
/// whole pixels: the same each way whatever the sidebar's zoom, which makes 8 a fraction that rounds one way here
/// and the other there.
pub(crate) fn air_inset(cx: &App) -> Pixels {
    px(f32::from(sidebar_px(8., cx)).round())
}

/// Air: how high a project's head is, in pixels whatever the sidebar's zoom.
const AIR_BAR: f32 = 32.;

/// Air: a card's room above and below its two lines.
pub(crate) const AIR_CARD_PAD: f32 = 2.;
/// Air: the room above a card, wider than between its own two lines; a head above the first takes it back
/// (a margin below it less than nothing).
pub(crate) const AIR_CARD_GAP: f32 = 6.;

/// Air: the corners of a project's block and of a card in it; of the search.
pub(crate) const AIR_RADIUS: f32 = 5.;
const AIR_RADIUS_SMALL: f32 = 4.;



/// Air: the bar at a card's left: the selection's, or a status's.
fn air_stripe(color: Hsla) -> Div {
    div().absolute().left(spx(3.)).top(spx(8.)).bottom(spx(8.)).w(spx(3.)).rounded_full().bg(color)
}

/// The star of a starred task: a yellow that shows on a light ground too.
const STAR: Hsla = Hsla { h: 0.12, s: 0.95, l: 0.5, a: 1. };

/// A ring filled clockwise from the top as far as the context is full:
/// quiet while there is room, yellow when it will soon be squeezed, red
/// when that is about to happen.
pub(crate) fn context_dial(fill: f32, size: impl Into<Length>, cx: &App) -> impl IntoElement {
    let color = if fill >= 0.9 { DIAL_RED } else if fill >= 0.75 { DIAL_AMBER } else { cx.theme().muted_foreground };
    dial("context-dial", fill, color, cx.theme().foreground, size)
}

/// Colors that show on a light ground as on a dark one: the theme's
/// yellow is all but white on white.
pub(crate) const DIAL_AMBER: Hsla = Hsla { h: 0.09, s: 0.95, l: 0.5, a: 1. };
pub(crate) const DIAL_RED: Hsla = Hsla { h: 0.0, s: 0.8, l: 0.52, a: 1. };

/// Whether a branch is named after the task: its title's words, in
/// order, begin the branch's (`fix-login-x7k2` for "Fix login").
fn branch_follows(title: &str, branch: &str) -> bool {
    let words = |text: &str| text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let (title, branch) = (words(title), words(branch));
    !title.is_empty() && branch.starts_with(&title)
}

/// A ring of 12 px, filled clockwise from the top by `fill` of a turn in
/// `color`, on a faint whole ring of `ink`: a share of something, at a
/// glance.
pub(crate) fn dial(id: &'static str, fill: f32, color: Hsla, ink: Hsla, size: impl Into<Length>) -> impl IntoElement {
    let dial = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (center, radius) = (bounds.center(), bounds.size.width.min(bounds.size.height) / 2. - px(1.));
            let at = |turn: f32| {
                let angle = turn * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                point(center.x + radius * angle.cos(), center.y + radius * angle.sin())
            };
            // An arc of a whole turn has no direction: every arc is drawn as halves.
            let mut arc = |from: f32, to: f32, width: Pixels, color: Hsla| {
                let mut ring = PathBuilder::stroke(width);
                ring.move_to(at(from));
                let middle = from + (to - from) / 2.;
                ring.arc_to(point(radius, radius), px(0.), false, true, at(middle));
                ring.arc_to(point(radius, radius), px(0.), false, true, at(to));
                if let Ok(path) = ring.build() {
                    window.paint_path(path, color);
                }
            };
            arc(0., 1., px(2.), ink.opacity(0.14));
            arc(0., fill.clamp(0.03, 1.), px(2.5), color);
        },
    );
    div().id(id).test_support().flex_none().size(size.into()).child(dial.size_full())
}

/// How much room a row takes, as Settings and the sidebar's ⋯ menu have it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Density {
    Compact,
    Default,
    Comfortable,
}

thread_local! {
    /// Rows drawn for a rail's whole: comfortable, whatever the list has, since showing all of a row is its point.
    static WHOLE_ROWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn density() -> Density {
    if WHOLE_ROWS.with(std::cell::Cell::get) {
        return Density::Comfortable;
    }
    crate::state::with_settings(|s| match s.sidebar_density.as_str() {
        "compact" => Density::Compact,
        "comfortable" => Density::Comfortable,
        _ => Density::Default,
    })
}

/// How the ⋯ menu sorts the projects, once.
#[derive(Clone, Copy)]
pub(crate) enum SortBy {
    Name,
    Path,
    /// The latest you were in one of its tasks.
    Used,
    /// Commits on any branch in the last 30 days.
    Active,
}

/// Whether a project's rows are sorted under heads (`Settings::sidebar_groups`).
pub(crate) fn grouped() -> bool {
    crate::state::with_settings(grouped_in)
}

/// Whether `settings` group a project's rows: as set, else as their style does at first.
pub(crate) fn grouped_in(settings: &crate::state::Settings) -> bool {
    settings.sidebar_groups.unwrap_or(crate::style::Look::of(&settings.style).groups)
}

/// Grouped or not, as chosen: unset again when that is what the style does at first, so a change of style brings
/// its own.
pub(crate) fn set_grouped(settings: &mut crate::state::Settings, on: bool) {
    settings.sidebar_groups = (on != crate::style::Look::of(&settings.style).groups).then_some(on);
}

/// The head of a project's group of rows: its name, how many after it.
fn group_head(label: impl IntoElement, count: usize, cx: &App) -> Div {
    if crate::style::look().cards {
        return air_head(label, Some(count), cx);
    }
    h_flex().gap_1().px_3().pt_1p5().pb_0p5().text_xs().text_color(cx.theme().muted_foreground).child(label).child(format!("· {count}"))
}

/// Rows: how dense the sidebar's rows are, the one now checked.
fn rows_menu(menu: PopupMenu, now: Density) -> PopupMenu {
    let dense = |to: &'static str| move |_: &ClickEvent, _: &mut Window, cx: &mut App| set_density(to, cx);
    menu.item(PopupMenuItem::new("Compact").checked(now == Density::Compact).on_click(dense("compact")))
        .item(PopupMenuItem::new("Default").checked(now == Density::Default).on_click(dense("default")))
        .item(PopupMenuItem::new("Comfortable").checked(now == Density::Comfortable).on_click(dense("comfortable")))
}

fn set_density(to: &'static str, cx: &mut App) {
    let mut settings = crate::state::settings();
    settings.sidebar_density = to.into();
    crate::state::set_settings(settings);
    cx.refresh_windows();
}

/// Classic: a project's head's ground, opaque, so what lies over it (a
/// folded one's buttons) is of its color, not the sidebar's under it.
fn project_head_ground(cx: &App) -> Hsla {
    cx.theme().background.blend(cx.theme().foreground.opacity(0.04))
}

/// "now", "5m", "3h", "2d", "2w", "4mo".
pub(crate) fn ago(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    let d = crate::state::now().saturating_sub(secs);
    match d {
        0..60 => "now".into(),
        60..3600 => format!("{}m", d / 60),
        3600..86400 => format!("{}h", d / 3600),
        86400..1_209_600 => format!("{}d", d / 86400),
        1_209_600..5_184_000 => format!("{}w", d / 604_800),
        _ => format!("{}mo", d / 2_592_000),
    }
}

/// Claude puts a spinner or mark before its session title ("✳ Fix login"),
/// OpenCode its initials ("OC | Fix login").
fn clean_title(title: &str) -> String {
    let title = title.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
    title.strip_prefix("OC | ").unwrap_or(title).to_string()
}

/// A question's answer as its row's tooltip has it: the first lines.
fn answer_shown(answer: &str) -> Option<String> {
    let all: Vec<&str> = answer.lines().filter(|l| !l.trim().is_empty()).collect();
    if all.is_empty() {
        return None;
    }
    let whole = all[..all.len().min(10)].join("\n");
    let short: String = whole.chars().take(700).collect();
    Some(if all.len() > 10 || short.len() < whole.len() { format!("{}…", short.trim_end()) } else { short })
}

/// Where a task's row is drawn: in its project's list, in Needs you or
/// Starred above the projects, or under its project's Paused line.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    List,
    Front,
    Starred,
    Paused,
    /// Under its ticket, in Tickets.
    Ticket,
}

/// Which of a task's open questions get a row.
#[derive(Clone, Copy, PartialEq)]
enum QuestionRows {
    All,
    /// Air: the questions of tasks not listed as rows, under a head of their own.
    Asked,
    /// In Needs you: those that ask something or have answered.
    Needed,
    /// Under a folded project: those too, and those at work.
    Live,
    /// That one alone, under its ticket in Tickets.
    Only(u32),
}

/// What a question's row tells, the list's and the rail's (`question_facts`).
pub(crate) struct QuestionFacts {
    asks: bool,
    works: bool,
    /// Its agent's status mark; none while it is asleep.
    glyph: Option<(&'static str, Hsla)>,
    /// What its second line, or the rail's tooltip, says: answered, whose,
    /// asleep, what it does or asks.
    pub(crate) state: Option<String>,
}

impl Workspace {
    pub fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let showing_tickets = self.showing_tickets();
        let query = self.sidebar_search().read(cx).value().trim().to_lowercase();
        let cards = crate::style::look().cards;
        // As high as its rows, inside what scrolls: a column held to the
        // panel's height would squeeze a row that clips (a truncated line) to nothing.
        let mut list = v_flex().id("sidebar-rows").min_h_full().pb_2();

        if showing_tickets {
            let list = self.render_tickets(list, &query, cx);
            return self.sidebar_frame(list, cx);
        }
        // Read once: Needs you lists them, Starred leaves them out.
        let active = if query.is_empty() { self.active_rows(cx) } else { Vec::new() };
        let waiting: std::collections::HashSet<(usize, usize)> = active.iter().copied().collect();
        // Tasks agents propose, of what the window shows.
        let proposals: Vec<_> = if query.is_empty() { self.proposals().into_iter().filter(|p| self.find(&p.1).is_some_and(|(pi, ti)| self.shows(pi, ti))).collect() } else { Vec::new() };
        // Whether a list is above: the next one is parted from it by a line.
        let mut above = false;
        if query.is_empty() {
            // A group that is done is one row, not one per variant.
            let mut groups = std::collections::HashSet::new();
            let rows: Vec<(usize, usize, bool)> = active
                .into_iter()
                .filter_map(|(pi, ti)| {
                    let t = &self.projects[pi].tasks[ti];
                    let asks = t.live.view.as_ref().is_some_and(|v| matches!(v.read(cx).agent.status, AgentStatus::NeedsInput(_)));
                    if t.group.is_empty() || asks {
                        Some((pi, ti, false))
                    } else {
                        groups.insert(t.group.clone()).then_some((pi, ti, true))
                    }
                })
                .collect();
            if !rows.is_empty() || !proposals.is_empty() {
                let collapsed = self.sidebar.active_collapsed;
                above = true;
                let head = match cards {
                    true => air_head(format!("{} NEEDS YOU", if collapsed { "▸" } else { "▾" }), Some(rows.len() + proposals.len()), cx).when(collapsed, |s| s.mb(px(0.))),
                    false => section_header(SharedString::from(format!("{} NEEDS YOU · {}", if collapsed { "▸" } else { "▾" }, rows.len() + proposals.len())), true, cx),
                };
                list = list.child(
                    head
                        .id("active-header")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar.active_collapsed = !this.sidebar.active_collapsed;
                            cx.notify();
                        })),
                );
                if !collapsed {
                    for proposal in proposals {
                        list = list.child(self.render_proposal(proposal, cx));
                    }
                    // Tinted, to tell from the lists below at a glance.
                    let tint = cx.theme().green.opacity(0.1);
                    // Air: the card itself tinted, not the band it is on.
                    let band = if cards { transparent_black() } else { tint };
                    for (pi, ti, group) in rows {
                        if group {
                            let group = self.projects[pi].tasks[ti].group.clone();
                            list = list.child(div().bg(band).child(self.render_group_row(pi, &group, true, cx)));
                        } else {
                            list = list.child(div().bg(band).child(self.render_task(pi, ti, Place::Front, cx)));
                            list = self.render_questions(list, pi, ti, QuestionRows::Needed, &query, cx);
                        }
                    }
                }
            }
        }

        // Starred: wherever their project is, below what needs you; as far
        // as the window shows them (its space, a presentation).
        if query.is_empty() {
            let starred: Vec<(usize, usize)> = self
                .projects
                .iter()
                .enumerate()
                .flat_map(|(pi, p)| p.tasks.iter().enumerate().filter(|(_, t)| t.starred && t.live.side.is_none()).map(move |(ti, _)| (pi, ti)))
                .filter(|&(pi, ti)| self.shows(pi, ti) && !waiting.contains(&(pi, ti)))
                .collect();
            if !starred.is_empty() {
                let collapsed = self.sidebar.starred_collapsed;
                let first = !above;
                above = true;
                let label = h_flex().gap_1().child(if collapsed { "▸" } else { "▾" }).child(div().text_color(STAR).child("★")).child("STARRED");
                let head = if cards { air_head(label, Some(starred.len()), cx).when(collapsed, |s| s.mb(px(0.))) } else { section_header(label, first, cx) };
                list = list.child(
                    head
                        .id("starred-header")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar.starred_collapsed = !this.sidebar.starred_collapsed;
                            this.save_later(cx);
                            cx.notify();
                        })),
                );
                if !collapsed {
                    for (pi, ti) in starred {
                        list = list.child(self.render_task(pi, ti, Place::Starred, cx));
                    }
                }
            }
        }

        // Chats, of no project: above the projects, while there are any.
        if let Some(ci) = self.chats_project() {
            let p = &self.projects[ci];
            let chats: Vec<usize> = (0..p.tasks.len())
                .filter(|&ti| self.shows(ci, ti) && p.tasks[ti].live.side.is_none() && (query.is_empty() || self.task_matches(ci, ti, &query, cx) || self.question_matches(ci, ti, &query, cx)))
                .collect();
            if !chats.is_empty() {
                let collapsed = p.collapsed && query.is_empty();
                let first = !above;
                above = true;
                let label = format!("{} NO PROJECT", if collapsed { "▸" } else { "▾" });
                let head = if cards { air_head(label, Some(chats.len()), cx).when(collapsed, |s| s.mb(px(0.))) } else { section_header(SharedString::from(format!("{label} · {}", chats.len())), first, cx) };
                list = list.child(
                    head.id("chats-header")
                        .test_support()
                        .cursor_pointer()
                        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Chats: work begun with no project, each in a folder of its own; taken into a project from its line over the tabs").build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(p) = this.projects.get_mut(ci) {
                                p.collapsed = !p.collapsed;
                            }
                            this.save_later(cx);
                            cx.notify();
                        })),
                );
                // A chat dragged: the spaces to drop it into, as a project is put into one; All for none of them.
                if !cx.has_active_drag() {
                    self.sidebar.chat_dragged.set(false);
                }
                if self.sidebar.chat_dragged.get() && !self.spaces.is_empty() {
                    list = list.child(self.render_chat_spaces(cx));
                }
                for ti in chats {
                    if collapsed {
                        list = self.render_questions(list, ci, ti, QuestionRows::Live, &query, cx);
                        continue;
                    }
                    list = list.child(self.render_task(ci, ti, Place::List, cx));
                    list = self.render_questions(list, ci, ti, QuestionRows::All, &query, cx);
                    list = self.render_kept(list, ci, ti, cx);
                }
            }
        }

        if !self.projects.iter().any(|p| !p.chats) {
            list = list.child(
                div().px_3().py_3().child(
                    v_flex()
                        .gap_1()
                        .items_start()
                        .child(
                            Button::new("add-first-project")
                                .small()
                                .outline()
                                .label("Add project…")
                                .on_click(cx.listener(|this, _, window, cx| this.add_project_dialog(window, cx))),
                        )
                        .child(
                            Button::new("add-first-clone")
                                .small()
                                .ghost()
                                .label("Clone a repository…")
                                .on_click(cx.listener(|this, _, window, cx| this.clone_project_dialog(window, cx))),
                        )
                        .child(
                            Button::new("add-first-remote-project")
                                .small()
                                .ghost()
                                .label("On another machine…")
                                .on_click(cx.listener(|this, _, window, cx| this.add_remote_project_dialog(window, cx))),
                        ),
                ),
            );
        }
        let mut shown = 0;
        let show_sides = crate::state::with_settings(|s| s.show_side_worktrees);
        let by_kind = grouped();
        // Tasks an agent started in another project: a line each under the task whose agent did.
        let elsewhere = if query.is_empty() { self.started_elsewhere() } else { Default::default() };
        for pi in 0..self.projects.len() {
            let p = &self.projects[pi];
            let project_hit = query.is_empty() || p.name.to_lowercase().contains(&query);
            // A task's questions are listed under it: one found by its question is a row, the question under it.
            let tasks: Vec<usize> = (0..p.tasks.len())
                .filter(|&ti| self.shows(pi, ti) && (project_hit || self.task_matches(pi, ti, &query, cx) || self.question_matches(pi, ti, &query, cx)))
                .collect();
            let questions_hit = !project_hit && (0..p.tasks.len()).any(|ti| self.shows(pi, ti) && self.question_matches(pi, ti, &query, cx));
            // The agents' own worktrees go under the task they came from, or
            // at the end, folded; a search lists them as it finds them.
            let (sides, tasks): (Vec<usize>, Vec<usize>) = tasks.into_iter().partition(|&ti| p.tasks[ti].live.side.is_some());
            let sides: Vec<usize> = if show_sides { sides } else { Vec::new() };
            let mut tasks: Vec<usize> = if query.is_empty() { tasks } else { tasks.into_iter().chain(sides.iter().copied()).collect() };
            // The main checkout, then the rest in their order: as made, or as dragged.
            tasks.sort_by_key(|&ti| !p.tasks[ti].main);
            // Paused, they wait folded under the project's Paused line; a search finds them in
            // the list. Not one a row is under (an agent's worktree, a task its agent started),
            // nor one under a row: they stay together.
            let rows: std::collections::HashSet<&std::path::Path> = tasks.iter().map(|&ti| p.tasks[ti].path.as_path()).collect();
            let started_here = |ti: usize| p.tasks[ti].spawned_by.as_deref().filter(|by| rows.contains(by));
            let under: std::collections::HashSet<&std::path::Path> = sides
                .iter()
                .filter_map(|&s| p.tasks[s].live.side.as_ref().and_then(|s| s.parent.as_deref()))
                .chain(tasks.iter().filter_map(|&ti| started_here(ti)))
                .collect();
            let (paused, tasks): (Vec<usize>, Vec<usize>) = if query.is_empty() {
                tasks.iter().copied().partition(|&ti| self.waits_paused(pi, ti) && !under.contains(p.tasks[ti].path.as_path()) && started_here(ti).is_none())
            } else {
                (Vec::new(), tasks)
            };
            let sides = if query.is_empty() { sides } else { Vec::new() };
            let parents: std::collections::HashSet<&std::path::Path> = tasks.iter().map(|&ti| p.tasks[ti].path.as_path()).collect();
            // Tasks an agent started go under the task whose agent did, when that is a row of
            // its own (a variant's are in its group's rows, which have none under them).
            let alone: std::collections::HashSet<&std::path::Path> = tasks.iter().filter(|&&ti| p.tasks[ti].group.is_empty()).map(|&ti| p.tasks[ti].path.as_path()).collect();
            let (children, tasks): (Vec<usize>, Vec<usize>) = if query.is_empty() {
                tasks.into_iter().partition(|&ti| p.tasks[ti].spawned_by.as_deref().is_some_and(|by| alone.contains(by)))
            } else {
                (Vec::new(), tasks)
            };
            let side_parent = |ti: usize| p.tasks[ti].live.side.as_ref().and_then(|s| s.parent.as_deref()).filter(|parent| parents.contains(parent));
            // A project with nothing to show is not shown: of another space, while presenting, or when the search has no hit in it.
            if !self.in_space(pi) || (tasks.is_empty() && paused.is_empty() && (self.is_presenting() || (!query.is_empty() && !project_hit && !questions_hit))) {
                continue;
            }
            // Air: the project a block of its own, its head and all its rows in it, parted from the next by room.
            // Its head alone in its block: folded, no question live under it.
            let head_alone = cards && p.collapsed && query.is_empty() && !tasks.iter().any(|&ti| self.has_live_question(pi, ti, cx));
            let outer = cards.then(|| std::mem::replace(&mut list, v_flex().id(SharedString::from(format!("project-block-{pi}")))));
            // Between two blocks, and over the first (under the search's 4 more, or the cards of Needs you and Starred),
            // the room between plates, as between the task's.
            let gap = if shown > 0 || above { crate::state::plate_gap() } else { crate::state::plate_gap() - 4. };
            list = list.child(self.render_project(pi, shown == 0 && !above, head_alone, cx));
            shown += 1;
            // A search shows its hits even in folded projects.
            if !p.collapsed || !query.is_empty() {
                let mut groups = std::collections::HashSet::new();
                // Grouped: the main checkout, then the questions, the tasks and the reviews, each
                // under a head that says how many; a paused task's questions are not under it then.
                let passes: Vec<(Option<&str>, Vec<usize>)> = if by_kind {
                    let (mains, rest): (Vec<usize>, Vec<usize>) = tasks.into_iter().partition(|&ti| p.tasks[ti].main);
                    let (reviews, work): (Vec<usize>, Vec<usize>) = rest.into_iter().partition(|&ti| p.tasks[ti].review);
                    vec![(None, mains), (Some("TASKS"), work), (Some("REVIEWS"), reviews)]
                } else {
                    vec![(None, tasks)]
                };
                // The tasks that are rows: their questions are under them.
                let listed_rows: std::collections::HashSet<usize> = passes
                    .iter()
                    .flat_map(|(_, rows)| rows.iter().copied())
                    .flat_map(|ti| std::iter::once(ti).chain(children.iter().copied().filter(move |&c| p.tasks[c].spawned_by.as_deref() == Some(p.tasks[ti].path.as_path()))))
                    .filter(|&ti| p.tasks[ti].group.is_empty() || !query.is_empty())
                    .collect();
                for (pass, (head, rows)) in passes.into_iter().enumerate() {
                    if let Some(head) = head {
                        // A group of variants is one row.
                        let mut seen = std::collections::HashSet::new();
                        let count = rows.iter().filter(|&&ti| p.tasks[ti].group.is_empty() || !query.is_empty() || seen.insert(p.tasks[ti].group.clone())).count();
                        if count > 0 {
                            list = list.child(group_head(head, count, cx));
                        }
                    }
                    for ti in rows {
                        let group = &p.tasks[ti].group;
                        // A search lists its hits one by one.
                        if group.is_empty() || !query.is_empty() {
                            list = list.child(self.render_task(pi, ti, Place::List, cx));
                            // Its questions under it, a step in: open in its tabs.
                            list = self.render_questions(list, pi, ti, QuestionRows::All, &query, cx);
                            list = self.render_kept(list, pi, ti, cx);
                            for &child in children.iter().filter(|&&c| p.tasks[c].spawned_by.as_deref() == Some(p.tasks[ti].path.as_path())) {
                                list = list.child(self.render_task(pi, child, Place::List, cx));
                                list = self.render_questions(list, pi, child, QuestionRows::All, &query, cx);
                                list = self.render_kept(list, pi, child, cx);
                            }
                            for &(bi, bt) in elsewhere.get(p.tasks[ti].path.as_path()).into_iter().flatten() {
                                list = list.child(self.render_elsewhere(bi, bt, cx));
                            }
                            let under: Vec<usize> = sides.iter().copied().filter(|&s| side_parent(s) == Some(p.tasks[ti].path.as_path())).collect();
                            list = self.render_sides(list, pi, p.tasks[ti].path.clone(), "", under, cx);
                        } else if groups.insert(group.clone()) {
                            list = list.child(self.render_group_row(pi, group, false, cx));
                            if !self.sidebar.collapsed_groups.contains(group) {
                                for (_, ti) in self.members(group).into_iter().filter(|m| m.0 == pi && self.shows(m.0, m.1)) {
                                    list = list.child(self.render_task(pi, ti, Place::List, cx));
                                }
                            }
                        }
                    }
                    // Grouped: after the main checkout, the open questions of tasks not listed as rows (paused ones'),
                    // under a head of their own; a row's are under it.
                    if by_kind && pass == 0 {
                        // Under a head of their own; a search's, those it finds: all of a task it finds, else by their names.
                        let asking: Vec<(usize, bool)> = (0..p.tasks.len())
                            .filter(|&ti| !listed_rows.contains(&ti) && self.shows(pi, ti) && p.tasks[ti].questions.iter().any(|q| q.closed == 0))
                            .map(|ti| (ti, project_hit || self.task_matches(pi, ti, &query, cx)))
                            .filter(|&(ti, hit)| hit || self.question_matches(pi, ti, &query, cx))
                            .collect();
                        let count: usize = asking
                            .iter()
                            .map(|&(ti, hit)| p.tasks[ti].questions.iter().filter(|q| q.closed == 0 && (hit || self.question_found(pi, ti, q.id, &query, cx))).count())
                            .sum();
                        if count > 0 {
                            list = list.child(group_head("QUESTIONS", count, cx));
                            for &(ti, _) in &asking {
                                list = self.render_questions(list, pi, ti, QuestionRows::Asked, &query, cx);
                            }
                        }
                    }
                }
                let elsewhere: Vec<usize> = sides.iter().copied().filter(|&s| side_parent(s).is_none()).collect();
                list = self.render_sides(list, pi, p.path.clone(), "temporary ", elsewhere, cx);
                list = self.render_paused(list, pi, paused, by_kind, cx);
            } else {
                // Folded, what works, asks or has answered is still there.
                for ti in tasks {
                    list = self.render_questions(list, pi, ti, QuestionRows::Live, &query, cx);
                }
            }
            if let Some(outer) = outer {
                let block = std::mem::replace(&mut list, outer);
                list = list.child(
                    block
                        .mx(air_inset(cx))
                        .mt(px(gap))
                        .when(!head_alone, |s| s.pb(spx(8.)))
                        .rounded(px(AIR_RADIUS))
                        .border_1()
                        .border_color(crate::theme::air_frame(cx))
                        .bg(cx.theme().background),
                );
            }
        }
        // Each connected machine's projects not shown here: offered, not put in the
        // list (one made there later too), as the window shows what you choose.
        #[cfg(unix)]
        if query.is_empty() && !self.is_presenting() {
            for (host, more) in &self.hosts.more_elsewhere {
                let label = format!("{}: {} more project{}", crate::hosts::label(host), more.len(), if more.len() == 1 { "" } else { "s" });
                let (host, items, this) = (host.clone(), more.clone(), cx.weak_entity());
                list = list.child(
                    div().id(SharedString::from(format!("more-elsewhere-{host}"))).test_support().px_3().py_1().child(
                        Button::new(SharedString::from(format!("more-elsewhere-button-{host}")))
                            .xsmall()
                            .ghost()
                            .label(label)
                            .dropdown_menu(move |menu, _, _| {
                                let mut menu = menu;
                                for (path, name) in &items {
                                    let (this, host, path) = (this.clone(), host.clone(), path.clone());
                                    menu = menu.item(PopupMenuItem::new(name.clone()).icon(menu_icon("folder")).on_click(move |_, window, cx| {
                                        let _ = this.update(cx, |w, cx| w.show_elsewhere(&host, std::slice::from_ref(&path), window, cx));
                                    }));
                                }
                                let all: Vec<std::path::PathBuf> = items.iter().map(|(p, _)| p.clone()).collect();
                                let (this, host) = (this.clone(), host.clone());
                                menu.separator().item(PopupMenuItem::new("Show all").on_click(move |_, window, cx| {
                                    let _ = this.update(cx, |w, cx| w.show_elsewhere(&host, &all, window, cx));
                                }))
                            }),
                    ),
                );
            }
        }
        // Dropping below the last project moves it to the end.
        list = list.child(
            div()
                .id("sidebar-end")
                .flex_1()
                .min_h(spx(24.))
                .drag_over::<DraggedRow>(|s, row, _, cx| match row {
                    DraggedRow::Project { .. } => s.border_t_2().border_color(cx.theme().primary),
                    _ => s,
                })
                .on_drop(cx.listener(|this, row: &DraggedRow, _, cx| {
                    if let DraggedRow::Project { ix, .. } = row {
                        let end = this.projects.len();
                        this.move_project(*ix, end, cx);
                    }
                })),
        );

        self.sidebar_frame(list, cx)
    }

    /// The search over what the sidebar shows: Tickets' own, or the projects'.
    fn sidebar_search(&self) -> &Entity<InputState> {
        if self.showing_tickets() { &self.sidebar.ticket_search } else { &self.sidebar.search }
    }

    /// The sidebar around its list: the search and its buttons over it, Sessions | Tickets under them.
    fn sidebar_frame(&self, list: Stateful<Div>, cx: &mut Context<Self>) -> AnyElement {
        let cards = crate::style::look().cards;
        // Tickets: its own search and buttons, the projects' out of its way.
        let tickets = self.showing_tickets();
        let search = self.sidebar_search();
        // Ctrl+wheel over it makes all of it larger or smaller.
        let factor = crate::zoom::sidebar_factor(cx);
        let sidebar = v_flex()
            .relative()
            .size_full()
            // Air: a darker ground, the projects' blocks lighter on it; its edge the handle's one faint line, not a second.
            .map(|s| if crate::style::look().plates { s.bg(crate::theme::air_ground(cx)) } else { s.border_r_1().border_color(cx.theme().border) })
            .child(crate::zoom::wheel(crate::zoom::Kind::Sidebar))
            .child(
                h_flex()
                    .group("sidebar-top")
                    .gap_1()
                    .map(|top| match cards {
                        // A field of its own, with its mark: room around it, no line under it; its left edge in
                        // line with the projects' blocks.
                        // Level with the task's branch bar beside it: as far under the title bar (the window's edge),
                        // as high, in pixels whatever the sidebar's zoom.
                        true => top.pl(air_inset(cx)).pr(air_inset(cx) + px(4.)).pt(px(crate::state::AIR_EDGE)).pb(px(4.)).child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .h(px(36.))
                                .px(spx(10.))
                                .gap(spx(8.))
                                .rounded(px(AIR_RADIUS_SMALL))
                                .border_1()
                                .border_color(crate::theme::air_frame(cx))
                                .bg(cx.theme().foreground.opacity(0.03))
                                .child(svg().path("side-icons/search.svg").size(spx(15.)).flex_none().text_color(cx.theme().muted_foreground))
                                .child(div().flex_1().min_w_0().child(Input::new(search).small().appearance(false).cleanable(true))),
                        ),
                        false => top
                            .px_2()
                            .py_1p5()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(div().flex_1().child(Input::new(search).xsmall().appearance(false).cleanable(true))),
                    })
                    .when(tickets, |row| row.children(self.ticket_tools(cx)))
                    // Under the pointer: the projects where nothing runs fold, those where something does open.
                    .when(!tickets, |row| row.child(
                        div().invisible().group_hover("sidebar-top", |s| s.visible()).child(
                            Button::new("fold-idle")
                                .xsmall()
                                .ghost()
                                .child(svg().path("side-icons/chevrons-down-up.svg").size(spx(15.)).text_color(cx.theme().muted_foreground))
                                .tooltip("Fold the projects where nothing is at work and close the Paused lines; again, unfold all")
                                .on_click(cx.listener(|this, _, _, cx| this.fold_idle_projects(cx))),
                        ),
                    ))
                    .when(!tickets, |row| row.child(div().invisible().group_hover("sidebar-top", |s| s.visible()).child(self.view_button("sidebar-view", cx))))
                    // Not while presenting: the window shows what was chosen, and nothing is added to it by a stray click.
                    // A chat of no project: begun at once, its agent's prompt in front.
                    .when(!self.is_presenting() && !tickets, |row| {
                        row.child(
                            Button::new("new-chat")
                                .xsmall()
                                .ghost()
                                .child(svg().path("side-icons/message-square.svg").size(spx(15.)).text_color(cx.theme().muted_foreground))
                                .tooltip("New chat: with no project, in a folder of its own; taken into a project later")
                                .on_click(cx.listener(|this, _, window, cx| this.new_chat(String::new(), String::new(), String::new(), window, cx))),
                        )
                    })
                    .when(!self.is_presenting() && !tickets, |row| {
                        row.child(
                            // A folder, not a bare plus: beside the search of tasks that would read as a new task.
                            Button::new("add-project")
                                .xsmall()
                                .ghost()
                                .child(svg().path("side-icons/folder-plus.svg").size(spx(16.)).text_color(cx.theme().muted_foreground))
                                .tooltip("Add a project")
                                .dropdown_menu({
                                    let this = cx.weak_entity();
                                    move |menu, _, _| {
                                        let (here, cloned, there) = (this.clone(), this.clone(), this.clone());
                                        menu.item(PopupMenuItem::new("A folder here…").icon(menu_icon("folder-plus")).on_click(move |_, window, cx| {
                                            let _ = here.update(cx, |w, cx| w.add_project_dialog(window, cx));
                                        }))
                                        .item(PopupMenuItem::new("Clone a repository…").icon(menu_icon("git-fork")).on_click(move |_, window, cx| {
                                            let _ = cloned.update(cx, |w, cx| w.clone_project_dialog(window, cx));
                                        }))
                                        .item(PopupMenuItem::new("On another machine…").icon(menu_icon("server")).on_click(move |_, window, cx| {
                                            let _ = there.update(cx, |w, cx| w.add_remote_project_dialog(window, cx));
                                        }))
                                    }
                                }),
                        )
                    }),
            )
            .when(self.tickets_offered(), |s| s.child(self.render_view_switch(cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(div().id("sidebar-list").size_full().overflow_y_scroll().track_scroll(&self.sidebar.sidebar_scroll).child(list))
                    .child({
                        let bar = gpui_kit::component::scroll::Scrollbar::vertical(&self.sidebar.sidebar_scroll);
                        // Air: in the gap right of the blocks, not over their edge (nor its hover there); wider under the pointer.
                        if cards {
                            let gap = air_inset(cx);
                            let wide = |t: gpui_kit::component::scroll::ScrollbarThumbStyle| t.width(gap - px(2.)).inset(px(1.)).radius(px(3.));
                            bar.styles(|s| s.track(|t| t.width(gap)).thumb(|t| t.width(px(4.)).inset(px(2.)).radius(px(2.))).thumb_hover(wide).thumb_active(wide))
                        } else {
                            bar
                        }
                    }),
            );
        crate::zoom::rem_scaled(factor, sidebar).into_any_element()
    }

    /// Folds the projects where nothing is at work, unfolds the others and
    /// closes the Paused lines; when that is how they are already, unfolds
    /// them all (the Paused lines stay closed).
    pub(crate) fn fold_idle_projects(&mut self, cx: &mut Context<Self>) {
        let at_work: Vec<bool> = (0..self.projects.len()).map(|pi| self.at_work(pi, cx)).collect();
        let folded = self.sidebar.open_paused.is_empty() && self.projects.iter().zip(&at_work).all(|(p, at_work)| p.collapsed == !at_work);
        for (p, at_work) in self.projects.iter_mut().zip(at_work) {
            p.collapsed = !folded && !at_work;
        }
        self.sidebar.open_paused.clear();
        self.save_later(cx);
        cx.notify();
    }

    /// Whether something in a project is at work: an agent running, done
    /// with its turn too (not paused), a
    /// task being made or ended, or the task in view. Paused ones are not.
    fn at_work(&self, pi: usize, cx: &App) -> bool {
        self.projects[pi].tasks.iter().any(|t| {
            t.live.busy.is_some() || self.active.as_deref() == Some(t.path.as_path()) || t.live.view.as_ref().is_some_and(|v| v.read(cx).agent_is_up())
        })
    }

    /// The ⋯ of the sidebar's top: how the projects are sorted, how much
    /// room a task takes, and whether agents' own worktrees are listed.
    fn view_button(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        Button::new(id)
            .xsmall()
            .ghost()
            .child(svg().path("side-icons/ellipsis.svg").size(spx(15.)).text_color(cx.theme().muted_foreground))
            .tooltip("Sort the projects, how much room a task takes")
            .dropdown_menu(move |menu, window, cx| {
                let now = density();
                let (sides, open_children) = crate::state::with_settings(|s| (s.show_side_worktrees, s.subagents_open));
                let groups = grouped();
                let this = this.clone();
                menu.submenu("Sort projects", window, cx, move |menu, _, _| {
                    let sort = |by: SortBy| {
                        let this = this.clone();
                        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = this.update(cx, |w, cx| w.sort_projects(by, cx));
                        }
                    };
                    menu.item(PopupMenuItem::new("Recently used").on_click(sort(SortBy::Used)))
                        .item(PopupMenuItem::new("Most active: commits in 30 days").on_click(sort(SortBy::Active)))
                        .separator()
                        .item(PopupMenuItem::new("By name").on_click(sort(SortBy::Name)))
                        .item(PopupMenuItem::new("By path").on_click(sort(SortBy::Path)))
                })
                .submenu("Rows", window, cx, move |menu, _, _| rows_menu(menu, now))
                .separator()
                .item(PopupMenuItem::new("Tasks, reviews and questions apart").checked(groups).on_click(move |_, _, cx| {
                    let mut settings = crate::state::settings();
                    set_grouped(&mut settings, !groups);
                    crate::state::set_settings(settings);
                    cx.refresh_windows();
                }))
                .item(PopupMenuItem::new("Worktrees made by agents").checked(sides).on_click(move |_, _, cx| {
                    let mut settings = crate::state::settings();
                    settings.show_side_worktrees = !sides;
                    crate::state::set_settings(settings);
                    cx.refresh_windows();
                }))
                .item(PopupMenuItem::new("Subagents unfolded").checked(open_children).on_click(move |_, _, cx| {
                    let mut settings = crate::state::settings();
                    settings.subagents_open = !open_children;
                    crate::state::set_settings(settings);
                    cx.refresh_windows();
                }))
            })
    }

    /// The projects sorted once, as the ⋯ menu asks; dragging one puts it
    /// elsewhere again. Most active is read from git in the background:
    /// commits on any branch in the last 30 days, the recently used first
    /// among equals.
    pub(crate) fn sort_projects(&mut self, by: SortBy, cx: &mut Context<Self>) {
        let used = |p: &crate::workspace::Project| std::cmp::Reverse(p.tasks.iter().map(|t| t.last_active).max().unwrap_or(0));
        match by {
            SortBy::Name => self.order_projects(|p| p.name.to_lowercase(), cx),
            SortBy::Path => self.order_projects(|p| p.path.to_string_lossy().to_lowercase(), cx),
            SortBy::Used => self.order_projects(used, cx),
            SortBy::Active => {
                let paths: Vec<std::path::PathBuf> = self.projects.iter().filter(|p| !p.chats).map(|p| p.path.clone()).collect();
                cx.spawn(async move |this, cx| {
                    let counts: std::collections::HashMap<std::path::PathBuf, u64> = cx
                        .background_spawn(async move {
                            paths
                                .into_iter()
                                .map(|path| {
                                    let n = crate::hostfs::run(&path, "git", &["rev-list", "--count", "--all", "--since=30.days.ago"], &[], None)
                                        .ok()
                                        .filter(|out| out.success())
                                        .and_then(|out| String::from_utf8_lossy(&out.stdout).trim().parse().ok())
                                        .unwrap_or(0);
                                    (path, n)
                                })
                                .collect()
                        })
                        .await;
                    let _ = this.update(cx, |w, cx| w.order_projects(|p| (std::cmp::Reverse(counts.get(&p.path).copied().unwrap_or(0)), used(p)), cx));
                })
                .detach();
            }
        }
    }

    fn order_projects<K: Ord>(&mut self, key: impl Fn(&crate::workspace::Project) -> K, cx: &mut Context<Self>) {
        for to in 0..self.projects.len() {
            let from = (to..self.projects.len()).min_by_key(|&i| key(&self.projects[i])).unwrap_or(to);
            self.move_project(from, to, cx);
        }
        self.save_later(cx);
    }

    /// What the search finds in a task: each of its words in a field of
    /// the task (its title, note, branch, links, PR, prompt), and which of
    /// its questions (their names, notes, what was asked and answered) have
    /// them all. Its fields are read again only when what they are made of
    /// changed (`search_stamp`), and searched again for a new query: not
    /// every frame, nor every save.
    pub(super) fn searched(&self, pi: usize, ti: usize, query: &str, cx: &App) -> (bool, Rc<std::collections::HashSet<u32>>) {
        let t = &self.projects[pi].tasks[ti];
        let stamp = self.search_stamp(pi, ti, cx);
        let mut all = self.sidebar.found.borrow_mut();
        let fresh = all.get(&t.path).is_none_or(|s| s.stamp != stamp);
        if fresh {
            let questions = t.questions.iter().map(|q| (q.id, crate::workspace::notes::question_fields(q))).collect();
            all.insert(t.path.clone(), Searched { stamp, task: self.task_fields(pi, ti, cx), questions, query: None, hit: false, questions_hit: Rc::default() });
            // Of tasks gone: not kept.
            let tasks: usize = self.projects.iter().map(|p| p.tasks.len()).sum();
            if all.len() > tasks + 32 {
                all.retain(|path, _| self.find(path).is_some());
            }
        }
        let Some(searched) = all.get_mut(&t.path) else { return (false, Rc::default()) };
        if searched.query.as_deref() != Some(query) {
            let words = crate::found::words(query);
            searched.hit = searched.task.matches(&words);
            searched.questions_hit = Rc::new(searched.questions.iter().filter(|(_, f)| f.matches(&words)).map(|(n, _)| *n).collect());
            searched.query = Some(query.to_string());
        }
        (searched.hit, searched.questions_hit.clone())
    }

    /// What a task's fields for a search are made of, told short: the
    /// texts that are short whole, the long ones by their length and by
    /// when they last changed (a question's last answer, to the minute).
    fn search_stamp(&self, pi: usize, ti: usize, cx: &App) -> u64 {
        use std::hash::{Hash as _, Hasher as _};
        let t = &self.projects[pi].tasks[ti];
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.task_title(pi, ti, cx), &t.memo, &t.branch, t.prompt.len()).hash(&mut h);
        for l in &t.links {
            (&l.key, &l.title, &l.url).hash(&mut h);
        }
        t.live.pr.as_ref().map(|pr| (pr.number, &pr.url)).hash(&mut h);
        for q in &t.questions {
            (q.id, &q.title, &q.memo, q.prompt.len(), q.answer.len(), q.active, q.closed).hash(&mut h);
        }
        h.finish()
    }

    /// Whether the search finds one of the task's questions, open or closed.
    fn question_matches(&self, pi: usize, ti: usize, query: &str, cx: &App) -> bool {
        !query.is_empty() && !self.searched(pi, ti, query, cx).1.is_empty()
    }

    pub(super) fn question_found(&self, pi: usize, ti: usize, n: u32, query: &str, cx: &App) -> bool {
        self.searched(pi, ti, query, cx).1.contains(&n)
    }

    fn task_matches(&self, pi: usize, ti: usize, query: &str, cx: &App) -> bool {
        self.searched(pi, ti, query, cx).0
    }

    /// What a task is called in the list: its own title, or for the main
    /// thread (and untitled worktrees) the agent's session title.
    pub(crate) fn task_title(&self, pi: usize, ti: usize, cx: &App) -> String {
        let t = &self.projects[pi].tasks[ti];
        if !t.group.is_empty() {
            return format!("{} · {}", t.label(), crate::workspace::variants::letter(t.variant));
        }
        if !t.title.is_empty() {
            return t.title.clone();
        }
        let agent = t
            .live.view
            .as_ref()
            .and_then(|v| v.read(cx).agent_title(cx))
            .map(|s| clean_title(&s))
            // Until the agent names itself the terminal shows the command line.
            .filter(|s| !s.is_empty() && !s.contains(" --settings ") && s != "Claude Code" && s != "OpenCode");
        agent.unwrap_or_else(|| if t.main { "main".into() } else { t.branch.clone() })
    }

    /// Tasks whose agent waits for an answer or finished while out of view:
    /// an inbox, empty most of the time, most recent first.
    fn active_rows(&self, cx: &App) -> Vec<(usize, usize)> {
        let mut rows: Vec<(usize, usize)> = Vec::new();
        for (pi, p) in self.projects.iter().enumerate() {
            for (ti, t) in p.tasks.iter().enumerate() {
                let unread = t.questions.iter().any(|q| q.closed == 0 && q.unread);
                // A variant that is done waits for the others: the group
                // is looked at once, when all of it is ready.
                let waiting = unread || self.task_asks(pi, ti, cx) || t.live.view.as_ref().is_some_and(|v| v.read(cx).unseen && (t.group.is_empty() || self.group_settled(&t.group, cx)));
                // Its agent's tab behind a question's or a file's: what it did is not in view.
                let in_view = (self.active.as_deref() == Some(t.path.as_path()) && t.live.view.as_ref().is_none_or(|v| v.read(cx).agent_in_sight(crate::task::Who::Main)))
                    || (!t.group.is_empty() && self.active_group.as_deref() == Some(t.group.as_str()));
                if waiting && (!in_view || unread) && self.shows(pi, ti) {
                    rows.push((pi, ti));
                }
            }
        }
        rows.sort_by_key(|&(pi, ti)| std::cmp::Reverse(self.projects[pi].tasks[ti].last_active));
        rows
    }

    /// Whether a task's agent, a question of its or its database query asks something of you.
    fn task_asks(&self, pi: usize, ti: usize, cx: &App) -> bool {
        self.projects[pi].tasks[ti].live.view.as_ref().is_some_and(|v| {
            let v = v.read(cx);
            matches!(v.agent.status, AgentStatus::NeedsInput(_)) || v.question_asks().is_some() || v.asks_db()
        })
    }

    /// Alt+Down: the task that waits for you, the questions first, then the
    /// finished ones, the longest waiting first; into its agent.
    pub fn next_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows = self.active_rows(cx);
        rows.reverse();
        rows.sort_by_key(|&(pi, ti)| !self.task_asks(pi, ti, cx));
        let Some(&(pi, ti)) = rows.first() else {
            gpui_kit::component::WindowExt::push_notification(window, gpui_kit::component::notification::Notification::info("No task waits for you."), cx);
            return;
        };
        let path = self.projects[pi].tasks[ti].path.clone();
        // Its question, when the task's own agent does not ask.
        let question = self.projects[pi].tasks[ti].live.view.as_ref().map(|v| v.read(cx)).filter(|v| !matches!(v.agent.status, AgentStatus::NeedsInput(_))).and_then(|v| v.question_asks());
        let question = question.or_else(|| self.projects[pi].tasks[ti].questions.iter().find(|q| q.closed == 0 && q.unread).map(|q| q.id));
        if let Some(n) = question {
            return self.show_question(&path, n, window, cx);
        }
        self.show_task(&path, window, cx);
    }

}

/// What the sidebar shows and how: its width or rail, what is folded or open in it, the pointer on it.
pub(crate) struct Sidebar {
    pub active_collapsed: bool,
    pub starred_collapsed: bool,
    pub sidebar_width: Pixels,
    /// The sidebar drawn as a narrow rail, dragged that narrow; and whether
    /// the whole of it is open over the task for the pointer on it.
    pub sidebar_rail: bool,
    pub sidebar_peek: bool,
    peek_wait: Task<()>,
    /// Whether the pointer is on the rail or the sidebar open from it, as last told.
    peek_hovered: bool,
    /// The rail's width, as dragged between its narrowest and the sidebar's.
    pub rail_width: Pixels,
    /// The divider between the sidebar (or the rail) and the task: one for both, so a drag goes on as one becomes the other.
    pub(crate) sidebar_split: Entity<gpui_kit::component::resizable::ResizableState>,
    /// The row of the rail shown whole under the pointer, as a dock's icon grows, and its wait.
    rail_flyout: Option<RailKey>,
    rail_flyout_wait: Task<()>,
    rail_flyout_coming: Option<RailKey>,
    /// Where the shown row of the rail and its whole were drawn, and whether the pointer was last on either.
    rail_geom: Rc<RailGeom>,
    /// What the shown row is of: its task's or project's path.
    rail_flyout_of: Option<std::path::PathBuf>,
    /// The row of the rail under the pointer, and whether the rail is being scrolled.
    rail_hovered: Option<RailKey>,
    rail_scrolling: bool,
    pub rail_scroll: ScrollHandle,
    /// Filters the sidebar's tasks.
    pub search: Entity<InputState>,
    /// Filters Tickets' tickets: a search of its own, as what it finds is.
    pub ticket_search: Entity<InputState>,
    /// The sidebar's list, for its scrollbar.
    pub sidebar_scroll: ScrollHandle,
    /// A chat is being dragged: the spaces it can be dropped into show
    /// (sidebar). Set when its drag begins, read while one is on.
    pub chat_dragged: Rc<std::cell::Cell<bool>>,
    /// Groups folded in the sidebar.
    pub collapsed_groups: std::collections::HashSet<String>,
    /// The agents' worktrees shown under a task (or a project's path, for
    /// those in temporary places): folded until opened.
    pub open_sides: std::collections::HashSet<PathBuf>,
    /// An agent's subagents opened or folded here, against Settings' way (sidebar.rs).
    pub children_folds: std::collections::HashMap<(PathBuf, crate::task::Who), bool>,
    /// Tasks whose results found in their folder are listed open (sidebar.rs).
    pub results_open: std::collections::HashSet<PathBuf>,
    /// The projects whose Paused line is open, by their path.
    pub open_paused: std::collections::HashSet<PathBuf>,
    /// The task whose menu a right click opened: its tooltip would cover
    /// the menu, so it is not shown till the pointer leaves the row.
    pub menu_on: Option<PathBuf>,
    /// What the search read of each task and found in it (`searched`).
    found: std::cell::RefCell<std::collections::HashMap<PathBuf, Searched>>,
}

/// A task's fields as the search reads them, while they stay as they were
/// (`stamp`), and what the last query found in them.
pub(crate) struct Searched {
    stamp: u64,
    task: crate::found::Fields,
    questions: Vec<(u32, crate::found::Fields)>,
    query: Option<String>,
    hit: bool,
    questions_hit: Rc<std::collections::HashSet<u32>>,
}

impl Sidebar {
    pub(crate) fn new(saved: &crate::state::State, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self {
            active_collapsed: saved.active_collapsed,
            starred_collapsed: saved.starred_collapsed,
            sidebar_width: px(saved.sidebar_width.unwrap_or(crate::style::Look::of(&saved.settings.style).sidebar_first)),
            sidebar_rail: saved.sidebar_rail,
            rail_width: px(saved.rail_width.unwrap_or(f32::from(RAIL))).clamp(RAIL_MIN, RAIL_MAX),
            sidebar_split: cx.new(|_| gpui_kit::component::resizable::ResizableState::default()),
            search: {
                let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search tasks…"));
                cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
                search
            },
            ticket_search: {
                let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search tickets…"));
                // Cleared, what was folded for it is gone: the next search opens all again.
                cx.subscribe(&search, |this, search, _: &InputEvent, cx| {
                    if search.read(cx).value().trim().is_empty() {
                        this.tickets.searched = Default::default();
                    }
                    cx.notify()
                })
                .detach();
                search
            },
            sidebar_peek: Default::default(),
            peek_wait: Task::ready(()),
            peek_hovered: Default::default(),
            rail_flyout: Default::default(),
            rail_flyout_wait: Task::ready(()),
            rail_flyout_coming: Default::default(),
            rail_geom: Default::default(),
            rail_flyout_of: Default::default(),
            rail_hovered: Default::default(),
            rail_scrolling: Default::default(),
            rail_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            chat_dragged: Default::default(),
            collapsed_groups: Default::default(),
            open_sides: Default::default(),
            children_folds: Default::default(),
            results_open: Default::default(),
            open_paused: Default::default(),
            menu_on: Default::default(),
            found: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests;

