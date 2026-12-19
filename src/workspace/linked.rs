//! Projects linked for their agents: those a project's agents may work with
//! (ask their agents, propose tasks there), linked by name both ways or all
//! of a space. Asked of the user the first time an agent asks which they are
//! (`projects`), or when it names one it was told of (crew.rs); the answer
//! kept in each project's own layer, a space's in the space's.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use gpui_kit::component::checkbox::Checkbox;

use super::*;
use crate::layers::{self, Linked};
use crate::mcp::{Answer, Request};
use crate::task::Who;

/// How long `projects` waits for the user before it tells the agent to ask again; its question stays.
const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// The keys of these questions among those over a tab: `projects-ask-` and the project's path.
const CARD: &str = "projects-ask-";

/// What agents asked of the user about other projects, by the asking project's path.
#[derive(Default)]
pub struct Asks {
    open: HashMap<PathBuf, Ask>,
}

/// One project's agents' ask for the projects they may work with: shown over
/// the first asker's tab, every asker's answer waiting.
struct Ask {
    task: PathBuf,
    who: Who,
    chosen: Rc<RefCell<BTreeSet<PathBuf>>>,
    waiting: Vec<async_channel::Sender<Answer>>,
}

/// What the user chose of the projects an agent asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Choice {
    Chosen,
    Space,
    Apart,
}

pub(crate) fn key_of(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Workspace {
    /// The projects project `pi`'s agents may work with, and how each is linked.
    pub(crate) fn linked_of(&self, pi: usize) -> Vec<(usize, Linked)> {
        let Some(me) = self.projects.get(pi) else { return Vec::new() };
        let space_links = |id: &str| self.spaces.iter().any(|s| s.id == id && s.settings.space_linked == Some(true));
        let key = key_of(&me.path);
        self.projects
            .iter()
            .enumerate()
            .filter(|(bi, b)| *bi != pi && !b.chats)
            .filter_map(|(bi, b)| layers::linked((&key, me.space.as_deref(), &me.settings), (&key_of(&b.path), b.space.as_deref(), &b.settings), space_links).map(|how| (bi, how)))
            .collect()
    }

    pub(crate) fn is_linked(&self, a: usize, b: usize) -> bool {
        self.linked_of(a).iter().any(|(bi, _)| *bi == b)
    }

    /// Projects `a` and `b` linked by name, both ways.
    pub(crate) fn link_projects(&mut self, a: usize, b: usize, cx: &mut Context<Self>) {
        if a == b || a.max(b) >= self.projects.len() {
            return;
        }
        let (a_key, b_key) = (key_of(&self.projects[a].path), key_of(&self.projects[b].path));
        let (mut sa, mut sb) = (self.projects[a].settings.clone(), self.projects[b].settings.clone());
        layers::link(&mut sa, &a_key, &mut sb, &b_key);
        self.projects[a].settings = sa;
        self.projects[b].settings = sb;
        self.resolve_projects(cx);
        self.save_later(cx);
    }

    /// Every project of space `id` linked with the others, those added later too.
    fn link_space(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(space) = self.spaces.iter_mut().find(|s| s.id == id) {
            space.settings.space_linked = Some(true);
        }
        self.resolve_projects(cx);
        self.save_later(cx);
    }

    /// The other projects called `name`, case aside.
    pub(super) fn named(&self, pi: usize, name: &str) -> Vec<usize> {
        let name = name.trim().to_lowercase();
        self.projects.iter().enumerate().filter(|(bi, b)| *bi != pi && !b.chats && b.name.to_lowercase() == name).map(|(bi, _)| bi).collect()
    }

    /// Projects `pi`'s agents could be given: of its space, or all where it is in none.
    fn could_link(&self, pi: usize) -> Vec<usize> {
        let Some(me) = self.projects.get(pi) else { return Vec::new() };
        self.projects
            .iter()
            .enumerate()
            .filter(|(bi, b)| *bi != pi && !b.chats && (me.space.is_none() || b.space == me.space))
            .map(|(bi, _)| bi)
            .collect()
    }

    /// What an agent of `pi` is told of the projects it may work with.
    fn told_projects(&self, pi: usize) -> String {
        let linked = self.linked_of(pi);
        if linked.is_empty() {
            return "None is open to you. A project the user names to you can still be given as `project` to ask_agent or start_task: the user is asked then.".into();
        }
        let mut text = String::from("Projects you may work with (give one's name as `project` to ask_agent, to ask its agent, or to start_task, to propose a task there):\n");
        for (bi, _) in linked {
            let b = &self.projects[bi];
            let about = b.values().about.trim().to_string();
            let there = if crate::hosts::is_remote(&b.path) { " (on another machine)" } else { "" };
            text.push_str(&format!("- {}{there}{}\n", b.name, if about.is_empty() { String::new() } else { format!(": {about}") }));
        }
        text
    }

    /// `projects`: those an agent may work with; the first time, asked of
    /// the user over the asking agent's tab, its answer kept.
    pub(super) fn on_projects(&mut self, request: Request, answer: async_channel::Sender<Answer>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, _)) = self.find(&request.root) else {
            let _ = answer.try_send(Answer::error("This task is not open in ideae now."));
            return;
        };
        let asked_before = !self.linked_of(pi).is_empty() || self.projects[pi].values().linked_declined || self.could_link(pi).is_empty();
        if asked_before {
            let _ = answer.try_send(Answer::ok(self.told_projects(pi)));
            return;
        }
        let key = self.projects[pi].path.clone();
        let who = request.agent.as_deref().and_then(super::crew::question_of).map_or(Who::Main, Who::Question);
        // Over the tab of the agent that asks now, when the one that asked first is no longer open.
        let open_there = self.link_asks.open.get(&key).is_some_and(|a| self.entry(&a.task).is_some_and(|t| t.live.view.is_some()));
        let ask = self.link_asks.open.entry(key.clone()).or_insert_with(|| Ask { task: request.root.clone(), who, chosen: Rc::default(), waiting: Vec::new() });
        if !open_there {
            (ask.task, ask.who) = (request.root.clone(), who);
        }
        ask.waiting.push(answer.clone());
        let task = ask.task.clone();
        self.show_projects_ask(&key, window, cx);
        let by = self.entry(&task).map(|t| t.label()).unwrap_or_default();
        let in_sight = self.entry(&task).and_then(|t| t.live.view.as_ref()).is_some_and(|v| v.read(cx).tab_ask_in_sight(&format!("{CARD}{}", key.display())));
        let told = format!("The agent of {by} asks which other projects it may work with.");
        self.tell_waiting(&task, "Projects asked for", told, in_sight, window, cx);
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(ANSWER_WAIT).await;
            let _ = answer.try_send(Answer::ok("The user has not answered yet: the question waits over your tab. Call projects again later."));
        })
        .detach();
    }

    /// The question of project `key`'s ask, over its asker's tab.
    fn show_projects_ask(&self, key: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.link_asks.open.get(key) else { return };
        let Some((pi, _)) = self.find(key) else { return };
        let Some(view) = self.entry(&ask.task).and_then(|t| t.live.view.clone()) else { return };
        let options: Vec<(PathBuf, String)> = self.could_link(pi).into_iter().map(|bi| (self.projects[bi].path.clone(), self.projects[bi].name.clone())).collect();
        let space = self.projects[pi].space.as_ref().and_then(|id| self.spaces.iter().find(|s| &s.id == id)).map(|s| s.name.clone());
        let (name, chosen, who) = (self.projects[pi].name.clone(), ask.chosen.clone(), ask.who);
        let (ws, project) = (cx.weak_entity(), key.to_path_buf());
        let card_key: SharedString = format!("{CARD}{}", key.display()).into();
        let in_view = self.active.as_deref() == Some(ask.task.as_path());
        view.update(cx, |t, cx| {
            let draw = Rc::new(move |_: &crate::task::TaskView, cx: &mut Context<crate::task::TaskView>| projects_card(&name, &options, space.as_deref(), &chosen, &project, ws.clone(), cx));
            t.put_tab_ask(crate::task::TabAsk { key: card_key, who, draw }, cx);
            if !in_view {
                t.front_for_ask(who, window, cx);
            }
        });
    }

    /// The user answered project `key`'s ask: what it chose linked, or its
    /// whole space, or the others kept apart; every agent waiting told.
    pub(crate) fn answer_projects_ask(&mut self, key: &Path, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.link_asks.open.remove(key) else { return };
        if let Some(view) = self.entry(&ask.task).and_then(|t| t.live.view.clone()) {
            let card = format!("{CARD}{}", key.display());
            view.update(cx, |t, cx| t.take_tab_ask(&card, cx));
        }
        let Some((pi, _)) = self.find(key) else {
            for waiting in ask.waiting {
                let _ = waiting.try_send(Answer::error("This project is no longer open in ideae."));
            }
            return;
        };
        match choice {
            Choice::Chosen => {
                let chosen: Vec<usize> = ask.chosen.borrow().iter().filter_map(|p| self.projects.iter().position(|b| &b.path == p)).collect();
                for bi in chosen {
                    self.link_projects(pi, bi, cx);
                }
            }
            Choice::Space => {
                if let Some(id) = self.projects[pi].space.clone() {
                    self.link_space(&id, cx);
                }
            }
            Choice::Apart => {}
        }
        // Nothing linked: kept apart, not asked again.
        if self.linked_of(pi).is_empty() {
            let mut own = self.projects[pi].settings.clone();
            own.linked_declined = Some(true);
            self.set_project_settings(pi, own, cx);
        }
        let told = self.told_projects(pi);
        for waiting in ask.waiting {
            let _ = waiting.try_send(Answer::ok(told.clone()));
        }
        let _ = window;
        cx.notify();
    }
}

#[cfg(test)]
impl Workspace {
    /// A project ticked in project `key`'s ask, as its checkbox would.
    pub(crate) fn pick_for_projects_ask(&mut self, key: &Path, project: &Path) {
        if let Some(ask) = self.link_asks.open.get(key) {
            ask.chosen.borrow_mut().insert(project.to_path_buf());
        }
    }
}

/// The question over the asking agent's tab: the projects it could work
/// with, each to tick; the whole space; or none.
fn projects_card(name: &str, options: &[(PathBuf, String)], space: Option<&str>, chosen: &Rc<RefCell<BTreeSet<PathBuf>>>, project: &Path, ws: WeakEntity<Workspace>, cx: &App) -> AnyElement {
    use gpui_kit::component::{
        button::{Button, ButtonVariants as _},
        h_flex, v_flex, Disableable as _, Sizable as _,
    };
    let muted = cx.theme().muted_foreground;
    let answer = move |choice: Choice| {
        let (ws, project) = (ws.clone(), project.to_path_buf());
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = ws.update(cx, |w, cx| w.answer_projects_ask(&project, choice, window, cx));
        }
    };
    let ticked = !chosen.borrow().is_empty();
    let mut list = v_flex().gap_1();
    for (ix, (path, label)) in options.iter().enumerate() {
        let (chosen, path) = (chosen.clone(), path.clone());
        let on = chosen.borrow().contains(&path);
        list = list.child(Checkbox::new(("projects-ask-pick", ix)).label(label.clone()).checked(on).on_click(move |_, window, _| {
            let mut set = chosen.borrow_mut();
            if !set.remove(&path) {
                set.insert(path.clone());
            }
            window.refresh();
        }));
    }
    v_flex()
        .id("projects-ask-card")
        .test_support()
        .gap_2()
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("The agent asks which other projects it may work with, from {name}")))
        .child(div().text_xs().text_color(muted).child(
            "Linked, both ways: agents of either ask the other's agents questions, which read its code, and propose tasks there, each asked of you. Kept in each project's settings, where you change it.",
        ))
        .child(list)
        .child(
            h_flex()
                .gap_2()
                .justify_end()
                .child(Button::new("projects-ask-apart").small().label("Keep them apart").on_click(answer(Choice::Apart)))
                .when_some(space, |row, space| row.child(Button::new("projects-ask-space").small().label(format!("All of space {space}")).on_click(answer(Choice::Space))))
                .child(Button::new("projects-ask-chosen").small().primary().label("Link chosen").disabled(!ticked).on_click(answer(Choice::Chosen))),
        )
        .into_any_element()
}

impl Workspace {
    /// Tasks an agent started in another project than its own, by the task whose agent did.
    pub(crate) fn started_elsewhere(&self) -> HashMap<&Path, Vec<(usize, usize)>> {
        let mut all: HashMap<&Path, Vec<(usize, usize)>> = HashMap::new();
        for (bi, b) in self.projects.iter().enumerate() {
            for (bt, t) in b.tasks.iter().enumerate() {
                let Some(by) = t.spawned_by.as_deref() else { continue };
                if self.find(by).is_some_and(|(pi, _)| pi != bi) {
                    all.entry(by).or_default().push((bi, bt));
                }
            }
        }
        all
    }

    /// A task gone to wherever it is: its space shown first when it is another.
    pub(crate) fn go_to_task_anywhere(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, _)) = self.find(path) else { return };
        if !self.in_space(pi) {
            let space = self.projects[pi].space.clone();
            self.switch_space(space, window, cx);
        }
        self.go_to_task(path, window, cx);
    }
}

impl Workspace {
    /// A project removed from the list: no other keeps a link to it, which would come back with it.
    pub(crate) fn forget_links_to(&mut self, path: &Path, cx: &mut Context<Self>) {
        let key = key_of(path);
        let mut changed = false;
        for p in &mut self.projects {
            if let Some(list) = p.settings.linked.as_mut().filter(|l| l.contains(&key)) {
                list.retain(|k| *k != key);
                if list.is_empty() {
                    p.settings.linked = None;
                }
                changed = true;
            }
        }
        if changed {
            self.resolve_projects(cx);
            self.save_later(cx);
        }
    }
}
