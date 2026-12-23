//! Questions asked aside: an agent of their own in a task's folder, beside
//! the task's agent, which goes on with its work. Each is `q-<n>` in what
//! its agent reports, a row under the task, a tab of the task. Asked of a
//! project, they go to its main thread.
//!
//! The task's folder then holds sessions of more than one agent: none of
//! them is resumed as "the latest in the folder" any more, each by its id.

use super::*;
use gpui_kit::component::ActiveTheme as _;
use crate::agents::{Launch, Start};
use crate::task::{Asked, Who};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};

/// How many closed questions a task keeps at most, the latest: they are
/// in the state, written whole at every save (each up to [`ASKED_KEPT`]
/// and its answer's [`ANSWER_KEPT`] characters: some 300 kB a task at most).
const CLOSED_MOST: usize = 100;
/// Characters of what a question was asked kept with it, to find it by: a
/// letter's start, its sender and subject.
pub(super) const ASKED_KEPT: usize = 2_000;

/// Closed questions are kept as long as archived tasks (`archive_keep_days`,
/// 0 for always), and the latest [`CLOSED_MOST`] of them at most.
pub(super) fn prune_closed(questions: &mut Vec<state::QuestionState>, now: u64, days: u32) {
    let max_age = u64::from(days) * 86_400;
    questions.retain(|q| q.closed == 0 || max_age == 0 || now.saturating_sub(q.closed) <= max_age);
    let mut closed: Vec<(u64, u32)> = questions.iter().filter(|q| q.closed > 0).map(|q| (q.closed, q.id)).collect();
    if closed.len() > CLOSED_MOST {
        closed.sort_unstable_by(|a, b| b.cmp(a));
        let gone: std::collections::HashSet<u32> = closed.iter().skip(CLOSED_MOST).map(|&(_, id)| id).collect();
        questions.retain(|q| !gone.contains(&q.id));
    }
}
/// How much of an answer its row can show.
const ANSWER_KEPT: usize = 1200;

/// What is done once a question is asked: with its task and its number,
/// none when it could not be (no agent to ask).
pub(super) type AskedThen = Box<dyn FnOnce(&mut Workspace, &Path, Option<u32>, &mut Window, &mut Context<Workspace>)>;

/// A question named `title` once it is asked.
fn named_so(title: String) -> AskedThen {
    Box::new(move |this, main, n, _, cx| {
        if let Some(n) = n {
            this.rename_question(main, n, title, cx);
        }
    })
}

/// An agent of the project a question can start from.
#[derive(Clone)]
struct QuestionSource {
    label: String,
    profile: String,
    session: String,
    root: PathBuf,
}

/// What a question was given of that agent's conversation.
enum Given {
    Nothing,
    /// Its agent starts from it; `copies` were put where it looks for it.
    Fork { from: String, copies: Vec<PathBuf> },
    /// A file it can read.
    Read(PathBuf),
}

/// Not for the UI thread: it reads and copies the conversation's files.
fn give_context(source: &QuestionSource, asked: Option<&str>, to: &Path) -> Given {
    // Neither its files nor a fork of it are there on another machine.
    if !super::crew::same_machine(&source.root, to) {
        return Given::Nothing;
    }
    let Some(profile) = crate::agents::profile_of(&source.root, &source.profile) else { return Given::Nothing };
    if asked == Some(source.profile.as_str()) && profile.adapter().forks() {
        let copies = if source.root == to { Vec::new() } else { carry_session(&profile, &source.root, to, Some(&source.session), None) };
        return Given::Fork { from: source.session.clone(), copies };
    }
    let who = crate::agents::SessionRef { profile, id: Some(source.session.clone()) };
    who.own_transcript(&source.root).map_or(Given::Nothing, Given::Read)
}

impl Workspace {
    /// The agents of a project with a conversation to start a question from.
    fn question_sources(&self, pi: usize) -> Vec<QuestionSource> {
        let Some(p) = self.projects.get(pi) else { return Vec::new() };
        let profiles = crate::agents::profiles_for(&p.path).0;
        let usable = |id: &str| profiles.iter().find(|profile| profile.id == id).is_some_and(|profile| !profile.acp && (profile.adapter().forks() || profile.adapter().session_base(profile, &p.path).is_some()));
        let mut sources = Vec::new();
        for t in p.tasks.iter().filter(|t| t.live.busy.is_none()) {
            if let Some(who) = t.session_ref().filter(|who| usable(&who.profile.id)) {
                if let Some(session) = who.id {
                    let label = if t.main { format!("{} · main thread", who.profile.name) } else { format!("{} · {}", who.profile.name, t.label()) };
                    sources.push(QuestionSource { label, profile: who.profile.id, session, root: t.path.clone() });
                }
            }
            for q in t.questions.iter().filter(|q| q.closed == 0 && usable(&q.profile)) {
                if let Some(session) = &q.session {
                    sources.push(QuestionSource { label: format!("? {}", q.title), profile: q.profile.clone(), session: session.clone(), root: t.path.clone() });
                }
            }
        }
        sources
    }

    /// Asks what the question is, and of which agent when there is a choice.
    pub fn ask_question_dialog(&mut self, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_question_dialog_about(pi, None, window, cx);
    }

    /// The same about a ticket (`about`: its title, `DEV-123 Fix login`, and
    /// what the prompt starts with): the question is named so, and found
    /// by its key as the ticket's.
    pub(super) fn ask_question_dialog_about(&mut self, pi: usize, about: Option<(String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::{Textarea, TextareaState};
        let Some(p) = self.projects.get(pi) else { return };
        let name = p.name.clone();
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 14)
                .placeholder("What do you want to know? It is answered beside the main thread's agent,\nwhich goes on with its work. A screenshot alone will do: paste or drop it here")
        });
        let (title, start) = about.unzip();
        if let Some(start) = start {
            prompt.update(cx, |p, cx| p.set_value(start, window, cx));
        }
        let tray = crate::attach::Tray::default();
        let agent = Rc::new(RefCell::new(self.project_agent(pi)));
        let sources = Rc::new(self.question_sources(pi));
        let source: Rc<RefCell<Option<QuestionSource>>> = Rc::default();
        let this = cx.weak_entity();
        let submit = {
            let (prompt, agent, source, this, tray, title) = (prompt.clone(), agent.clone(), source.clone(), this.clone(), tray.clone(), title.clone());
            move |window: &mut Window, cx: &mut App| {
                let text = prompt.read(cx).value().trim().to_string();
                if text.is_empty() && tray.is_empty() {
                    return;
                }
                window.close_dialog(cx);
                let (profile, source) = (agent.borrow().clone(), source.borrow().clone());
                let _ = this.update(cx, |this, cx| this.ask_with_files(pi, text, tray.take(), profile, source, title.clone(), window, cx));
            }
        };
        // Runs inside this entity's update, so it cannot go through `submit`.
        let on_enter = {
            let (agent, source, tray) = (agent.clone(), source.clone(), tray.clone());
            move |this: &mut Self, prompt: &Entity<TextareaState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>| {
                let InputEvent::PressEnter { secondary: true, .. } = event else { return };
                let text = prompt.read(cx).value().trim().to_string();
                if !text.is_empty() || !tray.is_empty() {
                    window.close_dialog(cx);
                    let (profile, source) = (agent.borrow().clone(), source.borrow().clone());
                    this.ask_with_files(pi, text, tray.take(), profile, source, title.clone(), window, cx);
                }
            }
        };
        let listening = Rc::new(cx.subscribe_in(&prompt, window, on_enter));
        let focused = Rc::new(std::cell::Cell::new(false));
        window.open_dialog(cx, move |dialog, _, cx| {
            let (prompt, submit, agent, focused, source, sources, tray) = (prompt.clone(), submit.clone(), agent.clone(), focused.clone(), source.clone(), sources.clone(), tray.clone());
            let attach = tray.button("question-attach");
            let _ = &listening;
            let muted = cx.theme().muted_foreground;
            let several = state::with_settings(|s| s.several_agents());
            dialog
                .title(format!("A question about {name}"))
                .w(px(560.))
                .content(move |content, window, cx| {
                    if !focused.replace(true) {
                        let prompt = prompt.clone();
                        window.defer(cx, move |window, cx| prompt.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    content.child(tray.target(
                        v_flex()
                            .gap_2()
                            .child(Textarea::new(&prompt))
                            .children(tray.row("question-file", cx))
                            .when(!sources.is_empty(), |form| {
                                form.child(h_flex().gap_2().items_center().child(div().text_sm().child("Context")).child(context_picker(sources.clone(), source.clone())))
                            })
                            .when(several, |form| {
                                form.child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(div().text_sm().child("Agent"))
                                        .child(agents_ui::picker("question-agent", agent.clone())),
                                )
                            }),
                        cx,
                    ))
                })
                .footer({
                    let submit = submit.clone();
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(attach)
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(muted).child(crate::keys::label("Ctrl+Enter")))
                        .child(Button::new("ask-question").primary().label("Ask").on_click(move |_, window, cx| submit(window, cx)))
                })
        });
    }

    /// A question of the user's, with files: written into the project's
    /// folder first, off the UI thread. Named `title` when one is given,
    /// else, asked with files alone, after them.
    #[allow(clippy::too_many_arguments)]
    fn ask_with_files(&mut self, pi: usize, text: String, files: crate::attach::Attached, profile: String, source: Option<QuestionSource>, title: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.projects.get(pi).map(|p| p.path.clone()).filter(|_| !files.is_empty()) else {
            return self.ask(pi, text, profile, source, title.map(named_so), false, window, cx);
        };
        // Named by its title (a ticket's), else, asked with files alone, by them when they were written.
        let by_title = title.is_some();
        let named = title.or_else(|| text.is_empty().then(|| files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")));
        cx.spawn_in(window, async move |this, cx| {
            let (paths, failed) = cx.background_spawn(async move { crate::attach::write(&root, &files) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !failed.is_empty() {
                    window.push_notification(Notification::warning(failed.join("\n")).title("Not attached"), cx);
                }
                let told = crate::attach::told(&text, &paths);
                if told.is_empty() {
                    return;
                }
                let then = named.filter(|_| by_title || !paths.is_empty()).map(named_so);
                this.ask(pi, told, profile, source, then, false, window, cx);
            });
        })
        .detach();
    }

    /// A question asked by the agent of the task at `asker` (crew.rs): its
    /// subagent, beside it in its own folder; of another project (`pi`),
    /// beside that one's main thread. The same agent on the same model
    /// answers, in another project the one chosen for it if one is; from its
    /// conversation when `context`; `then` has the task
    /// and the question's number once it is asked.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ask_for_agent(&mut self, asker: &Path, pi: usize, prompt: String, context: bool, then: AskedThen, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.find(asker).map(|(own, _)| own);
        let source = own.filter(|_| context).and_then(|own| self.question_sources(own).into_iter().find(|s| s.root == asker));
        // Whom a project's code is told to is that project's to say.
        let theirs = own != Some(pi) && self.projects.get(pi).is_some_and(|p| !p.values().agent.is_empty());
        let profile = self.task_profile(asker, cx).map(|p| p.id).filter(|_| !theirs).unwrap_or_default();
        let options = self.view_of(asker).map(|v| v.read(cx).model_chosen(cx)).unwrap_or_default();
        let at = (own == Some(pi)).then(|| asker.to_path_buf());
        self.ask_at(pi, at, prompt, profile, options, source, Some(then), true, window, cx);
    }

    /// A question of the task at `path` itself, beside its agent: asked
    /// by ideae (a review before a push), in view once asked.
    /// `profile`: its agent, empty for the project's; `quiet`: the window
    /// stays on what you look at; `then` has its number once it is asked.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ask_in_task(&mut self, path: &Path, prompt: String, title: String, profile: String, quiet: bool, then: Option<AskedThen>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, _)) = self.find(path) else { return };
        let path = path.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let reserved = {
                let task = path.clone();
                cx.background_spawn(async move { crate::machine::reserve(Some(&task)) }).await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let asked = this.ask_now(pi, &path, prompt, profile, Vec::new(), Given::Nothing, quiet, reserved, window, cx);
                if let Some(n) = asked {
                    this.rename_question(&path, n, title, cx);
                }
                if let Some(then) = then {
                    then(this, &path, asked, window, cx);
                }
            });
        })
        .detach();
    }

    /// A question of the project's main thread asked by ideae (Insights'
    /// Ask the agent why), named `title`, in view once asked.
    pub(super) fn ask_about(&mut self, pi: usize, prompt: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let then: AskedThen = Box::new(move |this, main, n, _, cx| {
            if let Some(n) = n {
                this.rename_question(main, n, title.clone(), cx);
            }
        });
        self.ask(pi, prompt, String::new(), None, Some(then), false, window, cx);
    }

    /// A question of the project's main thread going on from another
    /// agent's conversation (a chat's): in view once asked.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ask_going_on(&mut self, pi: usize, prompt: String, profile: String, from: Option<(String, PathBuf)>, then: AskedThen, window: &mut Window, cx: &mut Context<Self>) {
        let source = from.map(|(session, root)| QuestionSource { label: String::new(), profile: profile.clone(), session, root });
        self.ask(pi, prompt, profile, source, Some(then), false, window, cx);
    }

    /// A question of the project's main thread: its agent starts there (the
    /// main thread's own only when it is opened), told `prompt`.
    /// `quiet`: asked by an agent, the window stays on what you look at.
    #[allow(clippy::too_many_arguments)]
    fn ask(&mut self, pi: usize, prompt: String, profile: String, source: Option<QuestionSource>, then: Option<AskedThen>, quiet: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_at(pi, None, prompt, profile, Vec::new(), source, then, quiet, window, cx);
    }

    /// `at`: the task it is of; none, the main thread. `options`: a chat
    /// agent's choices for it.
    #[allow(clippy::too_many_arguments)]
    fn ask_at(&mut self, pi: usize, at: Option<PathBuf>, prompt: String, profile: String, options: Vec<(String, String)>, source: Option<QuestionSource>, then: Option<AskedThen>, quiet: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get(pi) else { return };
        let path = at.clone().unwrap_or_else(|| p.path.clone());
        let Some(ti) = p.tasks.iter().position(|t| at.as_ref().map_or(t.main, |at| t.path == *at)) else {
            if at.is_none() {
                self.open_main(pi, window, cx);
                self.ask_at(pi, at, prompt, profile, options, source, then, quiet, window, cx);
            }
            return;
        };
        let entry = &p.tasks[ti];
        // The first question: the main thread's own session, when its id is
        // not known, is found now, while it is the latest in the folder.
        let unpinned = (entry.asked == 0).then(|| entry.session_ref()).flatten().filter(|who| who.id.is_none());
        let root = path.clone();
        let (agents, default) = crate::agents::profiles_for(&path);
        let asked = crate::agents::resolve(&agents, &[&profile], Some(&p.values().agent), &default).map(|profile| profile.id.clone());
        let to = path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let pinned = match unpinned {
                Some(who) => cx.background_spawn(async move { who.transcript(&root).and_then(|file| file.file_stem().map(|s| s.to_string_lossy().into_owned())) }).await,
                None => None,
            };
            let given = match source {
                Some(source) => cx.background_spawn(async move { give_context(&source, asked.as_deref(), &to) }).await,
                None => Given::Nothing,
            };
            // Its number, the machine's store's: another window asking one of this task meanwhile has another.
            let reserved = {
                let task = path.clone();
                cx.background_spawn(async move { crate::machine::reserve(Some(&task)) }).await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let (Some(id), Some(entry)) = (pinned, this.entry_mut(&path)) {
                    if let Some(session) = entry.sessions.last_mut().filter(|s| s.id.is_none()) {
                        session.id = Some(id.clone());
                    }
                    if let Some(view) = entry.live.view.clone() {
                        view.update(cx, |t, _| t.agent.learned_session(&id));
                    }
                }
                let asked = this.ask_now(pi, &path, prompt, profile, options, given, quiet, reserved, window, cx);
                if let Some(then) = then {
                    then(this, &path, asked, window, cx);
                }
            });
        })
        .detach();
    }

    /// The question's number, once asked.
    /// `quiet`: asked by an agent, the window stays on what you look at.
    /// `reserved`: its number, given by the store; none without one.
    #[allow(clippy::too_many_arguments)]
    fn ask_now(&mut self, pi: usize, path: &Path, prompt: String, profile: String, options: Vec<(String, String)>, given: Given, quiet: bool, reserved: Option<u32>, window: &mut Window, cx: &mut Context<Self>) -> Option<u32> {
        let project_agent = self.projects[pi].values().agent.clone();
        let (agents, default) = crate::agents::profiles_for(path);
        // The window's own agent (`--agent`), as its tasks have it, where none is chosen.
        let wanted = profile.clone();
        let own = match &self.agent_override {
            Some(Some(command)) if profile.is_empty() => Some(crate::agents::Profile { id: String::new(), ..crate::agents::Profile::from_command(command) }),
            _ => None,
        };
        let Some(profile) = own.or_else(|| crate::agents::resolve(&agents, &[&profile], Some(&project_agent), &default).cloned()) else {
            window.push_notification(Notification::warning("No agent to ask: add one in Settings → Agents."), cx);
            return None;
        };
        let id = profile.adapter().chooses_session_id().then(crate::agents::uuid);
        // Loaded before the question is listed, which it would take for one of before.
        if quiet {
            self.load(path, window, cx);
        } else {
            self.switch_for_tab(path, window, cx);
        }
        let entry = self.entry_mut(path)?;
        // The store's number when it gave one (another window may have asked meanwhile) and no
        // question here has it (one numbered here, not yet brought there); else the next of all.
        let next = entry.questions.iter().map(|q| q.id).max().unwrap_or(0).max(entry.asked) + 1;
        let n = reserved.filter(|n| !entry.questions.iter().any(|q| q.id == *n)).unwrap_or(next);
        entry.asked = entry.asked.max(n);
        let title = first_line(&prompt);
        // Its text kept whole unless it says no more than its title; a letter pasted is found by it later.
        let asked = if prompt.trim() == title.trim() { String::new() } else { prompt.chars().take(ASKED_KEPT).collect() };
        entry.questions.push(state::QuestionState { id: n, title: title.clone(), profile: profile.id.clone(), session: id.clone(), created: state::now(), prompt: asked, ..Default::default() });
        let (start, told) = match given {
            Given::Nothing => (Start::New(id), prompt.clone()),
            Given::Fork { from, copies } => {
                if !copies.is_empty() {
                    self.asides.fork_copies.insert((path.to_path_buf(), n), copies);
                }
                (Start::Fork { from, id }, prompt.clone())
            }
            Given::Read(file) => (Start::New(id), format!("Another agent of this project has a conversation in {}. Read what you need of it for this question.\n\n{prompt}", file.display())),
        };
        // Another agent's choices are none of this one's.
        let options = if profile.id == wanted { options } else { Vec::new() };
        let launch = Launch { aside: true, options, ..Launch::new(profile, start, crate::hosts::split(path).map(|(host, _)| host)) };
        if let Some(view) = self.entry_mut(path).and_then(|e| e.live.view.clone()) {
            view.update(cx, |t, cx| {
                t.asked = true;
                t.ask(n, title.clone().into(), launch, Some(told), quiet, window, cx);
            });
        }
        self.sync_worktrees(window, cx);
        self.save_later(cx);
        cx.notify();
        // More than its first line says: the agent for quick questions names it.
        if prompt_says_more(&prompt, &title) {
            let (path, first) = (path.to_path_buf(), title.clone());
            cx.spawn_in(window, async move |this, cx| {
                let Some(name) = cx.background_spawn(crate::procs::on_thread(move || name_question(&prompt))).await else { return };
                let _ = this.update(cx, |this, cx| {
                    // Not over a name you gave it meanwhile.
                    let renamed = this.entry_mut(&path).and_then(|e| e.questions.iter().find(|q| q.id == n)).is_none_or(|q| q.title != first);
                    if !renamed {
                        this.rename_question(&path, n, name, cx);
                    }
                });
            })
            .detach();
        }
        Some(n)
    }

    /// A name of your own for a question.
    pub fn rename_question_dialog(&mut self, path: &Path, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.entry_mut(path).and_then(|e| e.questions.iter().find(|q| q.id == n)).map(|q| q.title.clone()) else { return };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Question"));
        input.update(cx, |i, cx| {
            i.set_value(current, window, cx);
            i.select_all(window, cx);
        });
        let (path, this) = (path.to_path_buf(), cx.weak_entity());
        let focused = Rc::new(std::cell::Cell::new(false));
        window.open_dialog(cx, move |dialog, _, _| {
            let (input, path, this, focused) = (input.clone(), path.clone(), this.clone(), focused.clone());
            let apply = {
                let (input, path, this) = (input.clone(), path.clone(), this.clone());
                move |window: &mut Window, cx: &mut App| {
                    let title = input.read(cx).value().trim().to_string();
                    if title.is_empty() {
                        return;
                    }
                    window.close_dialog(cx);
                    let _ = this.update(cx, |this, cx| this.rename_question(&path, n, title, cx));
                }
            };
            dialog
                .title("Rename question")
                .w(px(480.))
                // Enter in the input reaches the dialog.
                .on_ok({
                    let apply = apply.clone();
                    move |_, window, cx| {
                        apply(window, cx);
                        false
                    }
                })
                .content(move |content, window, cx| {
                    if !focused.replace(true) {
                        let input = input.clone();
                        window.defer(cx, move |window, cx| input.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    content.child(Input::new(&input))
                })
                .footer(h_flex().justify_end().child(Button::new("rename-question").primary().label("Rename").on_click(move |_, window, cx| apply(window, cx))))
        });
    }

    pub fn rename_question(&mut self, path: &Path, n: u32, title: String, cx: &mut Context<Self>) {
        let Some(entry) = self.entry_mut(path) else { return };
        let Some(q) = entry.questions.iter_mut().find(|q| q.id == n) else { return };
        q.title = title.clone();
        if let Some(view) = entry.live.view.clone() {
            view.update(cx, |t, cx| t.rename_question(n, title.into(), cx));
        }
        self.save_later(cx);
        cx.notify();
    }

    /// The open questions of a task just loaded, listed in it; their agents
    /// start when they are shown.
    pub(super) fn give_questions(&self, entry: &TaskEntry, view: &mut crate::task::TaskView) {
        view.asked = entry.asked > 0;
        for q in entry.questions.iter().filter(|q| q.closed == 0) {
            if let Some(launch) = question_launch(&entry.path, q) {
                view.add_question(q.id, q.title.clone().into(), launch);
                if q.asked_by.as_deref() == Some(entry.path.as_path()) {
                    view.mark_subagent(q.id);
                }
                if q.asleep {
                    view.question_sleeps(q.id);
                }
                if q.active > 0 {
                    view.question_talked(q.id);
                }
            }
        }
    }

    /// Questions left alone: their agents stop when idle a while out of
    /// sight; open ones nobody came back to for days are closed.
    /// IDEAE_QUESTION_IDLE_SECS shortens the first for tests.
    pub(super) fn tend_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (sleep, close) = state::with_settings(|s| (s.question_sleep_minutes, s.question_close_days));
        let sleep = std::env::var("IDEAE_QUESTION_IDLE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(u64::from(sleep) * 60);
        if sleep > 0 {
            for view in self.views() {
                if !view.read(cx).questions.is_empty() {
                    view.update(cx, |t, cx| t.sleep_idle_questions(std::time::Duration::from_secs(sleep), cx));
                }
            }
        }
        if close == 0 {
            return;
        }
        let before = state::now().saturating_sub(u64::from(close) * 24 * 3600);
        let old: Vec<(PathBuf, u32)> = self
            .projects
            .iter()
            .flat_map(|p| &p.tasks)
            .flat_map(|t| {
                // Not one at work or asking, whatever its age.
                let busy = |n: u32| t.live.view.as_ref().and_then(|v| v.read(cx).agent_of(Who::Question(n)).map(|a| matches!(a.status, agent::AgentStatus::Working | agent::AgentStatus::NeedsInput(_)))).unwrap_or(false);
                t.questions.iter().filter(move |q| q.closed == 0 && !q.unread && q.active.max(q.created) < before).filter(move |q| !busy(q.id)).map(move |q| (t.path.clone(), q.id))
            })
            .collect();
        for (path, n) in old {
            self.close_question(&path, n, window, cx);
        }
    }

    /// Marks a question's last message now, to the minute.
    fn touch_question(&mut self, path: &Path, n: u32) {
        let now = state::now();
        if let Some(q) = self.entry_mut(path).and_then(|e| e.questions.iter_mut().find(|q| q.id == n)).filter(|q| now.saturating_sub(q.active) >= 60) {
            q.active = now;
        }
    }

    /// The pointer on a row with an answer: left there a moment, it was read.
    pub(crate) fn hover_answer(&mut self, path: &Path, n: u32, on: bool, cx: &mut Context<Self>) {
        if !on {
            self.asides.answer_hover = Task::ready(());
            return;
        }
        let path = path.to_path_buf();
        self.asides.answer_hover = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(q) = this.entry_mut(&path).and_then(|e| e.questions.iter_mut().find(|q| q.id == n)).filter(|q| q.unread && !q.answer.is_empty()) {
                    q.unread = false;
                    this.save_later(cx);
                    cx.notify();
                }
            });
        });
    }

    /// A question's row clicked: its task in view, its tab in front.
    pub fn show_question(&mut self, path: &Path, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(q) = self.entry_mut(path).and_then(|e| e.questions.iter_mut().find(|q| q.id == n)) {
            q.asleep = false;
            q.opened = state::now();
        }
        self.switch_for_tab(path, window, cx);
        if let Some(view) = self.entry_mut(path).and_then(|e| e.live.view.clone()) {
            view.update(cx, |t, cx| t.show_question(n, window, cx));
        }
    }

    /// Its agent ends; the question is kept among the task's closed ones.
    pub fn close_question(&mut self, path: &Path, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_whole_answer(path, n, cx);
        let Some(entry) = self.entry_mut(path) else { return };
        if let Some(q) = entry.questions.iter_mut().find(|q| q.id == n) {
            q.closed = state::now();
        }
        prune_closed(&mut entry.questions, state::now(), state::with_settings(|s| s.archive_keep_days));
        if let Some(view) = entry.live.view.clone() {
            view.update(cx, |t, cx| t.end_question(n, window, cx));
        }
        self.save_later(cx);
        cx.notify();
    }

    /// You went on with the task at `path`: what its agent asked its
    /// subagents and was answered is over, their rows go.
    pub(super) fn close_answered_subagents(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entry(path) else { return };
        let over: Vec<u32> = entry
            .questions
            .iter()
            .filter(|q| q.closed == 0 && q.asked_by.as_deref() == Some(path) && !q.answer.is_empty())
            .filter(|q| {
                entry.live.view.as_ref().is_none_or(|v| {
                    let v = v.read(cx);
                    !v.questions_in_front().contains(&q.id) && !v.agent_of(Who::Question(q.id)).is_some_and(|a| matches!(a.status, agent::AgentStatus::Working | agent::AgentStatus::NeedsInput(_)))
                })
            })
            .map(|q| q.id)
            .collect();
        for n in over {
            self.close_question(path, n, window, cx);
        }
    }

    /// The main thread's closed questions, the latest first: one picked is
    /// asked again, its conversation going on.
    pub fn closed_questions_dialog(&mut self, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get(pi) else { return };
        let Some(main) = p.tasks.iter().find(|t| t.main) else { return };
        let path = main.path.clone();
        let mut closed: Vec<(u32, String, u64)> = main.questions.iter().filter(|q| q.closed > 0).map(|q| (q.id, q.title.clone(), q.closed)).collect();
        closed.sort_by_key(|(_, _, at)| std::cmp::Reverse(*at));
        let name = p.name.clone();
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (closed, path, this) = (closed.clone(), path.clone(), this.clone());
            dialog.title(format!("Closed questions of {name}")).w(px(560.)).content(move |content, _, cx| {
                let muted = cx.theme().muted_foreground;
                if closed.is_empty() {
                    return content.child(div().text_sm().text_color(muted).child("None yet: a question closed from its bar or its row comes here."));
                }
                let rows = closed.iter().map(|(n, title, at)| {
                    let (n, path, this) = (*n, path.clone(), this.clone());
                    h_flex()
                        .id(SharedString::from(format!("closed-question-{n}")))
                        .px_2()
                        .py_1()
                        .gap_2()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().muted))
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(title.clone()))
                        .child({
                            let when = crate::local_time::full(*at);
                            div()
                                .id(SharedString::from(format!("closed-question-at-{n}")))
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .child(crate::sidebar::ago(*at))
                                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(format!("Closed {when}")).build(window, cx))
                        })
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = this.update(cx, |this, cx| this.reopen_question(&path, n, window, cx));
                        })
                });
                content.child(v_flex().id("closed-questions").gap_0p5().max_h(px(420.)).overflow_y_scroll().children(rows))
            })
        });
    }

    /// A closed question asked again: its conversation goes on.
    pub fn reopen_question(&mut self, path: &Path, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entry_mut(path) else { return };
        let Some(q) = entry.questions.iter_mut().find(|q| q.id == n) else { return };
        q.closed = 0;
        q.asleep = false;
        let (title, launch, subagent) = (q.title.clone(), question_launch(path, q), q.asked_by.as_deref() == Some(path));
        self.switch_for_tab(path, window, cx);
        if let (Some(view), Some(launch)) = (self.entry_mut(path).and_then(|e| e.live.view.clone()), launch) {
            view.update(cx, |t, cx| {
                t.add_question(n, title.into(), launch);
                if subagent {
                    t.mark_subagent(n);
                }
                t.show_question(n, window, cx);
            });
        }
        self.save_later(cx);
        cx.notify();
    }

    /// The question goes on as a task of its own: a worktree and a branch
    /// named after it, its agent's session carried there and resumed, told
    /// to move what it wrote. Its agent in the main thread ends first, not
    /// to write its session while it is copied.
    pub fn question_to_task(&mut self, path: &Path, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let Some(q) = self.projects[pi].tasks[ti].questions.iter().find(|q| q.id == n).cloned() else { return };
        let Some(profile) = crate::agents::profile_of(path, &q.profile) else { return };
        let from_branch = self.projects[pi].tasks[ti].branch.clone();
        let branch = naming::branch_name_as(&q.title, &self.projects[pi].values().branch);
        let (repo, base) = (self.projects[pi].path.clone(), self.projects[pi].values().base.clone());
        let task = git::task_worktree_dir(&repo, &branch);
        // The question stays where it is, its agent with it.
        if let Some(why) = self.task_in_the_way(pi, &task, &branch) {
            window.push_notification(Notification::error(why).title("Could not make the task"), cx);
            return;
        }
        if let Some(view) = self.projects[pi].tasks[ti].live.view.clone() {
            view.update(cx, |t, cx| t.end_question(n, window, cx));
        }
        self.projects[pi].tasks[ti].questions.retain(|q| q.id != n);
        let p = &mut self.projects[pi];
        p.collapsed = false;
        p.tasks.push(TaskEntry {
            rec: crate::state::TaskRecord {
                path: task.clone(),
                branch: branch.clone(),
                title: q.title.clone(),
                last_active: state::now(),
                // What was asked: the title is the name its agent gave it.
                prompt: if q.prompt.is_empty() { q.title.clone() } else { q.prompt.clone() },
                memo: q.memo.clone(),
                created: state::now(),
                agent: profile.id.clone(),
                // Its session, resumed; none known, a new one told what was asked.
                sessions: q.session.iter().map(|id| state::AgentSession { profile: profile.id.clone(), id: Some(id.clone()), started: q.created }).collect(),
                fresh: q.session.is_none(),
                ..Default::default()
            },
            live: TaskLive { busy: Some("creating…".into()), ..Default::default() },
            ..Default::default()
        });
        // In view at once, the keyboard with it: nothing typed goes to the main thread meanwhile.
        let stage = self.making(&task, true, true, window, cx);
        self.save_later(cx);
        cx.notify();
        let from = path.to_path_buf();
        let new_branch = branch.clone();
        cx.spawn_in(window, async move |this, cx| {
            let copy_env = state::settings().copy_env;
            let (task_dir, from_dir, session, tag) = (task.clone(), from.clone(), q.session.clone(), Who::Question(n).tag());
            let made = cx
                .background_spawn(async move {
                    stage.set("Asking origin, making the worktree");
                    let copy = crate::project_config::resolve(&repo).config.task.copy;
                    let made = git::new_task_worktree(&repo, &branch, &base, copy_env && copy.is_none());
                    super::made_ready(&repo, &made, copy, &stage);
                    if made.is_ok() {
                        stage.set("Carrying its conversation over");
                        carry_session(&profile, &from_dir, &task_dir, session.as_deref(), tag.as_deref());
                    }
                    made
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match made {
                    Ok((_, told)) => {
                        if let Some(told) = told {
                            window.push_notification(Notification::info(told).title("On a branch there was already").autohide(false), cx);
                        }
                        let told = moved_here(&q, &from, &from_branch, &task, &new_branch);
                        this.made(&task, Some((told, true)), Vec::new(), window, cx);
                        this.task_made(&task, window, cx);
                    }
                    Err(e) => {
                        let looked = this.active.as_deref() == Some(task.as_path());
                        let draft = this.unmade(&task, window, cx);
                        // Not lost: looked at, the question is open again where it was, with what was typed for it.
                        if looked && this.entry(&from).is_some() {
                            if let Some(entry) = this.entry_mut(&from) {
                                entry.questions.push(state::QuestionState { closed: state::now(), ..q.clone() });
                            }
                            this.reopen_question(&from, n, window, cx);
                            if let (Some(draft), Some(view)) = (draft, this.view_of(&from)) {
                                view.update(cx, |t, cx| t.queue_prompt_to(Who::Question(n), draft, false, window, cx));
                            }
                            window.push_notification(Notification::error(e).title("Could not make the task"), cx);
                        } else {
                            // Back among the main thread's closed questions.
                            if let Some(entry) = this.entry_mut(&from) {
                                entry.questions.push(state::QuestionState { closed: state::now(), ..q.clone() });
                            }
                            window.push_notification(Notification::error(pending::with_draft(e, draft, cx)).title("Could not make the task"), cx);
                        }
                    }
                }
                this.save_later(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn on_asked(&mut self, view: &Entity<crate::task::TaskView>, asked: &Asked, window: &mut Window, cx: &mut Context<Self>) {
        let root = view.read(cx).root.clone();
        match asked {
            Asked::Closed(n) => self.close_question(&root, *n, window, cx),
            Asked::ToTask(n) => self.question_to_task(&root, *n, window, cx),
            Asked::Renamed(n) => self.rename_question_dialog(&root, *n, window, cx),
            Asked::Seen(n) => {
                // Read: Make a task may come next, and wait on no network.
                if let Some((pi, _)) = self.find(&root) {
                    self.ready_origin(pi, cx);
                }
                if let Some(q) = self.entry_mut(&root).and_then(|e| e.questions.iter_mut().find(|q| q.id == *n)) {
                    q.unread = false;
                    q.opened = state::now();
                    self.save_later(cx);
                    cx.notify();
                }
            }
        }
    }

    /// What a question's agent reported: its status, what it said, its
    /// session. The task's own agent and what follows its turns (the
    /// project's check, variants, usage) are left alone.
    pub(super) fn question_heard(&mut self, n: u32, event: agent::HookEvent, window: &mut Window, cx: &mut Context<Self>) {
        let who = Who::Question(n);
        let Some((pi, ti)) = self.find(&event.task) else { return };
        // It has read what it started from: the copy is not left among the folder's sessions.
        if let Some(files) = self.asides.fork_copies.remove(&(event.task.clone(), n)) {
            cx.background_spawn(async move {
                for file in files {
                    let _ = crate::hostfs::remove(&file);
                }
            })
            .detach();
        }
        if let Some(made) = event.worktree.as_deref().map(PathBuf::from).filter(|made| *made != event.task) {
            self.projects[pi].made_by_agents.insert(made, event.task.clone());
        }
        let label = format!("{} · ? {}", self.projects[pi].name, self.projects[pi].tasks[ti].questions.iter().find(|q| q.id == n).map(|q| q.title.as_str()).unwrap_or_default());
        // A message, yours or its answer: what keeps an open question open.
        if matches!(event.event.as_str(), "UserPromptSubmit" | "Stop") && event.replayed.is_none() {
            self.touch_question(&event.task.clone(), n);
        }
        // What you asked it: counted with the task's, as one task.
        if let (true, None, Some(prompt)) = (event.event == "UserPromptSubmit", event.replayed, event.said.as_deref()) {
            self.prompt_sent(&event.task.clone(), who, prompt, false, cx);
        }
        let entry = &mut self.projects[pi].tasks[ti];
        // What it writes, for its row in Changes and for taking along.
        if let (Some(file), Some(view)) = (event.file.as_deref().filter(|_| event.event == "PreToolUse"), entry.live.view.clone()) {
            let rel = view.update(cx, |t, cx| {
                let rel = t.mark_written(n, file);
                cx.notify();
                rel
            });
            let question = entry.questions.iter_mut().find(|q| q.id == n);
            if let (Some(rel), Some(q)) = (rel, question) {
                if !q.wrote.contains(&rel) && q.wrote.len() < 200 {
                    q.wrote.push(rel);
                }
            }
        }
        if let Some(id) = event.session.as_deref().filter(|id| !id.is_empty()) {
            if let Some(q) = entry.questions.iter_mut().find(|q| q.id == n) {
                ideae_core::store::records::learn_question_session(q, id);
            }
            if let Some(view) = entry.live.view.clone() {
                view.update(cx, |t, _| {
                    if let Some(agent) = t.agent_of_mut(who) {
                        agent.learned_session(id);
                    }
                });
            }
        }
        let Some(status) = event.status() else { return };
        let Some(view) = entry.live.view.clone() else { return };
        let Some(was) = view.read(cx).agent_of(who).map(|a| a.status.clone()) else { return };
        let status = if agent::asked_again(&was, &event) { was.clone() } else { status };
        let turn_over = status == agent::AgentStatus::Done && matches!(was, agent::AgentStatus::Working | agent::AgentStatus::NeedsInput(_));
        let seen = self.active.as_deref() == Some(event.task.as_path()) && window.is_window_active();
        // An agent's question: its answer goes to that agent; you are told only when it asks you.
        let for_agent = self.entry_mut(&event.task).and_then(|e| e.questions.iter().find(|q| q.id == n)).is_some_and(|q| q.asked_by.is_some());
        if turn_over && event.replayed.is_none() && !for_agent && !(seen && view.read(cx).questions_in_front().contains(&n)) {
            if let Some(q) = self.entry_mut(&event.task).and_then(|e| e.questions.iter_mut().find(|q| q.id == n)) {
                q.unread = true;
            }
            self.save_later(cx);
        }
        view.update(cx, |t, cx| {
            if let Some(agent) = t.agent_of_mut(who) {
                agent.hear(&event, &status);
                agent.guessed = event.guessed;
                match event.event.as_str() {
                    "PreToolUse" if status == agent::AgentStatus::Working => agent.doing = event.message.clone(),
                    "UserPromptSubmit" => agent.doing = Some("Thinking".into()),
                    _ => {}
                }
            }
            t.set_agent_status(who, status.clone(), seen, cx);
            if turn_over && event.replayed.is_none() {
                t.deliver_queued(who, window, cx);
                // A reviewer's turn is its review.
                t.reviewer_turn_over(n, window, cx);
            }
        });
        // Told on the desktop only with the window in the back: in front, its row says it.
        let attention = if for_agent { matches!(status, agent::AgentStatus::NeedsInput(_)) } else { status.is_attention() };
        if attention && status != was && !seen && !window.is_window_active() && event.replayed.is_none() && state::settings().notifications && self.shows(pi, ti) {
            let said = view.read(cx).agent_of(who).and_then(|a| a.shown_said().map(|s| s.whole.clone()));
            let words = state::with_settings(|s| s.notify_said && s.show_said) && !self.is_presenting();
            let body = crate::said::notice(&status, said.as_deref(), words);
            let (tx, path) = (self.open_task_tx.clone(), event.task.clone());
            crate::desktop::notify_with(&label, &body, move || {
                let _ = tx.send_blocking((path, Some(n)));
            });
        }
        if turn_over && event.replayed.is_none() && !for_agent {
            self.ready_origin(pi, cx);
        }
        if turn_over && event.replayed.is_none() {
            let said = view.read(cx).agent_of(who).and_then(|a| a.shown_said().map(|said| said.whole.to_string()));
            if let (Some(said), Some(q)) = (said, self.entry_mut(&event.task).and_then(|e| e.questions.iter_mut().find(|q| q.id == n))) {
                q.answer = said.chars().take(ANSWER_KEPT).collect();
            }
        }
        if event.event == "UserPromptSubmit" && event.replayed.is_none() {
            view.update(cx, |t, _| t.forget_written(n));
        }
        if status != was || turn_over {
            cx.notify();
        }
    }
}

/// A question's session where its agent looks for it in the task's
/// worktree: Claude Code keeps them by folder; a chat's conversation is the
/// app's own. What is there already stays. Not for the UI thread.
pub(super) fn carry_session(profile: &crate::agents::Profile, from: &Path, to: &Path, session: Option<&str>, tag: Option<&str>) -> Vec<PathBuf> {
    let mut made = Vec::new();
    let mut copy = |from: &Path, to: &Path| {
        if to.exists() {
            return;
        }
        if let Some(dir) = to.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::copy(from, to).is_ok() {
            made.push(to.to_path_buf());
        }
    };
    if profile.acp {
        let (from, to) = (crate::acp::journal_found(from, tag), crate::acp::journal_path(to));
        // What ideae's own agent goes on from is beside the conversation shown.
        let own = session.filter(|_| profile.kind == crate::agents::Kind::Own).map(|id| {
            let of = |journal: &Path| ideae_core::own::history::History::file(&ideae_core::acp::children_dir(journal), id);
            (of(&from), of(&to))
        });
        // A remote task's: on its host.
        if crate::hosts::is_remote(&to) {
            if crate::hostfs::stat(&to).is_err() && crate::hostfs::read(&from).and_then(|bytes| crate::hostfs::write(&to, &bytes)).is_ok() {
                made.push(to);
            }
            if let Some((from, to)) = own.filter(|(_, to)| crate::hostfs::stat(to).is_err()) {
                let _ = to.parent().map(crate::hostfs::create_dir_all);
                if crate::hostfs::read(&from).and_then(|bytes| crate::hostfs::write(&to, &bytes)).is_ok() {
                    made.push(to);
                }
            }
            return made;
        }
        copy(&from, &to);
        if let Some((from, to)) = own {
            copy(&from, &to);
        }
        return made;
    }
    let adapter = profile.adapter();
    let (Some(found), Some(base)) = (session.and_then(|id| adapter.session_files(profile, from, Some(id))), adapter.session_base(profile, to)) else { return made };
    // Kept in one place for every folder (Codex): nothing to carry.
    if found.base == base {
        return made;
    }
    for rel in &found.files {
        copy(&found.base.join(rel), &base.join(rel));
    }
    made
}

/// What a question starts from: nothing, or an agent of the project.
fn context_picker(sources: Rc<Vec<QuestionSource>>, chosen: Rc<RefCell<Option<QuestionSource>>>) -> impl IntoElement {
    let name = chosen.borrow().as_ref().map_or("Start empty".to_string(), |source| source.label.clone());
    Button::new("question-context").xsmall().outline().label(format!("{name} ▾")).tooltip("What the question's agent knows when it starts").dropdown_menu(move |menu, _, _| {
        let empty = chosen.clone();
        let mut menu = menu.scrollable(true).max_h(px(320.)).item(PopupMenuItem::new("Start empty").checked(chosen.borrow().is_none()).on_click(move |_, window, _| {
            *empty.borrow_mut() = None;
            window.refresh();
        }));
        for source in sources.iter() {
            let (picked, pick) = (source.clone(), chosen.clone());
            let checked = chosen.borrow().as_ref().is_some_and(|c| c.session == source.session);
            menu = menu.item(PopupMenuItem::new(source.label.clone()).checked(checked).on_click(move |_, window, _| {
                *pick.borrow_mut() = Some(picked.clone());
                window.refresh();
            }));
        }
        menu
    })
}

/// What a question's agent is told in the task it became: where it is
/// now, and to move what it wrote in the folder it was asked in.
fn moved_here(q: &state::QuestionState, from: &Path, from_branch: &str, to: &Path, branch: &str) -> String {
    let mut told = format!(
        "[Sent by ideae, not typed: a question became a task.] You were answering a question in {} (branch {from_branch}), beside another agent working there. It is now a task of its own: you are in a worktree made for it, {}, on branch {branch}, and may change files here.",
        from.display(),
        to.display(),
    );
    if q.session.is_none() {
        told.push_str(&format!("\n\nThe question was: {}", q.title));
    }
    if q.wrote.is_empty() {
        told.push_str("\n\nIf you wrote anything there for this, move it here and remove it there. Then go on with it.");
    } else {
        let list: Vec<String> = q.wrote.iter().map(|f| format!("- {f}")).collect();
        told.push_str(&format!(
            "\n\nYou wrote these files there, relative to {}:\n{}\n\nMove into this worktree those you wrote for this (as they are now there: the other agent may have changed some), remove them there, and leave alone any that were not yours to begin with. Then go on with it.",
            from.display(),
            list.join("\n")
        ));
    }
    told
}

/// How a question's agent starts again: its session by id. One whose id
/// never came starts a new one, not the latest in the folder.
fn question_launch(task: &Path, q: &state::QuestionState) -> Option<Launch> {
    let profile = crate::agents::profile_of(task, &q.profile)?;
    let start = match &q.session {
        Some(id) => Start::Resume(id.clone()),
        None => Start::New(None),
    };
    Some(Launch { aside: true, ..Launch::new(profile, start, None) })
}

fn prompt_says_more(prompt: &str, title: &str) -> bool {
    prompt.trim().chars().count() > title.chars().count() + 10 || title.chars().count() > 50
}

/// A few words for what is asked, by the agent for quick questions; none
/// when there is no such agent or it did not answer. Not for the UI thread.
fn name_question(prompt: &str) -> Option<String> {
    quick_title(format!(
        "Give a title of at most six words for the question below, asked about a code repository, \
         in the question's language. Answer with the title only, no quotes, no period.\n\n{}",
        crate::said::cap(prompt, 4000)
    ))
}

/// A task named by its ticket's key alone: what the ticket asks for, from
/// what its agent said after reading it. Not on the UI thread.
pub(super) fn name_ticket(key: &str, said: &str) -> Option<String> {
    let name = quick_title(format!(
        "An agent was given the ticket {key} and, after reading it, said what follows. Give a title of at most \
         six words for the work the ticket asks for, in the ticket's language, without the key. Answer with the \
         title only, no quotes, no period.\n\n{}",
        crate::said::cap(said, 4000)
    ))?;
    let name = name.trim_start_matches(key).trim_start_matches([':', ' ', '-']).to_string();
    (!name.is_empty()).then_some(name)
}

/// A chat's name: what it is about, from what was asked and answered in
/// its first turn. Not on the UI thread.
pub(super) fn name_chat(asked: &str, said: &str) -> Option<String> {
    quick_title(format!(
        "Give a title of at most six words for the conversation below, in its language. Answer with the title only, \
         no quotes, no period.\n\nAsked: {}\n\nAnswered: {}",
        crate::said::cap(asked, 2000),
        crate::said::cap(said, 3000)
    ))
}

/// One line the agent for quick questions answers `text` with.
fn quick_title(text: String) -> Option<String> {
    let profile = state::with_settings(|s| s.quick_profile().cloned())?;
    let asked = profile.adapter().one_shot(&profile, &crate::agents::Ask::Quick)?;
    let (out, _) = asked.ask(&text, None, std::time::Duration::from_secs(90)).ok()?;
    let name = asked.read_answer(&out).0;
    let name = name.lines().next()?.trim().trim_matches(['"', '\'', '`', '.']).trim();
    (!name.is_empty()).then(|| crate::said::cap(name, 80))
}

/// A question's title: its first line, as long as a row shows.
fn first_line(prompt: &str) -> String {
    let line = prompt.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    crate::said::cap(line, 80)
}

/// Questions' conversations copied to start from, how full their sessions are, an answer read from its row.
pub(super) struct Asides {
    /// Conversations copied for a question to start from, until it has.
    pub(super) fork_copies: std::collections::HashMap<(PathBuf, u32), Vec<PathBuf>>,
    /// What questions' sessions were last read at, for how full they are.
    pub(super) question_usage: std::collections::HashMap<(PathBuf, u32), Option<std::time::SystemTime>>,
    /// An answer read from its row: the pointer stayed on it.
    pub(super) answer_hover: Task<()>,
}

impl Default for Asides {
    fn default() -> Self {
        Self {
            fork_copies: Default::default(),
            question_usage: Default::default(),
            answer_hover: Task::ready(()),
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
