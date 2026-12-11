//! The left sidebar: a search, the tasks that need you, then each project
//! with its tasks. Rows drag to reorder; right-click for the rest.

use std::path::PathBuf;

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::Input,
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    h_flex, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{agent::AgentStatus, task, workspace::Workspace};

#[derive(Clone)]
pub enum DraggedRow {
    Project { ix: usize, name: SharedString },
    /// `at`: its place in its project when the drag began.
    Task { project: usize, at: usize, path: PathBuf, name: SharedString },
}

impl Render for DraggedRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = match self {
            DraggedRow::Project { name, .. } | DraggedRow::Task { name, .. } => name.clone(),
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

fn set_density(to: &'static str, cx: &mut App) {
    let mut settings = crate::state::settings();
    settings.sidebar_density = to.into();
    crate::state::set_settings(settings);
    cx.refresh_windows();
}
pub const RAIL_BELOW: Pixels = px(120.);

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

/// Claude puts a spinner or mark before its session title ("✳ Fix login").
fn clean_title(title: &str) -> String {
    title.trim_start_matches(|c: char| !c.is_alphanumeric()).trim().to_string()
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
}

impl Workspace {
    pub fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let cards = crate::style::look().cards;
        // As high as its rows, inside what scrolls: a column held to the
        // panel's height would squeeze a row that clips (a truncated line) to nothing.
        let mut list = v_flex().id("sidebar-rows").min_h_full().pb_2();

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
                    let asks = t.view.as_ref().is_some_and(|v| matches!(v.read(cx).agent.status, AgentStatus::NeedsInput(_)));
                    if t.group.is_empty() || asks {
                        Some((pi, ti, false))
                    } else {
                        groups.insert(t.group.clone()).then_some((pi, ti, true))
                    }
                })
                .collect();
            if !rows.is_empty() || !proposals.is_empty() {
                let collapsed = self.active_collapsed;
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
                            this.active_collapsed = !this.active_collapsed;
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
                .flat_map(|(pi, p)| p.tasks.iter().enumerate().filter(|(_, t)| t.starred && t.side.is_none()).map(move |(ti, _)| (pi, ti)))
                .filter(|&(pi, ti)| self.shows(pi, ti) && !waiting.contains(&(pi, ti)))
                .collect();
            if !starred.is_empty() {
                let collapsed = self.starred_collapsed;
                let first = !above;
                above = true;
                let label = h_flex().gap_1().child(if collapsed { "▸" } else { "▾" }).child(div().text_color(STAR).child("★")).child("STARRED");
                let head = if cards { air_head(label, Some(starred.len()), cx).when(collapsed, |s| s.mb(px(0.))) } else { section_header(label, first, cx) };
                list = list.child(
                    head
                        .id("starred-header")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.starred_collapsed = !this.starred_collapsed;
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
                .filter(|&ti| self.shows(ci, ti) && p.tasks[ti].side.is_none() && (query.is_empty() || self.task_matches(ci, ti, &query, cx) || self.question_matches(ci, ti, &query)))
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
                    self.chat_dragged.set(false);
                }
                if self.chat_dragged.get() && !self.spaces.is_empty() {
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
        for pi in 0..self.projects.len() {
            let p = &self.projects[pi];
            let project_hit = query.is_empty() || p.name.to_lowercase().contains(&query);
            // A task's questions are listed under it: one found by its question is a row, the question under it.
            let tasks: Vec<usize> = (0..p.tasks.len())
                .filter(|&ti| self.shows(pi, ti) && (project_hit || self.task_matches(pi, ti, &query, cx) || self.question_matches(pi, ti, &query)))
                .collect();
            let questions_hit = !project_hit && (0..p.tasks.len()).any(|ti| self.shows(pi, ti) && self.question_matches(pi, ti, &query));
            // The agents' own worktrees go under the task they came from, or
            // at the end, folded; a search lists them as it finds them.
            let (sides, tasks): (Vec<usize>, Vec<usize>) = tasks.into_iter().partition(|&ti| p.tasks[ti].side.is_some());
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
                .filter_map(|&s| p.tasks[s].side.as_ref().and_then(|s| s.parent.as_deref()))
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
            let side_parent = |ti: usize| p.tasks[ti].side.as_ref().and_then(|s| s.parent.as_deref()).filter(|parent| parents.contains(parent));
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
                            let under: Vec<usize> = sides.iter().copied().filter(|&s| side_parent(s) == Some(p.tasks[ti].path.as_path())).collect();
                            list = self.render_sides(list, pi, p.tasks[ti].path.clone(), "", under, cx);
                        } else if groups.insert(group.clone()) {
                            list = list.child(self.render_group_row(pi, group, false, cx));
                            if !self.collapsed_groups.contains(group) {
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
                            .filter(|&(ti, hit)| hit || self.question_matches(pi, ti, &query))
                            .collect();
                        let count: usize = asking
                            .iter()
                            .map(|&(ti, hit)| p.tasks[ti].questions.iter().filter(|q| q.closed == 0 && (hit || q.title.to_lowercase().contains(&query))).count())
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
            for (host, more) in &self.more_elsewhere {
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
                                .child(div().flex_1().min_w_0().child(Input::new(&self.search).small().appearance(false).cleanable(true))),
                        ),
                        false => top
                            .px_2()
                            .py_1p5()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(div().flex_1().child(Input::new(&self.search).xsmall().appearance(false).cleanable(true))),
                    })
                    // Under the pointer: the projects where nothing runs fold, those where something does open.
                    .child(
                        div().invisible().group_hover("sidebar-top", |s| s.visible()).child(
                            Button::new("fold-idle")
                                .xsmall()
                                .ghost()
                                .child(svg().path("side-icons/chevrons-down-up.svg").size(spx(15.)).text_color(cx.theme().muted_foreground))
                                .tooltip("Fold the projects where nothing is at work and close the Paused lines; again, unfold all")
                                .on_click(cx.listener(|this, _, _, cx| this.fold_idle_projects(cx))),
                        ),
                    )
                    .child(div().invisible().group_hover("sidebar-top", |s| s.visible()).child(self.view_button("sidebar-view", cx)))
                    // Not while presenting: the window shows what was chosen, and nothing is added to it by a stray click.
                    // A chat of no project: begun at once, its agent's prompt in front.
                    .when(!self.is_presenting(), |row| {
                        row.child(
                            Button::new("new-chat")
                                .xsmall()
                                .ghost()
                                .child(svg().path("side-icons/message-square.svg").size(spx(15.)).text_color(cx.theme().muted_foreground))
                                .tooltip("New chat: with no project, in a folder of its own; taken into a project later")
                                .on_click(cx.listener(|this, _, window, cx| this.new_chat(String::new(), String::new(), String::new(), window, cx))),
                        )
                    })
                    .when(!self.is_presenting(), |row| {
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
                                        let (here, there) = (this.clone(), this.clone());
                                        menu.item(PopupMenuItem::new("A folder here…").icon(menu_icon("folder-plus")).on_click(move |_, window, cx| {
                                            let _ = here.update(cx, |w, cx| w.add_project_dialog(window, cx));
                                        }))
                                        .item(PopupMenuItem::new("On another machine…").icon(menu_icon("server")).on_click(move |_, window, cx| {
                                            let _ = there.update(cx, |w, cx| w.add_remote_project_dialog(window, cx));
                                        }))
                                    }
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(div().id("sidebar-list").size_full().overflow_y_scroll().track_scroll(&self.sidebar_scroll).child(list))
                    .child(gpui_kit::component::scroll::Scrollbar::vertical(&self.sidebar_scroll)),
            );
        crate::zoom::rem_scaled(factor, sidebar)
    }

    /// Folds the projects where nothing is at work, unfolds the others and
    /// closes the Paused lines; when that is how they are already, unfolds
    /// them all (the Paused lines stay closed).
    pub(crate) fn fold_idle_projects(&mut self, cx: &mut Context<Self>) {
        let at_work: Vec<bool> = (0..self.projects.len()).map(|pi| self.at_work(pi, cx)).collect();
        let folded = self.open_paused.is_empty() && self.projects.iter().zip(&at_work).all(|(p, at_work)| p.collapsed == !at_work);
        for (p, at_work) in self.projects.iter_mut().zip(at_work) {
            p.collapsed = !folded && !at_work;
        }
        self.open_paused.clear();
        self.save_later(cx);
        cx.notify();
    }

    /// Whether something in a project is at work: an agent running, done
    /// with its turn too (not paused), a
    /// task being made or ended, or the task in view. Paused ones are not.
    fn at_work(&self, pi: usize, cx: &App) -> bool {
        self.projects[pi].tasks.iter().any(|t| {
            t.busy.is_some() || self.active.as_deref() == Some(t.path.as_path()) || t.view.as_ref().is_some_and(|v| v.read(cx).agent_is_up())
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
                .submenu("Rows", window, cx, move |menu, _, _| {
                    let dense = |to: &'static str| move |_: &ClickEvent, _: &mut Window, cx: &mut App| set_density(to, cx);
                    menu.item(PopupMenuItem::new("Compact").checked(now == Density::Compact).on_click(dense("compact")))
                        .item(PopupMenuItem::new("Default").checked(now == Density::Default).on_click(dense("default")))
                        .item(PopupMenuItem::new("Comfortable").checked(now == Density::Comfortable).on_click(dense("comfortable")))
                })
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

    /// The divider dragged, and let go when `done`: narrower than a sidebar
    /// goes it is a rail, wider than a rail goes the sidebar, at once.
    pub(crate) fn sidebar_dragged(&mut self, width: Pixels, done: bool, cx: &mut Context<Self>) {
        let was = self.sidebar_rail;
        if self.sidebar_rail && width > RAIL_MAX {
            self.sidebar_rail = false;
        } else if !self.sidebar_rail && width < RAIL_BELOW {
            self.sidebar_rail = true;
        }
        if was != self.sidebar_rail {
            self.rail_dismiss(cx);
        }
        if self.sidebar_rail {
            self.rail_width = width.clamp(RAIL_MIN, RAIL_MAX);
        } else {
            self.sidebar_width = width;
        }
        if done {
            self.save_later(cx);
        }
        if done || was != self.sidebar_rail {
            cx.notify();
        }
    }

    /// The sidebar as a rail when it was dragged that narrow, and while
    /// presenting: the tasks are there, their names are not.
    pub fn sidebar_is_rail(&self) -> bool {
        self.sidebar_rail || (self.is_presenting() && crate::state::with_settings(|s| s.present_rail))
    }

    /// Opens or closes the whole sidebar over the task, after a while: the
    /// pointer that crosses the rail, or clicks a task on it, opens
    /// nothing, and one that slips off the edge for an instant closes nothing.
    pub fn peek_sidebar(&mut self, open: bool, window: &Window, cx: &mut Context<Self>) {
        self.peek_hovered = open;
        // Not closed under a search being typed.
        let searching = !open && self.search.read(cx).focus_handle(cx).is_focused(window);
        let rest = crate::state::with_settings(|s| s.rail_open_ms);
        // Set never to open: the rail alone, for going from task to task.
        if open == self.sidebar_peek || searching || (open && rest == 0) {
            self.peek_wait = Task::ready(());
            return;
        }
        // A while on the rail before it opens: until then the rail is for
        // going from task to task, and nothing moves under the pointer.
        let wait = std::time::Duration::from_millis(if open { u64::from(rest) } else { 300 });
        self.peek_wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // A row's menu is drawn over the task, not over the sidebar: the pointer on it has
            // not left, and the sidebar going would take the menu with it. Waited out, for a
            // while at most; then it goes unless the pointer is back.
            if !open && menu_waited_out(cx).await && this.read_with(cx, |this, _| this.peek_hovered).unwrap_or(false) {
                return;
            }
            // A menu of the rail is up: it is what was asked for, not the sidebar.
            if open && gpui_kit::component::menu::context_menu_open() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.sidebar_peek = open;
                cx.notify();
            });
        });
    }

    /// The rail: a mark for each task that is shown, the one in hand lit,
    /// and how its agent is and how full its context.
    pub fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.rail_geom.drawn.set(false);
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
                let by = self.find(&parent).map(|(pi, ti)| self.projects[pi].tasks[ti].label()).unwrap_or_default();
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
                            this.peek_wait = Task::ready(());
                            this.sidebar_peek = true;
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
            .flat_map(|(pi, p)| p.tasks.iter().enumerate().filter(|(_, t)| t.starred && t.side.is_none()).map(move |(ti, _)| (pi, ti)))
            .filter(|&(pi, ti)| self.shows(pi, ti) && !waiting.contains(&(pi, ti)))
            .collect();
        if !starred.is_empty() {
            rail = rail.child(heading("STARRED", muted));
            for (pi, ti) in starred {
                rail = rail.child(self.render_rail_row(pi, ti, "starred", dialed, cx));
            }
        }
        for (pi, project) in self.projects.iter().enumerate() {
            let tasks: Vec<usize> = (0..project.tasks.len()).filter(|&ti| self.shows(pi, ti) && project.tasks[ti].side.is_none()).collect();
            if tasks.is_empty() {
                continue;
            }
            // As in the list: a folded project is its name, its paused tasks wait out of the way
            // unless its Paused line is open there.
            let folded = project.collapsed;
            let paused_open = self.open_paused.contains(&project.path);
            let tasks: Vec<usize> = if folded {
                Vec::new()
            } else {
                tasks.into_iter().filter(|&ti| paused_open || !self.waits_paused(pi, ti) || self.active.as_deref() == Some(project.tasks[ti].path.as_path())).collect()
            };
            let running = project.tasks.iter().filter(|t| t.view.as_ref().is_some_and(|v| v.read(cx).runs_own_agent())).count();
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
                    .when(self.rail_shows(RailKey::Project(pi)), |head| head.child(drawn_at(self.rail_geom.row_setter())))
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
        if self.rail_flyout.is_some() && !self.rail_geom.drawn.get() {
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.rail_flyout.is_some() && !this.rail_geom.drawn.get() {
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
                            .track_scroll(&self.rail_scroll)
                            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| this.rail_scrolled(cx)))
                            .child(rail),
                    )
                    .child(gpui_kit::component::scroll::Scrollbar::vertical(&self.rail_scroll)),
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
        self.rail_flyout == Some(key) && self.rail_key_path(key) == self.rail_flyout_of.as_deref()
    }

    /// A row's whole shown, or none; where the last one was is forgotten.
    fn rail_show(&mut self, key: Option<RailKey>, cx: &mut Context<Self>) {
        self.rail_flyout_of = key.and_then(|k| self.rail_key_path(k).map(std::path::Path::to_path_buf));
        if self.rail_flyout != key {
            self.rail_geom.row.set(None);
            self.rail_geom.whole.set(None);
        }
        self.rail_flyout = key;
        self.rail_geom.shown.set(key.is_some());
        // Shown for a row under the pointer: on it until a move says otherwise.
        self.rail_geom.inside.set(key.is_some());
        cx.notify();
    }

    /// No whole, and none coming: the pointer went out of the window, a
    /// click landed elsewhere, the rail scrolled or stopped being one.
    pub(crate) fn rail_dismiss(&mut self, cx: &mut Context<Self>) {
        self.rail_flyout_wait = Task::ready(());
        self.rail_flyout_coming = None;
        if self.rail_flyout.is_some() {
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
            self.rail_hovered = Some(key);
        } else if self.rail_hovered == Some(key) {
            self.rail_hovered = None;
        }
        // Scrolling: rows pass under the pointer; the one it rests on is shown when the rail stops.
        if self.rail_scrolling {
            return;
        }
        if !on {
            if self.rail_flyout_coming == Some(key) {
                self.rail_flyout_coming = None;
                self.rail_flyout_wait = Task::ready(());
            }
            return;
        }
        if self.rail_shows(key) {
            self.rail_flyout_wait = Task::ready(());
            return;
        }
        if self.rail_flyout.is_some() {
            self.rail_flyout_wait = Task::ready(());
            self.rail_flyout_coming = None;
            self.rail_show(Some(key), cx);
            return;
        }
        self.rail_flyout_coming = Some(key);
        self.rail_flyout_wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
            let _ = this.update(cx, |this, cx| {
                this.rail_flyout_coming = None;
                this.rail_show(Some(key), cx);
            });
        });
    }

    /// The rail scrolled (a wheel, two fingers on a touchpad): the row goes
    /// from under a pointer that has not moved, so its whole goes too; the
    /// row the pointer is on when the scrolling stops is shown then.
    fn rail_scrolled(&mut self, cx: &mut Context<Self>) {
        self.rail_dismiss(cx);
        self.rail_scrolling = true;
        self.rail_flyout_wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(350)).await;
            let _ = this.update(cx, |this, cx| {
                this.rail_scrolling = false;
                if let Some(key) = this.rail_hovered {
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
        if self.rail_flyout.is_none() || self.rail_flyout_coming.is_some() {
            return;
        }
        if inside {
            self.rail_flyout_wait = Task::ready(());
            return;
        }
        self.rail_flyout_wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(180)).await;
            menu_waited_out(cx).await;
            let _ = this.update(cx, |this, cx| {
                if !this.rail_geom.holds() {
                    this.rail_show(None, cx);
                }
            });
        });
    }

    /// The rail's ear for the pointer, wherever it is in the window, while a
    /// row is shown whole: listened to as events go down, before a menu or
    /// a dialog over the rail can keep one to itself.
    fn rail_listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (geom, this) = (self.rail_geom.clone(), cx.weak_entity());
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
        self.rail_geom.drawn.set(true);
        WHOLE_ROWS.with(|w| w.set(true));
        let whole = match key {
            RailKey::Task(pi, ti, section) => self.render_task(pi, ti, if section == "waiting" { Place::Front } else { Place::List }, cx),
            RailKey::Project(pi) => self.render_project(pi, true, true, cx),
        };
        WHOLE_ROWS.with(|w| w.set(false));
        let width = px(320.);
        let cards = crate::style::look().cards;
        let geom = self.rail_geom.clone();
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
        let front = t.view.as_ref().filter(|_| in_hand).map_or_else(Vec::new, |v| v.read(cx).questions_in_front());
        let focused = self.front_row(pi, ti, cx);
        for q in t.questions.iter().filter(|q| q.closed == 0) {
            let n = q.id;
            let v = t.view.as_ref().map(|view| view.read(cx));
            let agent = v.and_then(|v| v.agent_of(crate::task::Who::Question(n)));
            let asks = agent.is_some_and(|a| matches!(a.status, AgentStatus::NeedsInput(_)));
            if rows == QuestionRows::Needed && !asks && !q.unread {
                continue;
            }
            let asleep = v.is_none_or(|v| v.question_asleep(n));
            let glyph = agent.and_then(|a| task::status_glyph(&a.status, cx)).filter(|_| !asleep && !q.unread);
            let state = if q.unread && !asks {
                "answered".to_string()
            } else if asleep {
                "asleep".to_string()
            } else {
                agent.and_then(|a| a.doing.clone()).unwrap_or_default()
            };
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
                    .child(svg().path("side-icons/message-circle-question-mark.svg").size(self.rail_px(11., 12., cx)).flex_none().text_color(icon))
                    .children(glyph.map(|(glyph, mark)| div().flex_none().text_color(mark).child(glyph)))
                    .child(div().flex_1().min_w_0().truncate().child(q.title.clone()))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(told.clone()).build(window, cx))
                    .when(q.unread, |row| {
                        let path = t.path.clone();
                        row.on_hover(cx.listener(move |this, on: &bool, _, cx| this.hover_answer(&path, n, *on, cx)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.show_question(&path, n, window, cx)))
                    .context_menu({
                        let (title, answer) = (q.title.clone(), q.answer.clone());
                        move |menu, _, _| menu.item(crate::copying::item("Copy title", title.clone())).when(!answer.is_empty(), |menu| menu.item(crate::copying::item("Copy answer", answer.clone())))
                    }),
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
                let fill = self.usage.get(&path).map_or(0., |(_, usage)| usage.fill());
                let in_hand = self.active.as_deref() == Some(path.as_path());
                // Paused: no agent runs for it. Told apart from one that rests, which has the same circle in the list.
                let paused = task.paused();
                let (glyph, unseen) = match &task.view {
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
                        .when(self.rail_shows(key), |row| row.child(drawn_at(self.rail_geom.row_setter())))
                        .children(flyout)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // Gone to a task: the rail did its work, and does not open over it.
                            this.peek_wait = Task::ready(());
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
        if let Some(busy) = &task.busy {
            return Some((busy.to_string(), None));
        }
        // Paused is told by the sign before the name and its color: of these there can be many, and they keep to one line.
        let view = task.view.as_ref()?;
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
        if let Some(view) = &task.view {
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
        if let Some(pr) = task.pr.as_ref().filter(|_| self.projects[pi].values().pull_requests) {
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

    /// Whether one of the task's questions, open or closed, is named so.
    fn question_matches(&self, pi: usize, ti: usize, query: &str) -> bool {
        !query.is_empty() && self.projects[pi].tasks[ti].questions.iter().any(|q| q.title.to_lowercase().contains(query))
    }

    fn task_matches(&self, pi: usize, ti: usize, query: &str, cx: &App) -> bool {
        let t = &self.projects[pi].tasks[ti];
        let title = self.task_title(pi, ti, cx).to_lowercase();
        title.contains(query) || t.branch.to_lowercase().contains(query) || t.links.iter().any(|l| l.key.to_lowercase().contains(query))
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
            .view
            .as_ref()
            .and_then(|v| v.read(cx).agent_title(cx))
            .map(|s| clean_title(&s))
            // Until the agent names itself the terminal shows the command line.
            .filter(|s| !s.is_empty() && !s.contains(" --settings ") && s != "Claude Code");
        agent.unwrap_or_else(|| if t.main { "main".into() } else { t.branch.clone() })
    }

    /// Tasks whose agent waits for an answer or finished while out of view:
    /// an inbox, empty most of the time, most recent first.
    fn active_rows(&self, cx: &App) -> Vec<(usize, usize)> {
        let mut rows: Vec<(usize, usize)> = Vec::new();
        for (pi, p) in self.projects.iter().enumerate() {
            for (ti, t) in p.tasks.iter().enumerate() {
                let unread = t.questions.iter().any(|q| q.closed == 0 && q.unread);
                let waiting = unread || t.view.as_ref().is_some_and(|v| {
                    let v = v.read(cx);
                    let asks = matches!(v.agent.status, AgentStatus::NeedsInput(_)) || v.question_asks().is_some();
                    // A variant that is done waits for the others: the group
                    // is looked at once, when all of it is ready.
                    asks || v.unseen && (t.group.is_empty() || self.group_settled(&t.group, cx))
                });
                // Its agent's tab behind a question's or a file's: what it did is not in view.
                let in_view = (self.active.as_deref() == Some(t.path.as_path()) && t.view.as_ref().is_none_or(|v| v.read(cx).agent_in_sight(crate::task::Who::Main)))
                    || (!t.group.is_empty() && self.active_group.as_deref() == Some(t.group.as_str()));
                if waiting && (!in_view || unread) && self.shows(pi, ti) {
                    rows.push((pi, ti));
                }
            }
        }
        rows.sort_by_key(|&(pi, ti)| std::cmp::Reverse(self.projects[pi].tasks[ti].last_active));
        rows
    }

    /// Alt+Down: the task that waits for you, the questions first, then the
    /// finished ones, the longest waiting first; into its agent.
    pub fn next_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows = self.active_rows(cx);
        let asks = |&(pi, ti): &(usize, usize), cx: &App| {
            self.projects[pi].tasks[ti].view.as_ref().is_some_and(|v| {
                let v = v.read(cx);
                matches!(v.agent.status, AgentStatus::NeedsInput(_)) || v.question_asks().is_some()
            })
        };
        rows.reverse();
        rows.sort_by_key(|row| !asks(row, cx));
        let Some(&(pi, ti)) = rows.first() else {
            gpui_kit::component::WindowExt::push_notification(window, gpui_kit::component::notification::Notification::info("No task waits for you."), cx);
            return;
        };
        let path = self.projects[pi].tasks[ti].path.clone();
        // Its question, when the task's own agent does not ask.
        let question = self.projects[pi].tasks[ti].view.as_ref().map(|v| v.read(cx)).filter(|v| !matches!(v.agent.status, AgentStatus::NeedsInput(_))).and_then(|v| v.question_asks());
        let question = question.or_else(|| self.projects[pi].tasks[ti].questions.iter().find(|q| q.closed == 0 && q.unread).map(|q| q.id));
        if let Some(n) = question {
            return self.show_question(&path, n, window, cx);
        }
        self.show_task(&path, window, cx);
    }

    /// What a project's menu offers: from its row in the list (a right click, and its +) and from the rail.
    fn project_menu(&self, pi: usize) -> impl Fn(PopupMenu, WeakEntity<Workspace>) -> PopupMenu + Clone + 'static {
        let p = &self.projects[pi];
        let merged = p.tasks.iter().filter(|t| !t.main && t.side.is_none() && t.busy.is_none() && t.pr.as_ref().is_some_and(|pr| pr.state == crate::pr::PrState::Merged)).count();
        // Which agent its new tasks run, when there is a choice.
        let profiles: Vec<(String, String)> = crate::state::with_settings(|s| if s.several_agents() { s.agents.iter().map(|a| (a.id.clone(), a.name.clone())).collect() } else { Vec::new() });
        let project_agent = p.settings.agent.clone();
        // Not chosen here: what its space says, or Settings.
        let inherited = match p.resolved.from.agent {
            crate::layers::Layer::Space => format!("New tasks: as its space says ({})", Workspace::describe_value("agent", p.values())),
            _ => "New tasks: the default agent".to_string(),
        };
        let stale = if self.is_presenting() { 0 } else { p.merged_branches.len() };
        let closed_questions = p.tasks.iter().any(|t| t.main && t.questions.iter().any(|q| q.closed > 0));
        let chats = p.chats;
        let menu = move |menu: PopupMenu, this: WeakEntity<Workspace>| {
            // Chats: no main checkout, review, branches or settings of a project to speak of.
            if chats {
                let new = this.clone();
                return menu
                    .item(PopupMenuItem::new("New chat").icon(menu_icon("square-plus")).on_click(move |_, window, cx| {
                        let _ = new.update(cx, |w, cx| w.new_chat(String::new(), String::new(), String::new(), window, cx));
                    }))
                    .item(PopupMenuItem::new("From an archived chat…").icon(menu_icon("archive-restore")).on_click(move |_, window, cx| {
                        let _ = this.update(cx, |w, cx| w.archived_dialog(Some(pi), window, cx));
                    }));
            }
            let (profiles, project_agent, agent_w, inherited) = (profiles.clone(), project_agent.clone(), this.clone(), inherited.clone());
            let (settings, insights) = (this.clone(), this.clone());
            let (a, b, d) = (this.clone(), this.clone(), this.clone());
            let (archived, ask, asked, review) = (this.clone(), this.clone(), this.clone(), this.clone());
            let stale_w = this;
            menu.item(PopupMenuItem::new("Open main thread").icon(menu_icon("house")).on_click(move |_, window, cx| {
                let _ = a.update(cx, |w, cx| w.open_main(pi, window, cx));
            }))
            .separator()
            .item(PopupMenuItem::new("New task…").icon(menu_icon("square-plus")).on_click(move |_, window, cx| {
                let _ = b.update(cx, |w, cx| w.new_task_dialog(pi, window, cx));
                crate::learn::used("new_task", window, cx);
            }))
            .item(PopupMenuItem::new("Ask a question…").icon(menu_icon("message-circle-question-mark")).on_click(move |_, window, cx| {
                let _ = ask.update(cx, |w, cx| w.ask_question_dialog(pi, window, cx));
                crate::learn::used("ask_question", window, cx);
            }))
            .item(PopupMenuItem::new("Review…").icon(menu_icon("eye")).on_click(move |_, window, cx| {
                let _ = review.update(cx, |w, cx| w.review_dialog(pi, window, cx));
            }))
            // What was: closed questions, archived tasks.
            .separator()
            .when(closed_questions, |menu| {
                menu.item(PopupMenuItem::new("Closed questions…").icon(menu_icon("history")).on_click(move |_, window, cx| {
                    let _ = asked.update(cx, |w, cx| w.closed_questions_dialog(pi, window, cx));
                }))
            })
            .item(PopupMenuItem::new("From an archived task…").icon(menu_icon("archive-restore")).on_click(move |_, window, cx| {
                let _ = archived.update(cx, |w, cx| w.archived_dialog(Some(pi), window, cx));
            }))
            // Only when there is something to clean up, and how much.
            .when(merged > 0 || stale > 0, |menu| menu.separator())
            .when(merged > 0, |menu| {
                menu.item(PopupMenuItem::new(format!("Archive {merged} merged task{}…", if merged == 1 { "" } else { "s" })).icon(menu_icon("archive")).on_click(move |_, window, cx| {
                    let _ = d.update(cx, |w, cx| w.archive_merged(pi, window, cx));
                }))
            })
            .when(stale > 0, |menu| {
                menu.item(PopupMenuItem::new(format!("Delete remote branches of my merged PRs ({stale})…")).icon(menu_icon("git-branch-minus")).on_click(move |_, window, cx| {
                    let _ = stale_w.update(cx, |w, cx| w.merged_branches_dialog(pi, window, cx));
                }))
            })
            .separator()
            .when(!chats, |menu| {
                menu.item(PopupMenuItem::new("Insights").icon(menu_icon("lightbulb")).on_click(move |_, window, cx| {
                    let _ = insights.update(cx, |w, cx| w.insights(pi, window, cx));
                }))
            })
            .item(PopupMenuItem::new("Project settings…").icon(menu_icon("settings")).on_click(move |_, window, cx| {
                let _ = settings.update(cx, |w, cx| w.project_settings(pi, window, cx));
            }))
            .separator()
            .map(|mut menu| {
                if profiles.is_empty() {
                    return menu;
                }
                let w = agent_w.clone();
                menu = menu.item(PopupMenuItem::new(inherited).checked(project_agent.is_none()).on_click(move |_, _, cx| {
                    let _ = w.update(cx, |w, cx| w.set_project_agent(pi, None, cx));
                }));
                for (id, name) in &profiles {
                    let (to, w) = (id.clone(), agent_w.clone());
                    menu = menu.item(PopupMenuItem::new(format!("New tasks: {name}")).checked(project_agent.as_ref() == Some(id)).on_click(move |_, _, cx| {
                        let _ = w.update(cx, |w, cx| w.set_project_agent(pi, Some(to.clone()), cx));
                    }));
                }
                menu.separator()
            })
        };
        menu
    }

    /// What a right click on a task offers: the same from its row in the list and from the rail.
    fn task_menu(&self, pi: usize, ti: usize, cx: &mut Context<Self>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let task_title = self.task_title(pi, ti, cx);
        let t = &self.projects[pi].tasks[ti];
        let path = t.path.clone();
        let several = crate::state::with_settings(|s| s.several_agents());
        let this = cx.weak_entity();
        let (starred, main) = (t.starred, t.main);
        let (ready, side) = (t.busy.is_none(), t.side.is_some());
        let can_continue = several && t.side.is_none() && ready;
        let hand = crate::commands::InHand { chat: self.projects[pi].chats, ..crate::commands::InHand::basic(t) };
        let can = move |what| hand.allows(what);
        let named = move |what: T| crate::commands::sentence(what.name(hand.on(what)));
        use crate::commands::TaskCommand as T;
        let menu_path = path.clone();
        let branch = t.branch.clone();
        let ticket = t.ticket().cloned().filter(|_| crate::state::with_settings(|s| s.tickets));
        // A chat: taken into a project, put into a space; no branch or variants of its own to speak of.
        let chat = self.projects[pi].chats;
        let chat_spaces: Vec<(Option<String>, String, bool)> = match chat {
            true => std::iter::once((None, "All Spaces Only".to_string()))
                .chain(self.spaces.iter().map(|s| (Some(s.id.clone()), format!("Space {}", s.name))))
                .map(|(id, name)| {
                    let on = t.chat_space == id;
                    (id, name, on)
                })
                .collect(),
            false => Vec::new(),
        };
        let menu = move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            let (ticket, open_w, open_p, link_w, link_p) = (ticket.clone(), this.clone(), menu_path.clone(), this.clone(), menu_path.clone());
            let (follow_w, follow_p) = (this.clone(), menu_path.clone());
            let (a, b, c, d) = (this.clone(), this.clone(), this.clone(), this.clone());
            let (pa, pb, pc, pd) = (menu_path.clone(), menu_path.clone(), menu_path.clone(), menu_path.clone());
            let (e, f, pe, pf) = (this.clone(), this.clone(), menu_path.clone(), menu_path.clone());
            let (g, pg) = (this.clone(), menu_path.clone());
            let (h, ph) = (this.clone(), menu_path.clone());
            let branch = branch.clone();
            // What it is called and how it is found; its variants; its end.
            menu.when(can(T::Rename), |m| {
                m.item(PopupMenuItem::new(named(T::Rename)).icon(menu_icon("pencil")).on_click(move |_, window, cx| {
                    let _ = d.update(cx, |w, cx| w.rename_task_dialog(&pd, window, cx));
                }))
            })
            .item(PopupMenuItem::new(named(T::Star)).icon(menu_icon(if starred { "star-off" } else { "star" })).on_click(move |_, _, cx| {
                let _ = a.update(cx, |w, cx| w.toggle_star(&pa, cx));
            }))
            // A colleague's branch made a task of outside Review…, or a review no more.
            .when(can(T::Review), |m| {
                let (w, p) = (this.clone(), menu_path.clone());
                m.item(PopupMenuItem::new(named(T::Review)).icon(menu_icon("eye")).on_click(move |_, _, cx| {
                    let _ = w.update(cx, |w, cx| w.toggle_review(&p, cx));
                }))
            })
            .item(crate::copying::item(named(T::CopyTitle), task_title.clone()).icon(menu_icon("copy")))
            .when(can(T::CopyBranchName), |m| {
                m.item(PopupMenuItem::new(named(T::CopyBranchName)).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(branch.clone()));
                }))
            })
            .when(chat, |m| {
                let (w, p) = (this.clone(), menu_path.clone());
                let mut m = m.separator().item(PopupMenuItem::new("To a Project…").icon(menu_icon("folder-open")).on_click(move |_, window, cx| {
                    let _ = w.update(cx, |w, cx| w.to_project_dialog(&p, window, cx));
                }));
                // Of more than All: which space shows it.
                if chat_spaces.len() > 1 {
                    for (id, name, on) in chat_spaces.clone() {
                        let (w, p) = (this.clone(), menu_path.clone());
                        m = m.item(PopupMenuItem::new(name).checked(on).on_click(move |_, window, cx| {
                            let _ = w.update(cx, |w, cx| w.set_chat_space(&p, id.clone(), window, cx));
                        }));
                    }
                }
                // Into the system's trash, which Windows has none of here: archived there.
                if ready && !cfg!(windows) {
                    let (w, p) = (this.clone(), menu_path.clone());
                    m = m.item(PopupMenuItem::new("Delete Chat…").icon(menu_icon("trash")).on_click(move |_, window, cx| {
                        let _ = w.update(cx, |w, cx| w.delete_chat_dialog(&p, window, cx));
                    }));
                }
                m
            })
            // Its ticket: opened, its link and key copied; a link added by hand.
            .when_some(ticket, |m, ticket| {
                let key = ticket.key.clone();
                m.separator()
                    .item(PopupMenuItem::new(format!("Open {key}")).icon(menu_icon("external-link")).on_click(move |_, window, cx| {
                        let _ = open_w.update(cx, |w, cx| w.open_ticket(&open_p, window, cx));
                    }))
                    .when(!ticket.url.is_empty(), |m| m.item(crate::copying::item("Copy Ticket Link", ticket.url.clone())))
                    .item(crate::copying::item("Copy Ticket Key", key.clone()))
                    .item(PopupMenuItem::new("New Task for This Ticket…").on_click(move |_, window, cx| {
                        let _ = follow_w.update(cx, |w, cx| w.new_task_for_ticket(&follow_p, window, cx));
                    }))
            })
            .when(!main && !side, |m| {
                m.item(PopupMenuItem::new("Add a Link…").on_click(move |_, window, cx| {
                    let _ = link_w.update(cx, |w, cx| w.add_link_dialog(&link_p, window, cx));
                }))
            })
            .when(can(T::AnotherVariant), |m| {
                m.separator()
                    .item(PopupMenuItem::new(named(T::AnotherVariant)).icon(menu_icon("git-fork")).on_click(move |_, window, cx| {
                        let _ = e.update(cx, |w, cx| w.another_variant_dialog(&pe, window, cx));
                    }))
                    .when(can(T::KeepVariant), |m| {
                        m.item(PopupMenuItem::new(named(T::KeepVariant)).on_click(move |_, window, cx| {
                            let _ = f.update(cx, |w, cx| w.keep_variant_dialog(&pf, window, cx));
                        }))
                    })
            })
            .when(can_continue, |m| {
                m.when(main, |m| m.separator()).item(PopupMenuItem::new("Continue with another agent…").icon(menu_icon("bot")).on_click(move |_, window, cx| {
                    let _ = g.update(cx, |w, cx| w.continue_with_dialog(&pg, window, cx));
                }))
            })
            .when(can(T::Pause) || can(T::Archive) || can(T::RemoveSide), |m| m.separator())
            // Pause stops what runs and keeps the task; Archive is the end
            // of one, which a restore takes up again.
            .when(can(T::Pause), |m| {
                m.item(PopupMenuItem::new("Pause").icon(menu_icon("pause")).on_click(move |_, window, cx| {
                    let _ = b.update(cx, |w, cx| w.end_with_children(&pb, false, window, cx));
                }))
            })
            // Archived and kept, back on a day: a task to come back to.
            .when(can(T::Defer), |m| {
                m.item(PopupMenuItem::new("Defer…").icon(menu_icon("clock")).on_click(move |_, window, cx| {
                    let _ = h.update(cx, |w, cx| w.defer_task(&ph, window, cx));
                }))
            })
            .when(can(T::Archive) || can(T::RemoveSide), |m| {
                // In a row of its own the task needs no naming: "Pause", not "Pause task".
                m.item(PopupMenuItem::new(if side { "Remove" } else { "Archive" }).icon(menu_icon(if side { "trash" } else { "archive" })).on_click(move |_, window, cx| {
                    let _ = c.update(cx, |w, cx| if side { w.remove_side(&pc, window, cx) } else { w.end_with_children(&pc, true, window, cx) });
                }))
            })
        };
        menu
    }

    /// `alone`: Air, nothing under it in its block (folded, no question live).
    fn render_project(&self, pi: usize, first: bool, alone: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.projects[pi];
        let name: SharedString = p.name.clone().into();
        let running = p.tasks.iter().filter(|t| t.view.as_ref().is_some_and(|v| v.read(cx).runs_own_agent())).count();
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
            // Findings of Insights since its tab was last opened: a number, no color.
            .when(new_insights > 0, |s| {
                s.child(
                    h_flex()
                        .id(SharedString::from(format!("project-insights-{pi}")))
                        .test_support()
                        .flex_none()
                        .gap_0p5()
                        .text_xs()
                        .text_color(muted)
                        .child(svg().path("side-icons/lightbulb.svg").size(spx(12.)).text_color(muted))
                        .child(new_insights.to_string())
                        .tooltip(move |window, cx| {
                            let text = if new_insights == 1 { "1 new finding in Insights".to_string() } else { format!("{new_insights} new findings in Insights") };
                            gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.insights(pi, window, cx);
                        })),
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
            }))
            .context_menu(move |m, _, _| menu(m, this.clone()))
            .into_any_element()
    }

    /// The variants of one task as one row: its title, a glyph per
    /// variant, and how far they are. A click opens the group's screen.
    fn render_group_row(&self, pi: usize, group: &str, in_active: bool, cx: &mut Context<Self>) -> AnyElement {
        let members = self.members(group);
        let Some(&(_, first)) = members.first() else { return div().into_any_element() };
        let project = &self.projects[pi];
        let head = &project.tasks[first];
        let muted = cx.theme().muted_foreground;
        let folded = self.collapsed_groups.contains(group);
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
            menu.item(PopupMenuItem::new("Another variant…").on_click(move |_, window, cx| {
                let _ = a.update(cx, |w, cx| w.another_variant_dialog(&another, window, cx));
            }))
            .item(PopupMenuItem::new("Stop all").on_click(move |_, window, cx| {
                let _ = b.update(cx, |w, cx| w.stop_group(&stop, window, cx));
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
                                if !this.collapsed_groups.remove(&fold) {
                                    this.collapsed_groups.insert(fold.clone());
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
    fn render_questions(&self, mut list: Stateful<Div>, pi: usize, ti: usize, rows: QuestionRows, query: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.projects[pi].tasks[ti];
        // Searching: all of a task or a project it finds, else those it finds by their own name; closed ones
        // too, by their name, to open again.
        let all = query.is_empty() || self.projects[pi].name.to_lowercase().contains(query) || self.task_matches(pi, ti, query, cx);
        // A paused task's are listed too: each goes on when it is opened.
        let view = t.view.as_ref();
        let muted = cx.theme().muted_foreground;
        let front = self.front_row(pi, ti, cx);
        // Under its task's row, a step in.
        let nested = matches!(rows, QuestionRows::All);
        if nested {
            list = self.render_children(list, pi, ti, crate::task::Who::Main, cx);
        }
        for q in t.questions.iter().filter(|q| q.closed == 0 || (!query.is_empty() && q.title.to_lowercase().contains(query))) {
            let closed = q.closed != 0;
            let (n, path) = (q.id, t.path.clone());
            let v = view.map(|view| view.read(cx));
            let agent = v.and_then(|v| v.agent_of(crate::task::Who::Question(n)));
            let asks = agent.is_some_and(|a| matches!(a.status, AgentStatus::NeedsInput(_)));
            let works = agent.is_some_and(|a| a.status == AgentStatus::Working);
            let wanted = match rows {
                QuestionRows::All => true,
                QuestionRows::Asked => true,
                QuestionRows::Needed => asks || q.unread,
                QuestionRows::Live => asks || works || q.unread,
            };
            if !wanted || (closed && !nested) || !(all || q.title.to_lowercase().contains(query)) {
                continue;
            }
            let glyph = agent.and_then(|a| task::status_glyph(&a.status, cx));
            let doing = agent.and_then(|a| match &a.status {
                AgentStatus::Working => a.doing.clone(),
                AgentStatus::NeedsInput(message) => Some(message.clone()),
                _ => None,
            });
            // Asked by a task's agent, for it: whose, when nothing else is to say.
            let by = q.asked_by.as_ref().map(|by| match self.projects[pi].tasks.iter().find(|o| o.path == *by) {
                Some(o) => format!("for {}", o.label()),
                None => "for an agent".to_string(),
            });
            let doing = if closed {
                Some(match ago(q.closed) {
                    when if when.is_empty() => "closed".to_string(),
                    when => format!("closed {when}"),
                })
            } else if q.unread && !asks && !works {
                Some("answered".to_string())
            } else if !asks && !works && by.is_some() {
                by
            } else if v.is_none_or(|v| v.question_asleep(n)) {
                Some("asleep".to_string())
            } else {
                doing
            };
            let in_hand = !closed && front == Some(crate::task::FrontRow::Question(n));
            let group = SharedString::from(format!("{}question-{}-{n}", match rows { QuestionRows::All | QuestionRows::Asked => "", QuestionRows::Needed => "waiting-", QuestionRows::Live => "folded-" }, t.path.display()));
            let (open, close) = (path.clone(), path);
            let closer = div().when(closed, |d| d.invisible()).opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)).child(
                Button::new(SharedString::from(format!("question-close-{n}")))
                    .xsmall()
                    .ghost()
                    .child(svg().path("side-icons/x.svg").size(spx(12.)).text_color(muted))
                    .tooltip("Close the question")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_question(&close, n, window, cx)
                    })),
            );
            let row = if crate::style::look().cards {
                // A card as a task's: its kind, its title, whose and what it does under it;
                // an answer not read yet, a bar and a dot of the question's color.
                let kind = Kind::Question;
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
                            .child(div().flex_1().min_w_0().truncate().text_size(spx(13.)).line_height(spx(20.)).child(q.title.clone()))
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
                let tint = Kind::Question.tint(cx);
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
                            .child(kind_mark(Kind::Question, cx))
                            .child(div().flex_1().min_w_0().truncate().text_size(spx(13.)).line_height(spx(18.)).child(q.title.clone()))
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
                        let what = "A question asked aside";
                        let told: SharedString = if closed {
                            format!("{what}, closed {}: a click opens it again, its conversation goes on", crate::local_time::full(q.closed)).into()
                        } else {
                            answer_shown(&q.answer).unwrap_or_else(|| format!("{what}: a double click renames it")).into()
                        };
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
                    .context_menu({
                        let (title, answer) = (q.title.clone(), q.answer.clone());
                        move |menu, _, _| menu.item(crate::copying::item("Copy title", title.clone())).when(!answer.is_empty(), |menu| menu.item(crate::copying::item("Copy answer", answer.clone())))
                    }),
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
            let open = self.children_folds.get(&key).copied().unwrap_or_else(|| crate::state::with_settings(|s| s.subagents_open));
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
                        this.children_folds.insert(key.clone(), !open);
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
    fn front_row(&self, pi: usize, ti: usize, cx: &App) -> Option<crate::task::FrontRow> {
        let t = &self.projects[pi].tasks[ti];
        if self.active.as_deref() != Some(t.path.as_path()) {
            return None;
        }
        Some(t.view.as_ref().map_or(crate::task::FrontRow::Own, |v| v.read(cx).front_row(cx)))
    }

    /// A task's tabs shown under it (task/kept.rs), after its questions.
    fn render_kept(&self, mut list: Stateful<Div>, pi: usize, ti: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        for row in self.kept_rows(pi, ti, false, cx) {
            list = list.child(row);
        }
        list
    }

    /// Its kept tabs' rows: those kept by the user or shown by its agent
    /// each on its own, then what was found in its results folder under one
    /// row of them all, folded at first.
    fn kept_rows(&self, pi: usize, ti: usize, rail: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
        let open = self.results_open.contains(&path);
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
                        if !this.results_open.remove(&path) {
                            this.results_open.insert(path.clone());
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
        let view = t.view.as_ref().map(|v| v.read(cx));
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
                move |menu, _, _| {
                    let (this, path, kept) = (this.clone(), path.clone(), menu_kept.clone());
                    let copy = if kept.path.is_some() { "Copy relative path" } else { "Copy address" };
                    menu.item(PopupMenuItem::new("Remove from sidebar").icon(menu_icon("x")).on_click(move |_, _, cx| {
                        let _ = this.update(cx, |w, cx| w.unkeep(&path, &kept, cx));
                    }))
                    .item(crate::copying::item(copy, place.clone()))
                }
            })
            .into_any_element()
    }

    /// A task an agent proposes: whose agent, its title, Start and Decline;
    /// its prompt in the tooltip.
    fn render_proposal(&self, (id, parent, title, prompt): (u32, PathBuf, String, String), cx: &mut Context<Self>) -> AnyElement {
        let by = self.find(&parent).map(|(pi, ti)| self.projects[pi].tasks[ti].label()).unwrap_or_default();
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
    fn render_sides(&self, mut list: Stateful<Div>, pi: usize, key: PathBuf, what: &str, sides: Vec<usize>, cx: &mut Context<Self>) -> Stateful<Div> {
        if sides.is_empty() {
            return list;
        }
        let tasks = &self.projects[pi].tasks;
        let open = self.open_sides.contains(&key);
        let changed = sides.iter().filter(|&&ti| tasks[ti].side.as_ref().is_some_and(|s| s.dirty || s.ahead > 0)).count();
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
                    if !this.open_sides.remove(&fold) {
                        this.open_sides.insert(fold.clone());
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
    fn has_live_question(&self, pi: usize, ti: usize, cx: &App) -> bool {
        let t = &self.projects[pi].tasks[ti];
        let view = t.view.as_ref().map(|v| v.read(cx));
        t.questions.iter().filter(|q| q.closed == 0).any(|q| {
            q.unread || view.and_then(|v| v.agent_of(crate::task::Who::Question(q.id))).is_some_and(|a| matches!(a.status, AgentStatus::NeedsInput(_) | AgentStatus::Working))
        })
    }

    /// Paused, it waits under its project's Paused line. The main checkout,
    /// a variant, a task back from deferred, one coming back at the start and
    /// one whose question has answered unread stay in the list.
    fn waits_paused(&self, pi: usize, ti: usize) -> bool {
        let t = &self.projects[pi].tasks[ti];
        t.paused() && !t.main && t.group.is_empty() && t.woke.is_none() && !self.coming_back(&t.path) && !t.questions.iter().any(|q| q.closed == 0 && q.unread)
    }

    /// A project's paused tasks under one line, folded till it is clicked,
    /// the latest first. A click on one goes on with it, back in the list.
    fn render_paused(&self, mut list: Stateful<Div>, pi: usize, mut paused: Vec<usize>, by_kind: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        if paused.is_empty() {
            return list;
        }
        let p = &self.projects[pi];
        let open = self.open_paused.contains(&p.path);
        paused.sort_by_key(|&ti| std::cmp::Reverse(p.tasks[ti].last_active));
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
                    if !this.open_paused.remove(&fold) {
                        this.open_paused.insert(fold.clone());
                    }
                    cx.notify();
                })),
        );
        if open {
            for ti in paused {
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
    fn render_chat_spaces(&self, cx: &mut Context<Self>) -> AnyElement {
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
                        this.chat_dragged.set(false);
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

    fn render_task(&self, pi: usize, ti: usize, place: Place, cx: &mut Context<Self>) -> AnyElement {
        // Out of the project's list, at the top: in Needs you, or Starred.
        let in_active = matches!(place, Place::Front | Place::Starred);
        let project = &self.projects[pi];
        let t = &project.tasks[ti];
        let path = t.path.clone();
        // Under its group a variant is its letter and what sets it apart.
        let listed = !t.group.is_empty() && !in_active && self.search.read(cx).value().trim().is_empty();
        let label: SharedString = if listed {
            let letter = crate::workspace::variants::letter(t.variant);
            if t.note.is_empty() { letter } else { format!("{letter} · {}", t.note) }.into()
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
        let running = t.view.as_ref().is_some_and(|v| v.read(cx).runs_own_agent());
        // With more than one agent: which one it runs, as a letter.
        let several = crate::state::with_settings(|s| s.several_agents());
        let agent_mark = if several && t.side.is_none() { self.task_profile_at(pi, ti, cx) } else { None };
        let guessed = t.view.as_ref().is_some_and(|v| v.read(cx).agent.guessed);

        let ((glyph, changes, unseen, needs), unpushed) = match &t.view {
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
        let activity = t.view.as_ref().and_then(|v| {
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
        let pr_status = project.values().pull_requests;
        // Its ticket's mark: the first one's key, and how many more.
        let ticket = crate::state::with_settings(|s| s.tickets).then(|| t.ticket().cloned().zip(crate::integrations::tickets::mark(&t.links))).flatten();
        // A compact card names its ticket once: not again by a branch named after it, nor beside a title holding it.
        let key = ticket.as_ref().map(|(l, _)| l.key.to_lowercase());
        let names_key = |text: &str| key.as_ref().is_some_and(|key| text.to_lowercase().contains(key.as_str()));
        let key_right = compact && ticket.is_some() && !names_key(label.as_ref());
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
        if let Some(off) = t.head.as_ref().and_then(|h| h.off(&t.branch)) {
            fixed.push(off);
        }
        // How far its agent's plan is.
        if let Some((done, all)) = t.view.as_ref().and_then(|v| v.read(cx).plan_progress()).filter(|_| !compact) {
            fixed.push(format!("{done}/{all} steps"));
        }
        if let Some(info) = self.variant_info.get(&path).filter(|i| listed && i.files > 0) {
            details.push(format!("+{} −{}", info.additions, info.deletions));
        }
        // Started by another task's agent: whose, where it is not listed under that task.
        if let Some(by) = t.spawned_by.as_ref().filter(|_| in_active).and_then(|by| project.tasks.iter().find(|o| o.path == *by)) {
            details.push(format!("↳ by {}", by.label()));
        }
        let mut clash: Option<String> = None;
        if let Some(view) = &t.view {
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
        if let Some(pr) = t.pr.as_ref().filter(|p| p.open_feedback > 0 && pr_status && !cards) {
            details.push(format!("{} review comment{}", pr.open_feedback, if pr.open_feedback == 1 { "" } else { "s" }));
        }
        // How full its agent's context is, once that is worth knowing.
        let fill = self.usage.get(&path).map_or(0., |(_, usage)| usage.fill());
        let dialed = crate::state::with_settings(|s| s.context_dial);
        if t.locked.is_some() {
            details.push("locked".into());
        }
        // What an agent's own worktree holds beyond where it came from.
        if let Some(side) = &t.side {
            if side.ahead > 0 {
                details.push(format!("{} commit{} ahead", side.ahead, if side.ahead == 1 { "" } else { "s" }));
            }
            if side.dirty {
                details.push("uncommitted".into());
            }
        }
        if let Some(busy) = &t.busy {
            details.push(busy.to_string());
        }
        // How the project's setup and check went in it.
        let auto_marks = t.view.as_ref().map(|v| v.read(cx).auto_marks(cx)).unwrap_or_default();
        // A compact card's failures at its end, the rarest.
        let (auto_alarms, auto_marks): (Vec<_>, Vec<_>) = auto_marks.into_iter().partition(|(mark, _)| compact && mark.starts_with('✗'));
        let needs = if in_active { None } else { needs };
        // What its agent said: the start under the task in Needs you, the whole in its tooltip.
        let said = t.view.as_ref().and_then(|v| self.said_shown(v, cx));
        let lead = t.view.as_ref().filter(|_| in_active && said.is_some()).and_then(|v| {
            let agent = &v.read(cx).agent;
            let asks = matches!(agent.status, AgentStatus::NeedsInput(_));
            agent.shown_said().map(|said| (said.lead.clone(), asks))
        });
        let pr = t.pr.clone().filter(|_| pr_status);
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
        let kind = (!t.main && !listed && t.side.is_none() && (cards || t.review)).then_some(if t.review { Kind::Review } else { Kind::Task });
        let indented = listed || ((t.side.is_some() || t.spawned_by.is_some()) && place == Place::List);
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
            let (link, bad, this, at, path) = (cx.theme().link, crate::theme::signals(cx).bad, cx.weak_entity(), click_path.clone(), path.clone());
            let why = why.clone().unwrap_or_default();
            move |(ticket, mark): (crate::state::TaskLink, String)| {
                // Without a link it only looks like a ticket: grey, and a click says how to give it one.
                // Read and not found: red, its key mistyped or the ticket gone.
                let linked = !ticket.url.is_empty();
                let missing = ticket.missing;
                let mark = if missing { format!("{mark} not found") } else { mark };
                let (this, at, why) = (this.clone(), at.clone(), why.clone());
                div()
                    .id(SharedString::from(format!("ticket-{}", path.display())))
                    .flex_none()
                    .text_color(if missing { bad } else if linked { link } else { muted })
                    .hover(|s| s.underline())
                    .child(mark)
                    .tooltip(move |window, cx| {
                        let read = if ticket.title.is_empty() { String::new() } else { format!("{}: {} ({})\n", ticket.key, ticket.title, ticket.status) };
                        let say = if missing {
                            format!("{} was not found by its tracker: a mistyped key, or a ticket gone", ticket.key)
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
                        let _ = this.update(cx, |w, cx| w.open_ticket(&at, window, cx));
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
                            .when_some(glyph, |s, (g, color)| s.text_color(color).child(g)),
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
                    .when_some(agent_mark.as_ref(), |s, profile| {
                        let name = profile.name.clone();
                        s.child(
                            crate::workspace::spaces::agent_chip(&profile.letter(), profile.color, cx.theme().border, muted)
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
            let (dragged, chat) = (self.chat_dragged.clone(), project.chats);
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
        if let Some(profile) = &agent_mark {
            told.push_str(&format!("\nAgent: {}", profile.name));
        }
        if guessed {
            told.push_str("\nIts status is guessed from its terminal: this agent does not report it.");
        }
        if let Some((_, usage)) = self.usage.get(&path).filter(|(_, usage)| usage.context > 0) {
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
        if let Some(reviews) = t.view.as_ref().and_then(|view| view.read(cx).reviews_told()) {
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
                this.menu_on = Some(pressed.clone());
                cx.notify();
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !hovered && this.menu_on.as_ref() == Some(&left) {
                    this.menu_on = None;
                    cx.notify();
                }
            }));
        if self.menu_on.as_ref() != Some(&path) {
            row = row.tooltip(move |window, cx| {
                let told = told.clone();
                gpui_kit::component::tooltip::Tooltip::element(move |_, _| div().max_w(px(420.)).child(told.clone())).build(window, cx)
            });
        }
        row.test_support().context_menu(menu).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::branch_follows;

    #[core::prelude::v1::test]
    fn a_branch_named_after_its_task_is_not_shown() {
        assert!(branch_follows("performance check", "performance-check-h3crnhm3"));
        assert!(branch_follows("Fix login!", "fix-login"));
        assert!(!branch_follows("Fix login", "DEV-123_fixLogin"), "named by hand, or from an issue");
        assert!(!branch_follows("Сборка приложения", "main"));
        assert!(!branch_follows("", "anything"));
    }

    /// More tasks than the window is high: each row keeps its height and
    /// the list scrolls, where a flex column would squeeze them into it.
    #[gpui_kit::test]
    fn many_tasks_scroll_and_are_not_squeezed(cx: &mut gpui_kit::TestAppContext) {
        use crate::state::{ProjectState, State, TaskState};
        use crate::workspace::Workspace;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ideae-many-tasks-test-{}", std::process::id()));
        // SAFETY: set before anything of the app reads them, one window at a time.
        unsafe {
            std::env::set_var("IDEAE_STATE", dir.join("state.json"));
            std::env::set_var("IDEAE_NO_DAEMON", "1");
        }
        let tasks = (0..40)
            .map(|i| TaskState { path: dir.join(format!("t{i}")), branch: format!("t{i}"), title: format!("Task {i}"), ..Default::default() })
            .collect();
        let saved = State { projects: vec![ProjectState { path: dir.join("repo"), tasks, ..Default::default() }], ..Default::default() };
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_cn::init(cx);
            crate::theme::init(cx);
        });
        let (handle, workspace) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(400.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx))).expect("a test window")
        });
        // The agents' own worktrees, folded after the tasks: a line that truncates.
        // None of the tasks has run: they are under Paused, opened.
        let repo = dir.join("repo");
        workspace.update(cx, |w, _| {
            for t in &mut w.projects[0].tasks[35..] {
                t.side = Some(crate::workspace::side::Side { parent: None, ahead: 0, dirty: false, about: None, child: None });
            }
            w.open_paused.insert(repo.clone());
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let sides = window.find(gpui_kit::SharedString::from(format!("sides-{}", repo.display()))).bounds();
            assert!(sides.size.height >= px(16.), "the folded worktrees' line as high as its text: {:?}", sides.size.height);
            let row = |i: usize| window.find(gpui_kit::SharedString::from(format!("task-{}", dir.join(format!("t{i}")).display()))).bounds();
            let (first, last) = (row(0), row(34));
            assert!(first.size.height >= px(20.), "a row as high as its line: {:?}", first.size.height);
            assert_eq!(first.size.height, last.size.height, "the last row as high as the first");
            assert!(last.origin.y > px(400.), "the last row below the window, to scroll to: {:?}", last.origin.y);
        })
        .unwrap();
        // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
        // test, when the next one's IDEAE_STATE may be set.
        cx.quit();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Air: a task's questions are under its row; a closed one is found by the
    /// search, to open again; in Classic too.
    #[gpui_kit::test]
    fn questions_are_under_their_task_and_closed_ones_are_found(cx: &mut gpui_kit::TestAppContext) {
        use crate::state::{ProjectState, QuestionState, Settings, State, TaskState};
        use crate::workspace::Workspace;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ideae-air-questions-test-{}", std::process::id()));
        // SAFETY: set before anything of the app reads them, one window at a time.
        unsafe {
            std::env::set_var("IDEAE_STATE", dir.join("state.json"));
            std::env::set_var("IDEAE_NO_DAEMON", "1");
        }
        let repo = dir.join("repo");
        let question = |id: u32, title: &str, closed: u64| QuestionState { id, title: title.into(), created: 1, closed, ..Default::default() };
        let main = TaskState {
            path: repo.clone(),
            branch: "main".into(),
            main: true,
            questions: vec![question(1, "Why does the import fail", 0), question(2, "Old talk about keys", 1)],
            ..Default::default()
        };
        let saved = State {
            settings: Settings { style: "air".into(), ..Default::default() },
            projects: vec![ProjectState { path: repo.clone(), tasks: vec![main], ..Default::default() }],
            ..Default::default()
        };
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_cn::init(cx);
            crate::theme::init(cx);
        });
        let (handle, workspace) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(700.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx))).expect("a test window")
        });
        let row = |n: u32| gpui_kit::SharedString::from(format!("question-{}-{n}", repo.display()));
        // The style, the search, a frame and what it shows at once: other tests change the settings meanwhile.
        let look = |air: bool, text: &'static str, cx: &mut gpui_kit::TestAppContext| {
            cx.update_window(handle.into(), |_, window, cx| {
                let mut settings = crate::state::settings();
                settings.style = if air { "air".into() } else { String::new() };
                crate::state::set_settings(settings);
                let input = workspace.update(cx, |w, _| {
                    w.projects[0].collapsed = false;
                    w.search.clone()
                });
                input.update(cx, |s, cx| s.set_value(text, window, cx));
                window.render_frame(cx);
                (window.try_find(row(1)).is_some(), window.try_find(row(2)).is_some())
            })
            .unwrap()
        };
        assert_eq!(look(true, "", cx), (true, false), "the open question under its task, the closed one not");
        assert!(look(true, "old talk", cx).1, "a closed question found by its name");
        assert_eq!(look(false, "old talk", cx), (false, true), "Classic's search finds it too, and not the other");
        assert_eq!(look(false, "", cx), (true, false), "Classic lists the open one alone");
        // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
        // test, when the next one's IDEAE_STATE may be set.
        cx.quit();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Rows under heads of their kind is a setting of its own, the style's at first: grouped, a paused task's open
    /// question is under Questions, there with the Paused line folded; not grouped, it is under its task, folded away.
    #[gpui_kit::test]
    fn grouping_is_a_setting_of_its_own(cx: &mut gpui_kit::TestAppContext) {
        use crate::state::{ProjectState, QuestionState, State, TaskState};
        use crate::workspace::Workspace;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ideae-grouping-test-{}", std::process::id()));
        // SAFETY: set before anything of the app reads them, one window at a time.
        unsafe {
            std::env::set_var("IDEAE_STATE", dir.join("state.json"));
            std::env::set_var("IDEAE_NO_DAEMON", "1");
        }
        let repo = dir.join("repo");
        let paused = TaskState {
            path: dir.join("t1"),
            branch: "t1".into(),
            title: "Paused task".into(),
            questions: vec![QuestionState { id: 1, title: "Why is it slow".into(), created: 1, ..Default::default() }],
            ..Default::default()
        };
        let main = TaskState { path: repo.clone(), branch: "main".into(), main: true, ..Default::default() };
        let saved = State { projects: vec![ProjectState { path: repo.clone(), tasks: vec![main, paused], ..Default::default() }], ..Default::default() };
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_cn::init(cx);
            crate::theme::init(cx);
        });
        let (handle, workspace) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(700.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx))).expect("a test window")
        });
        let row = gpui_kit::SharedString::from(format!("question-{}-1", dir.join("t1").display()));
        // The style and the setting, and whether the question shows: other tests change the settings meanwhile.
        let shown = |style: &str, groups: Option<bool>, cx: &mut gpui_kit::TestAppContext| {
            cx.update_window(handle.into(), |_, window, cx| {
                let mut settings = crate::state::settings();
                (settings.style, settings.sidebar_groups) = (style.into(), groups);
                crate::state::set_settings(settings);
                workspace.update(cx, |w, _| w.projects[0].collapsed = false);
                window.render_frame(cx);
                window.try_find(row.clone()).is_some()
            })
            .unwrap()
        };
        assert!(!shown("", None, cx), "Classic at first: not grouped, the question folded with its paused task");
        assert!(shown("air", None, cx), "Air at first: grouped");
        assert!(!shown("air", Some(false), cx), "Air, not grouped");
        assert!(shown("", Some(true), cx), "Classic, grouped");
        // Set back to what the style does at first, it is unset: a change of style brings the style's own.
        let mut settings = crate::state::Settings { style: "air".into(), ..Default::default() };
        super::set_grouped(&mut settings, false);
        assert_eq!(settings.sidebar_groups, Some(false));
        super::set_grouped(&mut settings, true);
        assert_eq!(settings.sidebar_groups, None);
        // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
        // test, when the next one's IDEAE_STATE may be set.
        cx.quit();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Paused tasks are not in the list but under the project's Paused line,
    /// folded till it is clicked, the latest first; a star leaves a task
    /// where it is.
    #[gpui_kit::test]
    fn paused_tasks_wait_folded_latest_first(cx: &mut gpui_kit::TestAppContext) {
        use crate::state::{ProjectState, State, TaskState};
        use crate::workspace::Workspace;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ideae-paused-test-{}", std::process::id()));
        // SAFETY: set before anything of the app reads them, one window at a time.
        unsafe {
            std::env::set_var("IDEAE_STATE", dir.join("state.json"));
            std::env::set_var("IDEAE_NO_DAEMON", "1");
        }
        let task = |i: usize, last_active: u64, starred: bool| TaskState {
            path: dir.join(format!("t{i}")),
            branch: format!("t{i}"),
            title: format!("Task {i}"),
            last_active,
            starred,
            ..Default::default()
        };
        let mut tasks = vec![task(0, 10, false), task(1, 30, false), task(2, 20, true), task(3, 5, false), task(4, 5, false), task(5, 5, false)];
        // Paused all the same, these stay in the list: one whose question has answered unread,
        // one a task its agent started is under, and that task.
        tasks[3].questions = vec![crate::state::QuestionState { id: 1, title: "Why?".into(), unread: true, ..Default::default() }];
        tasks[5].spawned_by = Some(tasks[4].path.clone());
        let saved = State { projects: vec![ProjectState { path: dir.join("repo"), tasks, ..Default::default() }], ..Default::default() };
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_cn::init(cx);
            crate::theme::init(cx);
        });
        let (handle, workspace) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(600.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx))).expect("a test window")
        });
        let paused = gpui_kit::SharedString::from(format!("paused-{}", dir.join("repo").display()));
        let row = |i: usize| gpui_kit::SharedString::from(format!("task-{}", dir.join(format!("t{i}")).display()));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(paused.clone()).is_some(), "the Paused line");
            assert!(window.try_find(row(0)).is_none(), "folded, no paused task in the list");
            assert!([3, 4, 5].into_iter().all(|i| window.try_find(row(i)).is_some()), "an answer unread, a task and the one its agent started stay");
            window.click(paused.clone(), cx);
            window.render_frame(cx);
            let y = |i: usize| window.find(row(i)).bounds().origin.y;
            assert!(y(1) < y(2) && y(2) < y(0), "the latest first, the starred one too: {:?}", (y(0), y(1), y(2)));
            // The sidebar's size, as Ctrl+wheel over it sets it: the rows grow with their text.
            let height = window.find(row(0)).bounds().size.height;
            crate::zoom::set(crate::zoom::Kind::Sidebar, Some(crate::zoom::SIDEBAR * 2.), cx);
            window.render_frame(cx);
            let twice = window.find(row(0)).bounds().size.height;
            assert!(twice > height * 1.8, "a row twice as high: {height:?} → {twice:?}");
        })
        .unwrap();
        // Fold: nothing is at work here, the project folds and its Paused line closes; again, unfolded, the line closed.
        let folded = |cx: &mut gpui_kit::TestAppContext| workspace.update(cx, |w, _| (w.projects[0].collapsed, w.open_paused.is_empty()));
        workspace.update(cx, |w, cx| w.fold_idle_projects(cx));
        assert_eq!(folded(cx), (true, true));
        workspace.update(cx, |w, cx| w.fold_idle_projects(cx));
        assert_eq!(folded(cx), (false, true));
        // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
        // test, when the next one's IDEAE_STATE may be set.
        cx.quit();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Waits while a context menu is up, a minute at the most (one whose owner
/// went away is never told closed). Whether there was one to wait for.
pub(crate) async fn menu_waited_out(cx: &mut AsyncApp) -> bool {
    let mut waited = false;
    for _ in 0..300 {
        if !gpui_kit::component::menu::context_menu_open() {
            break;
        }
        waited = true;
        cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
    }
    waited
}

/// A menu item's mark: one of Lucide's drawings in assets/side-icons, by name.
pub(crate) fn menu_icon(name: &str) -> gpui_kit::component::Icon {
    gpui_kit::component::Icon::empty().path(SharedString::from(format!("side-icons/{name}.svg")))
}

