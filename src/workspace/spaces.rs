//! Spaces: the projects sorted into a few sets (work, personal, a client),
//! one of them in the window at a time. A filter and no more: the agents
//! of the others go on working, and nothing of them is told until their
//! space, or all of them, is looked at.

use std::path::PathBuf;

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::Workspace;
use crate::agent::AgentStatus;

pub use crate::state::Space;

/// The colors a space's mark can be drawn on: they show on a light
/// ground as on a dark one.
pub const COLORS: [Hsla; 7] = [
    Hsla { h: 0.58, s: 0.75, l: 0.5, a: 1. },
    Hsla { h: 0.38, s: 0.6, l: 0.4, a: 1. },
    Hsla { h: 0.09, s: 0.9, l: 0.5, a: 1. },
    Hsla { h: 0.0, s: 0.72, l: 0.52, a: 1. },
    Hsla { h: 0.78, s: 0.5, l: 0.55, a: 1. },
    Hsla { h: 0.5, s: 0.65, l: 0.4, a: 1. },
    Hsla { h: 0.0, s: 0.0, l: 0.45, a: 1. },
];

/// A mark as it is drawn: its sign or letters, on its color when it has one.
pub fn chip(mark: &str, color: u8) -> Div {
    let label = div().text_size(px(11.)).line_height(px(16.)).child(mark.to_string());
    match COLORS.get(usize::from(color).wrapping_sub(1)) {
        Some(color) => label.px(px(5.)).rounded_sm().bg(*color).text_color(gpui_kit::white()).font_weight(FontWeight::SEMIBOLD),
        None => label,
    }
}

/// An agent's mark on a task: faint, so it does not shout over the task's
/// own state; on a tint of its color when it has one, else a quiet letter.
pub fn agent_chip(mark: &str, color: u8, muted: Hsla) -> Div {
    let chip = div().flex_none().text_size(px(10.)).px(px(3.)).rounded_sm().child(mark.to_string());
    match COLORS.get(usize::from(color).wrapping_sub(1)) {
        Some(color) => chip.bg(color.opacity(0.18)).text_color(color.opacity(0.9)),
        None => chip.text_color(muted),
    }
}

/// The mark of all the spaces together.
pub const ALL: &str = "◎";

impl Space {
    /// Its mark, or the start of its name when it has none.
    pub fn mark(&self) -> String {
        match self.icon.trim() {
            "" => self.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into()),
            // A sign or a few letters: more would push the title bar apart.
            icon => icon.chars().take(3).collect(),
        }
    }
}

impl Workspace {
    /// Whether a project is of the space in the window: any is when all
    /// are shown, and one sorted into none is everywhere.
    /// Of a project listed as one: the chats' is not (chats.rs), each of
    /// its tasks is of the space it was started in ([`Self::task_in_space`]).
    pub fn in_space(&self, pi: usize) -> bool {
        if self.projects[pi].chats {
            return false;
        }
        match (&self.space, &self.projects[pi].space) {
            (Some(shown), Some(its)) => shown == its,
            _ => true,
        }
    }

    /// Tells the load readout which tasks are out of the window, so that
    /// it does not name them, and what the others are called: after
    /// anything that changes what is shown. Whether the title bar's sums of usage changed with it, then made again:
    /// only when the tasks they are of are others (one come, gone, moved to or from the space), not at each call.
    pub fn tell_what_is_hidden(&mut self) -> bool {
        let mut hidden = std::collections::BTreeSet::new();
        let mut names = std::collections::HashMap::new();
        for (pi, project) in self.projects.iter().enumerate() {
            for (ti, task) in project.tasks.iter().enumerate() {
                let path = task.path.display().to_string();
                if self.shows(pi, ti) {
                    names.insert(path, format!("{} · {}", project.name, task.label()));
                } else {
                    hidden.insert(path);
                }
            }
        }
        crate::db::seen::tell(self.places());
        *crate::sysmon::OUT_OF_WINDOW.lock().unwrap() = hidden;
        *crate::sysmon::TASK_NAMES.lock().unwrap() = Some(names);
        // The tasks the sums are of, as they choose them (of the space, whatever a presentation keeps).
        let this = &*self;
        let counted = this.projects.iter().enumerate().flat_map(|(pi, p)| p.tasks.iter().enumerate().filter(move |&(ti, _)| this.task_in_space(pi, ti)).map(|(_, t)| &t.path));
        if counted.clone().eq(this.used.usage_seen.iter()) {
            return false;
        }
        let counted: Vec<PathBuf> = counted.cloned().collect();
        self.used.usage_seen = counted;
        self.recount_usage()
    }

    /// The spaces, projects and tasks, for what is listed by them (`db::seen`).
    fn places(&self) -> crate::db::seen::Known {
        use crate::db::seen::{Known, Place, Project};
        let place = |p: &super::Project, t: &super::TaskEntry| match p.chats {
            true => Place { project: None, space: t.chat_space.clone() },
            false => Place { project: Some(p.path.clone()), space: p.space.clone() },
        };
        Known {
            spaces: self.spaces.iter().map(|s| (s.id.clone(), s.name.clone())).collect(),
            projects: self.projects.iter().filter(|p| !p.chats).map(|p| Project { path: p.path.clone(), name: p.name.clone(), space: p.space.clone() }).collect(),
            tasks: self.projects.iter().flat_map(|p| p.tasks.iter().map(move |t| (t.path.clone(), place(p, t)))).collect(),
        }
    }

    /// The first project of the space in the window: where a new task
    /// goes when none is in hand.
    pub fn first_project(&self) -> Option<usize> {
        (0..self.projects.len()).find(|&pi| self.in_space(pi))
    }

    /// Whether a task is of the space in the window: its project's, or a
    /// chat's own; one started in All is seen there alone.
    pub fn task_in_space(&self, pi: usize, ti: usize) -> bool {
        let p = &self.projects[pi];
        if !p.chats {
            return self.in_space(pi);
        }
        let Some(t) = p.tasks.get(ti) else { return false };
        !t.main
            && match (&self.space, &t.chat_space) {
                (None, _) => true,
                (Some(shown), Some(its)) => shown == its,
                (Some(_), None) => false,
            }
    }

    /// The tasks of other spaces that wait for you: a number by the
    /// switch, no more of them than that.
    pub fn waiting_elsewhere(&self, cx: &App) -> usize {
        if self.space.is_none() {
            return 0;
        }
        self.projects
            .iter()
            .enumerate()
            .flat_map(|(pi, project)| project.tasks.iter().enumerate().map(move |(ti, task)| (pi, ti, task)))
            .filter(|&(pi, ti, _)| !self.task_in_space(pi, ti))
            .map(|(_, _, task)| task)
            .filter(|task| {
                task.live.view.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    matches!(view.agent.status, AgentStatus::NeedsInput(_)) || view.unseen
                })
            })
            .count()
    }

    /// The name of a space, by its id.
    pub fn space_name(&self, id: Option<&str>) -> Option<String> {
        id.and_then(|id| self.spaces.iter().find(|s| s.id == id)).map(|s| s.name.clone())
    }

    /// Goes to a space (by id), or to all of them. The task in hand leaves the
    /// window when it is not of that space; the one last looked at there
    /// takes its place.
    pub fn switch_space(&mut self, space: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let space = space.filter(|id| self.spaces.iter().any(|s| &s.id == id));
        if space == self.space {
            return;
        }
        if let Some(active) = self.active.clone() {
            self.last_in_space.insert(self.space.clone(), active);
        }
        self.space = space;
        let fits = |w: &Self, path: &PathBuf| w.find(path).is_some_and(|(pi, ti)| w.shows(pi, ti));
        if !self.active.clone().is_some_and(|path| fits(self, &path)) {
            // The one last looked at here, else the one last worked in.
            let remembered = self.last_in_space.get(&self.space).cloned().filter(|path| fits(self, path));
            let latest = self
                .projects
                .iter()
                .enumerate()
                .flat_map(|(pi, project)| project.tasks.iter().enumerate().map(move |(ti, task)| (pi, ti, task)))
                .filter(|(pi, ti, task)| task.live.view.is_some() && self.shows(*pi, *ti))
                .max_by_key(|(_, _, task)| task.last_active)
                .map(|(_, _, task)| task.path.clone());
            match remembered.or(latest) {
                Some(path) => self.switch(&path, window, cx),
                None => self.leave_task(window, cx),
            }
        }
        self.tell_what_is_hidden();
        self.save_later(cx);
        cx.notify();
    }

    /// Puts a project into a space (by id), or into none: it is then in
    /// every one. What it gets and loses of the spaces' settings is told.
    pub fn set_project_space(&mut self, pi: usize, space: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let space = space.filter(|id| self.spaces.iter().any(|s| &s.id == id));
        let Some(project) = self.projects.get_mut(pi) else { return };
        if project.space == space {
            return;
        }
        project.space = space;
        let before = project.resolved.clone();
        self.resolve_projects(cx);
        self.tell_layer_changes(pi, &before, window, cx);
        // The task in hand may have left the space in the window with it.
        if self.active.clone().is_some_and(|path| self.find(&path).is_some_and(|(pi, ti)| !self.task_in_space(pi, ti))) {
            self.leave_task(window, cx);
        }
        self.tell_what_is_hidden();
        self.save_later(cx);
        cx.notify();
    }

    /// The spaces as they are after an edit: projects find theirs by id,
    /// so a rename changes nothing; those of one removed are in none.
    pub fn set_spaces(&mut self, spaces: Vec<Space>, window: &mut Window, cx: &mut Context<Self>) {
        let follow = |id: &mut Option<String>| {
            if id.as_ref().is_some_and(|id| !spaces.iter().any(|s| &s.id == id)) {
                *id = None;
            }
        };
        for project in &mut self.projects {
            follow(&mut project.space);
            for task in &mut project.tasks {
                follow(&mut task.chat_space);
            }
        }
        // A space gone: its browser's logins with it, not into another's.
        for gone in self.spaces.iter().filter(|old| !spaces.iter().any(|s| s.id == old.id)) {
            let browser = crate::browser::UserBrowser::Space(gone.id.clone());
            cx.background_spawn(async move { crate::browser::forget_user(&browser) }).detach();
        }
        let mut shown = self.space.clone();
        follow(&mut shown);
        // The menu's list of spaces, made again once typing a name pauses.
        if self.spaces.iter().map(|s| &s.name).ne(spaces.iter().map(|s| &s.name)) {
            crate::menu::install_soon(cx);
        }
        self.spaces = spaces;
        self.resolve_projects(cx);
        if shown != self.space {
            self.space = shown;
            if self.active.clone().is_some_and(|path| self.find(&path).is_some_and(|(pi, ti)| !self.task_in_space(pi, ti))) {
                self.leave_task(window, cx);
            }
        }
        self.tell_what_is_hidden();
        self.save_later(cx);
        cx.notify();
    }

    /// In the title bar: the mark of the space in the window, the number
    /// of tasks that wait in the others, and the list to go to another.
    pub fn render_space_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let (spaces, shown) = (self.spaces.clone(), self.space.clone());
        let here = shown.as_ref().and_then(|id| spaces.iter().find(|s| &s.id == id));
        let (mark, color) = here.map_or((ALL.to_string(), 0), |space| (space.mark(), space.color));
        let waiting = self.waiting_elsewhere(cx);
        let tip = match here.map(|s| &s.name) {
            Some(name) => format!("Space: {name}. Other projects are out of the window; their agents go on working."),
            None => "All spaces: every project is in the window.".to_string(),
        };
        Button::new("space-switch")
            .xsmall()
            .ghost()
            .child(h_flex().gap_1().child(chip(&mark, color)).when(waiting > 0, |row| row.child(div().text_xs().child(waiting.to_string()))))
            .tooltip(tip)
            .dropdown_menu(move |menu, _, _| {
                // Each with its mark as it is drawn in the title bar, color and all.
                let go = |menu: gpui_kit::component::menu::PopupMenu, mark: String, color: u8, name: String, to: Option<String>, on: bool| {
                    let this = this.clone();
                    let row = PopupMenuItem::element(move |_, _| h_flex().gap_2().child(div().w(px(34.)).flex().justify_center().child(chip(&mark, color))).child(name.clone()));
                    menu.item(row.checked(on).on_click(move |_, window, cx| {
                        let to = to.clone();
                        let _ = this.update(cx, |w, cx| w.switch_space(to, window, cx));
                    }))
                };
                let mut menu = go(menu, ALL.to_string(), 0, "All".into(), None, shown.is_none());
                for space in &spaces {
                    menu = go(menu, space.mark(), space.color, space.name.clone(), Some(space.id.clone()), shown.as_ref() == Some(&space.id));
                }
                let edit = this.clone();
                menu.separator().item(PopupMenuItem::new("Spaces…").on_click(move |_, window, cx| {
                    let _ = edit.update(cx, |w, cx| w.spaces_dialog(window, cx));
                }))
            })
    }

    /// The spaces to add, name, mark and remove.
    pub fn spaces_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Each row: the space's id, and its two fields.
        type Row = (String, Entity<InputState>, Entity<InputState>, std::rc::Rc<std::cell::Cell<u8>>);
        let rows: std::rc::Rc<std::cell::RefCell<Vec<Row>>> = Default::default();
        let field = |text: &str, hint: &'static str, window: &mut Window, cx: &mut App| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            input.update(cx, |input, cx| input.set_value(text.to_string(), window, cx));
            input
        };
        for space in &self.spaces {
            rows.borrow_mut().push((space.id.clone(), field(&space.icon, "mark", window, cx), field(&space.name, "name", window, cx), std::rc::Rc::new(std::cell::Cell::new(space.color))));
        }
        let this = cx.weak_entity();
        // The projects and the space each is of, as the window draws them:
        // read again after every change, not while drawing.
        // Each by its place in the list; not the chats' (a chat has a space of its own).
        type Sorted = std::rc::Rc<std::cell::RefCell<Vec<(usize, String, Option<String>)>>>;
        let sorted = |w: &Workspace| w.projects.iter().enumerate().filter(|(_, p)| !p.chats).map(|(pi, p)| (pi, p.name.clone(), p.space.clone())).collect::<Vec<_>>();
        let projects: Sorted = std::rc::Rc::new(std::cell::RefCell::new(sorted(self)));
        // Kept as it is typed: there is no Save to forget.
        let keep = {
            let (rows, this, projects) = (rows.clone(), this.clone(), projects.clone());
            std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                let mut spaces: Vec<Space> = Vec::new();
                let had = this.read_with(cx, |w, _| w.spaces.clone()).unwrap_or_default();
                for (id, icon, name, color) in rows.borrow().iter() {
                    let (icon, name) = (icon.read(cx).value().trim().to_string(), name.read(cx).value().trim().to_string());
                    // One without a name, or with another's, is not one yet.
                    if name.is_empty() || spaces.iter().any(|s| s.name == name) {
                        continue;
                    }
                    let settings = had.iter().find(|s| &s.id == id).map(|s| s.settings.clone()).unwrap_or_default();
                    spaces.push(Space { id: id.clone(), name, icon, color: color.get(), settings });
                }
                let now = this.update(cx, |w, cx| {
                    w.set_spaces(spaces, window, cx);
                    sorted(w)
                });
                if let Ok(now) = now {
                    *projects.borrow_mut() = now;
                }
            })
        };
        // Kept by the dialog and gone with it: detached, they would hold the inputs they listen to for good.
        let listening: std::rc::Rc<std::cell::RefCell<Vec<Subscription>>> = Default::default();
        let watch = {
            let keep = keep.clone();
            std::rc::Rc::new(move |input: &Entity<InputState>, window: &mut Window, cx: &mut App| {
                let keep = keep.clone();
                let heard = window.subscribe(input, cx, move |_, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        keep(window, cx);
                    }
                });
                listening.borrow_mut().push(heard);
            })
        };
        for (_, icon, name, _) in rows.borrow().iter() {
            watch(icon, window, cx);
            watch(name, window, cx);
        }
        window.open_dialog(cx, move |dialog, _, cx| {
            let (rows, keep, watch) = (rows.clone(), keep.clone(), watch.clone());
            let (projects, sort) = (projects.clone(), this.clone());
            let muted = cx.theme().muted_foreground;
            dialog.title("Spaces").w(px(500.)).content(move |content, _, cx| {
                let mut list = v_flex().gap_1p5();
                for (ix, (_, icon, name, color)) in rows.borrow().iter().enumerate() {
                    let (rows, keep, owner) = (rows.clone(), keep.clone(), sort.clone());
                    let (shade, next, again) = (color.get(), color.clone(), keep.clone());
                    // The mark as it will be drawn; a click gives it the next color, the last being none.
                    let drawn: String = match icon.read(cx).value().trim() {
                        "" => name.read(cx).value().trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into()),
                        mark => mark.chars().take(3).collect(),
                    };
                    list = list.child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .id(("space-color", ix))
                                    .w(px(44.))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .child(chip(&drawn, shade))
                                    .on_click(move |_, window, cx| {
                                        next.set((next.get() + 1) % (COLORS.len() as u8 + 1));
                                        again(window, cx);
                                        window.refresh();
                                    }),
                            )
                            .child(div().w(px(64.)).child(Input::new(icon).small()))
                            .child(div().flex_1().child(Input::new(name).small()))
                            .child(Button::new(("space-remove", ix)).xsmall().ghost().label("×").tooltip("Remove: its projects are then in no space, and in every one; the logins of its own browser are forgotten").on_click(
                                move |_, window, cx| {
                                    let Some(id) = rows.borrow().get(ix).map(|row| row.0.clone()) else { return };
                                    let (rows, keep, gone) = (rows.clone(), keep.clone(), id.clone());
                                    let removed: std::rc::Rc<dyn Fn(&mut Window, &mut App)> = std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                                        rows.borrow_mut().retain(|row| row.0 != gone);
                                        keep(window, cx);
                                        window.refresh();
                                    });
                                    // Its own settings are not dropped unasked.
                                    let held = owner.read_with(cx, |w, _| w.spaces.iter().find(|s| s.id == id).map(|s| (s.name.clone(), s.settings.count()))).ok().flatten();
                                    match held {
                                        Some((name, n)) if n > 0 => {
                                            let _ = owner.update(cx, |w, cx| w.ask_space_settings(id, name, n, removed, window, cx));
                                        }
                                        _ => removed(window, cx),
                                    }
                                },
                            )),
                    );
                }
                // The projects, each with where it can be: the one chosen is lit, a click on another chooses that.
                // Each by its id, its name (what the chips are known by in tests), mark and color.
                let spaces: Vec<(String, String, String, u8)> = rows
                    .borrow()
                    .iter()
                    .filter_map(|(id, icon, name, color)| {
                        let name = name.read(cx).value().trim().to_string();
                        let mark = Space { name: name.clone(), icon: icon.read(cx).value().trim().to_string(), color: color.get(), ..Default::default() }.mark();
                        (!name.is_empty()).then(|| (id.clone(), name, mark, color.get()))
                    })
                    .collect();
                let mut table = v_flex().id("space-projects").gap_0p5().max_h(px(260.)).overflow_y_scroll();
                for (at, (pi, project, its)) in projects.borrow().iter().enumerate() {
                    let pi = *pi;
                    let mut row = h_flex().gap_1p5().child(div().flex_1().min_w_0().truncate().text_sm().child(project.clone()));
                    // One of them is chosen, as of a row of radio buttons: all (in no space, so in every one), or one space.
                    let choices = std::iter::once((None, "all".to_string(), ALL.to_string(), 7)).chain(spaces.iter().map(|(id, name, mark, color)| (Some(id.clone()), name.clone(), mark.clone(), *color)));
                    for (to, name, mark, color) in choices {
                        let on = *its == to;
                        let (projects, sort) = (projects.clone(), sort.clone());
                        row = row.child(
                            div()
                                .id(SharedString::from(format!("sort-{pi}-{name}")))
                                .test_support()
                                .cursor_pointer()
                                .when(!on, |chip| chip.opacity(0.3))
                                .child(chip(&mark, if color == 0 { 7 } else { color }))
                                .on_click(move |_, window, cx| {
                                    let to = to.clone();
                                    projects.borrow_mut()[at].2 = to.clone();
                                    let _ = sort.update(cx, |w, cx| w.set_project_space(pi, to, window, cx));
                                    window.refresh();
                                }),
                        );
                    }
                    table = table.child(row);
                }
                let sortable = !spaces.is_empty() && !projects.borrow().is_empty();
                let (rows, watch) = (rows.clone(), watch.clone());
                content
                    .child(div().text_sm().text_color(muted).child(
                        "A space is a set of projects: work, personal, a client. The one chosen in the title bar is all the window shows; the agents of the others go on working, and nothing of them is told until you look there. A project is put into a space from its menu in the sidebar. The mark is a sign or a few letters; a click on it gives it a color.",
                    ))
                    .child(div().pt_3().child(list))
                    .child(h_flex().pt_3().child(Button::new("space-add").small().outline().label("Add a space").on_click(move |_, window, cx| {
                        let mark = cx.new(|cx| InputState::new(window, cx).placeholder("mark"));
                        let name = cx.new(|cx| InputState::new(window, cx).placeholder("name"));
                        watch(&mark, window, cx);
                        watch(&name, window, cx);
                        name.read(cx).focus_handle(cx).focus(window, cx);
                        let taken: Vec<String> = rows.borrow().iter().map(|row| row.0.clone()).collect();
                        let id = crate::layers::new_space_id(&taken.iter().map(String::as_str).collect::<Vec<_>>());
                        rows.borrow_mut().push((id, mark, name, Default::default()));
                        window.refresh();
                    })))
                    .when(sortable, |content| {
                        content.child(div().pt_4().pb_1().text_xs().text_color(muted).child("PROJECTS: each is in all the spaces, or in one")).child(table)
                    })
            })
        });
    }

    /// A space about to go holds settings of its own: they move to Global,
    /// or go with it; or the space stays.
    pub fn ask_space_settings(&mut self, id: String, name: String, held: usize, removed: std::rc::Rc<dyn Fn(&mut Window, &mut App)>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (this, id, removed, also) = (this.clone(), id.clone(), removed.clone(), removed.clone());
            let what = if held == 1 { "a setting".to_string() } else { format!("{held} settings") };
            dialog
                .title(format!("Remove the space {name}?"))
                .w(px(460.))
                .child(div().text_sm().child(format!(
                    "It has {what} of its own, over Settings, for its projects. Moved to Settings, they apply to every project that sets none of its own. Its projects are then in no space."
                )))
                .footer(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(div().flex_1())
                        .child(Button::new("space-keep").ghost().label("Keep the space").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("space-drop-settings").outline().label("Remove with them").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            also(window, cx);
                        }))
                        .child(Button::new("space-move-settings").primary().label("Move them to Settings").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = this.update(cx, |w, cx| w.space_settings_to_global(&id, cx));
                            removed(window, cx);
                        })),
                )
        });
    }

    /// What a space sets, put into Settings (Global).
    pub fn space_settings_to_global(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(space) = self.spaces.iter().find(|s| s.id == id) else { return };
        let mut settings = crate::state::settings();
        crate::layers::into_global(&space.settings, &mut settings);
        self.apply_settings(settings, cx);
    }
}
