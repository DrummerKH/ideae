//! Chats: work begun with no project (a ticket to understand, a script for
//! once, a question about another service). Each is a task of a project
//! the list does not show, a git repository beside the state made on the
//! first chat; a chat has a worktree of its own there, its agent, terminals,
//! files, questions and archive working as a task's do. A chat is of the
//! space it was started in. Taken into a project, its agent goes on with
//! the whole conversation: in a new task of that project, or as a question
//! beside the project's agent in its main checkout; the chat is archived.

use super::*;
use std::cell::Cell;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};

pub const UNTITLED: &str = "New chat";
/// Of a chat's files, the most copied into a project.
const FILES_MOST: usize = 500;

pub fn root() -> PathBuf {
    state::state_dir().join("chats")
}

pub fn is_root(path: &Path) -> bool {
    path == root()
}

/// Whether a folder is the chats' (their repository, a chat's own folder
/// or one in it): never a project of its own. Reads the disk.
pub fn holds(path: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let path = real(path);
    [root(), git::task_worktrees(&root())].iter().any(|dir| path.starts_with(real(dir)))
}

/// For what runs in a chat's folder (its agent, terminals): git stops at
/// the folder of the chats' worktrees, never finding a repository they lie
/// in (a home folder kept in git) and taking it for the chat's. None for
/// another task's folder.
pub fn ceiling_env(task: &Path) -> Option<(String, String)> {
    let parent = task.parent()?;
    (parent == git::task_worktrees(&root())).then(|| ("GIT_CEILING_DIRECTORIES".to_string(), parent.display().to_string()))
}

/// The chats' repository, with a first commit for worktrees to start from.
/// Not for the UI thread.
fn prepare(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    // Its own repository, not one it lies in (a home folder kept in git).
    if !root.join(".git").exists() {
        git::make_repository(root)?;
    }
    if git::git_status(root, &["rev-parse", "--verify", "-q", "HEAD^{commit}"]).is_err() {
        git::git_status(root, &["-c", "user.name=ideae", "-c", "user.email=ideae@localhost", "commit", "--allow-empty", "-q", "-m", "Chats"])?;
    }
    Ok(())
}

/// The files a chat made, relative to its folder: not git's, not ideae's
/// own, at most [`FILES_MOST`]. Not for the UI thread.
pub fn files_of(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut walk = vec![dir.to_path_buf()];
    while let Some(at) = walk.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if at == dir && (name == ".git" || name == ".ideae") {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => walk.push(path),
                Ok(kind) if kind.is_file() => {
                    if let Ok(rel) = path.strip_prefix(dir) {
                        found.push(rel.to_path_buf());
                    }
                    if found.len() >= FILES_MOST {
                        return found;
                    }
                }
                _ => {}
            }
        }
    }
    found.sort();
    found
}

/// `files` of `from` copied into `to`, as they are placed there; what is
/// there already stays. The copies, relative to `to`. Git leaves them out
/// (a `.gitignore` of `*` there): the chat's, not the project's work.
fn copy_files(from: &Path, files: &[PathBuf], to: &Path) -> Vec<PathBuf> {
    let mut made = Vec::new();
    if files.is_empty() {
        return made;
    }
    let _ = std::fs::create_dir_all(to);
    let _ = std::fs::write(to.join(".gitignore"), "*\n");
    for rel in files {
        let dest = to.join(rel);
        if dest.exists() {
            continue;
        }
        if let Some(dir) = dest.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::copy(from.join(rel), &dest).is_ok() {
            made.push(rel.clone());
        }
    }
    made
}

/// Where a chat's files go in a project's folder: its results, under the
/// chat's own name.
fn files_dest(root: &Path, chat_branch: &str) -> PathBuf {
    root.join(".ideae/out").join(chat_branch)
}

/// What a chat's agent is told where it goes on.
fn told_moved(chat: &Path, project: &str, there: &str, files: &[PathBuf], dest: &Path) -> String {
    let mut told = format!(
        "[Sent by ideae, not typed: this conversation began as a chat of no project, in {}. It goes on in the project {project}: {there}. Read what you need of the project before you go on.]",
        chat.display()
    );
    if !files.is_empty() {
        let list: Vec<String> = files.iter().take(40).map(|f| format!("- {}", f.display())).collect();
        let more = if files.len() > 40 { format!("\n…and {} more", files.len() - 40) } else { String::new() };
        told.push_str(&format!("\n\nThe files of the chat were copied into {}:\n{}{more}", dest.display(), list.join("\n")));
    }
    told
}

/// Where a chat goes.
#[derive(Clone, Copy, PartialEq)]
enum Goes {
    Task,
    Question,
}

impl Workspace {
    pub fn chats_project(&self) -> Option<usize> {
        self.projects.iter().position(|p| p.chats)
    }

    /// Whether the task at `path` is a chat.
    pub fn is_chat(&self, path: &Path) -> bool {
        self.find(path).is_some_and(|(pi, _)| self.projects[pi].chats)
    }

    /// A chat of no project, in the space in the window. `title` empty: one
    /// is given after its agent's first turn.
    pub fn new_chat(&mut self, title: String, prompt: String, agent: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_presenting() {
            return;
        }
        let root = root();
        let space = self.space.clone();
        let given = std::mem::take(&mut self.send_next_prompt);
        cx.spawn_in(window, async move |this, cx| {
            let made = {
                let root = root.clone();
                cx.background_spawn(async move { prepare(&root) }).await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(e) = made {
                    window.push_notification(Notification::error(e).title("Could not start a chat"), cx);
                    return;
                }
                let pi = this.add_project_root(root.clone());
                this.projects[pi].space = None;
                if !this.projects[pi].resolved_once {
                    this.resolve_projects(cx);
                }
                let now = state::now();
                let mut branch = format!("chat-{now}");
                let mut n = 1;
                while this.projects[pi].tasks.iter().any(|t| t.branch == branch) {
                    n += 1;
                    branch = format!("chat-{now}-{n}");
                }
                let title = if title.trim().is_empty() { UNTITLED.to_string() } else { title };
                this.create_task_on_branch(pi, branch.clone(), title, prompt, vec![agent], given, false, window, cx);
                if let Some(t) = this.projects[pi].tasks.iter_mut().find(|t| t.branch == branch) {
                    t.chat_space = space;
                }
                this.tell_what_is_hidden();
                this.save_later(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A chat put into a space (by id), or into none: seen in All alone.
    pub fn set_chat_space(&mut self, path: &Path, space: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let space = space.filter(|id| self.spaces.iter().any(|s| &s.id == id));
        let Some(entry) = self.entry_mut(path) else { return };
        entry.chat_space = space;
        if self.active.as_deref() == Some(path) && self.find(path).is_some_and(|(pi, ti)| !self.task_in_space(pi, ti)) {
            self.leave_task(window, cx);
        }
        self.tell_what_is_hidden();
        self.save_later(cx);
        cx.notify();
    }

    /// Delete…: asked first. Archive keeps a chat; this does not.
    pub fn delete_chat_dialog(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path).filter(|&(pi, ti)| self.projects[pi].chats && self.projects[pi].tasks[ti].busy.is_none()) else { return };
        let title = self.projects[pi].tasks[ti].label();
        let (this, path) = (cx.weak_entity(), path.to_path_buf());
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (this, path) = (this.clone(), path.clone());
            dialog
                .confirm()
                .title(format!("Delete the chat \"{title}\"?"))
                .description("Its folder goes to the system's trash, its files with it; its conversation is not kept. Archive keeps both, to bring back.")
                .ok_text("Delete")
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |w, cx| w.delete_chat(&path, window, cx));
                    true
                })
        });
    }

    /// The chat's agent ended, its folder moved to the system's trash, then
    /// git's record of it and its branch gone. No trash (Windows): it stays.
    pub fn delete_chat(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_chat(path) || self.find(path).is_some_and(|(pi, ti)| self.projects[pi].tasks[ti].busy.is_some()) {
            return;
        }
        self.stop(path, window, cx);
        let Some(entry) = self.entry_mut(path) else { return };
        entry.busy = Some("deleting…".into());
        let (branch, title) = (entry.branch.clone(), entry.label());
        cx.notify();
        let path = path.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let gone = path.clone();
            let done = cx
                .background_spawn(async move {
                    crate::trash::trash(&gone).map_err(|e| format!("It could not go to the trash ({e}): archive it instead."))?;
                    let _ = git::remove_task_worktree(&root(), &gone, &branch, false);
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match done {
                    Ok(()) => {
                        if let Some((pi, ti)) = this.find(&path) {
                            this.projects[pi].tasks.remove(ti);
                        }
                        if this.active.as_deref() == Some(path.as_path()) {
                            this.leave_task(window, cx);
                        }
                        window.push_notification(Notification::info(format!("\"{title}\" is deleted: its folder is in the system's trash.")).title("Chat deleted"), cx);
                        if this.tell_what_is_hidden() {
                            cx.notify();
                        }
                        this.save(cx);
                    }
                    Err(e) => {
                        if let Some(entry) = this.entry_mut(&path) {
                            entry.busy = None;
                        }
                        window.push_notification(Notification::error(e).title("The chat was not deleted"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A chat named after its agent's first turn, when it was given none.
    pub(super) fn name_chat(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let entry = &self.projects[pi].tasks[ti];
        if !self.projects[pi].chats || entry.title != UNTITLED {
            return;
        }
        let said = entry.view.as_ref().and_then(|v| v.read(cx).agent.said.as_ref().map(|s| s.whole.to_string()));
        let asked = entry.prompt.clone();
        let Some(said) = said.filter(|_| self.naming_tasks.insert(path.to_path_buf())) else { return };
        let path = path.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let named = cx.background_spawn(crate::procs::on_thread(move || questions::name_chat(&asked, &said))).await;
            let _ = this.update(cx, |this, cx| {
                let Some(title) = named else { return };
                if let Some(entry) = this.entry_mut(&path).filter(|e| e.title == UNTITLED) {
                    entry.title = title;
                }
                this.save_later(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Which project, and how: a new task of it, or a question in its main
    /// checkout; the chat's files copied along or not.
    pub fn to_project_dialog(&mut self, chat: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.find(chat).is_none_or(|(pi, _)| !self.projects[pi].chats) {
            return;
        }
        // Here: a chat's conversation is carried as files of this machine.
        let projects: Rc<Vec<(PathBuf, String)>> =
            Rc::new((0..self.projects.len()).filter(|&pi| self.in_space(pi) && !crate::hosts::is_remote(&self.projects[pi].path)).map(|pi| (self.projects[pi].path.clone(), self.projects[pi].name.clone())).collect());
        if projects.is_empty() {
            window.push_notification(Notification::info("Add a project of this machine first: a chat goes on in one.").title("No project to take it to"), cx);
            return;
        }
        let chosen = Rc::new(RefCell::new(projects[0].0.clone()));
        let into = Rc::new(Cell::new(Goes::Task));
        let copy = Rc::new(Cell::new(true));
        let files: Rc<RefCell<Option<Vec<PathBuf>>>> = Rc::default();
        {
            let (files, dir) = (files.clone(), chat.to_path_buf());
            cx.spawn_in(window, async move |_, cx| {
                let found = cx.background_spawn(async move { files_of(&dir) }).await;
                *files.borrow_mut() = Some(found);
                let _ = cx.update(|window, _| window.refresh());
            })
            .detach();
        }
        let this = cx.weak_entity();
        let chat = chat.to_path_buf();
        window.open_dialog(cx, move |dialog, _, _| {
            let (projects, chosen, into, copy, files, this, chat) = (projects.clone(), chosen.clone(), into.clone(), copy.clone(), files.clone(), this.clone(), chat.clone());
            let go = {
                let (chosen, into, copy, files, this, chat) = (chosen.clone(), into.clone(), copy.clone(), files.clone(), this.clone(), chat.clone());
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let to = chosen.borrow().clone();
                    let files = if copy.get() { files.borrow().clone().unwrap_or_default() } else { Vec::new() };
                    window.close_dialog(cx);
                    let _ = this.update(cx, |w, cx| match into.get() {
                        Goes::Task => w.chat_to_task(&chat, &to, files, window, cx),
                        Goes::Question => w.chat_to_question(&chat, &to, files, window, cx),
                    });
                }
            };
            dialog
                .title("Take the chat into a project")
                .w(px(560.))
                .content(move |content, _, cx| {
                    let muted = cx.theme().muted_foreground;
                    let name = projects.iter().find(|(p, _)| *p == *chosen.borrow()).map(|(_, n)| n.clone()).unwrap_or_default();
                    let picker = {
                        let (projects, chosen) = (projects.clone(), chosen.clone());
                        Button::new("chat-project").small().outline().label(format!("{name} ▾")).dropdown_menu(move |menu, _, _| {
                            let mut menu = menu.scrollable(true).max_h(px(320.));
                            for (path, name) in projects.iter() {
                                let (pick, path) = (chosen.clone(), path.clone());
                                let on = *chosen.borrow() == path;
                                menu = menu.item(PopupMenuItem::new(name.clone()).checked(on).on_click(move |_, window, _| {
                                    *pick.borrow_mut() = path.clone();
                                    window.refresh();
                                }));
                            }
                            menu
                        })
                    };
                    let way = |id: &'static str, label: &'static str, what: Goes| {
                        let into = into.clone();
                        Button::new(id).small().label(label).selected(into.get() == what).on_click(move |_, window, _| {
                            into.set(what);
                            window.refresh();
                        })
                    };
                    let said = match into.get() {
                        Goes::Task => "A worktree of its own on a new branch: its agent goes on there with the whole conversation, and may change files.",
                        Goes::Question => "Beside the project's agent, in its main checkout: its agent goes on there with the whole conversation as a question, which you can make a task later.",
                    };
                    let found = files.borrow().clone();
                    content.child(
                        v_flex()
                            .gap_3()
                            .child(h_flex().gap_2().items_center().child(div().text_sm().child("Project")).child(picker))
                            .child(h_flex().gap_1().child(way("chat-as-task", "A new task", Goes::Task)).child(way("chat-as-question", "A question in its main checkout", Goes::Question)))
                            .child(div().text_xs().text_color(muted).child(said))
                            .child(match found {
                                None => div().text_xs().text_color(muted).child("Looking at the chat's files…").into_any_element(),
                                Some(found) if found.is_empty() => div().text_xs().text_color(muted).child("The chat made no files.").into_any_element(),
                                Some(found) => {
                                    let copy = copy.clone();
                                    let label = match found.len() {
                                        1 => "Copy its file into .ideae/out/ there, where its agent is told to look".to_string(),
                                        n if n >= FILES_MOST => format!("Copy its first {n} files into .ideae/out/ there, where its agent is told to look"),
                                        n => format!("Copy its {n} files into .ideae/out/ there, where its agent is told to look"),
                                    };
                                    gpui_kit::component::checkbox::Checkbox::new("chat-copy-files")
                                        .label(label)
                                        .checked(copy.get())
                                        .on_click(move |on, window, _| {
                                            copy.set(*on);
                                            window.refresh();
                                        })
                                        .into_any_element()
                                }
                            })
                            .child(div().text_xs().text_color(muted).child("The chat is archived then, as a task is: restored from Archived… if you need it again.")),
                    )
                })
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("chat-move-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("chat-move").primary().label("Go on there").on_click(go)),
                )
        });
    }

    /// The chat's agent, its session and its branch: what goes on elsewhere.
    fn chat_agent(&self, chat: &Path) -> Option<(crate::agents::Profile, Option<String>, String, String)> {
        let (pi, ti) = self.find(chat)?;
        let t = &self.projects[pi].tasks[ti];
        let id = t.sessions.last().map(|s| s.profile.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| t.agent.clone());
        let (agents, default) = crate::agents::profiles_for(chat);
        let profile = crate::agents::resolve(&agents, &[&id], None, &default).cloned()?;
        let session = t.sessions.last().and_then(|s| s.id.clone());
        let title = if t.title == UNTITLED { "Chat".to_string() } else { t.title.clone() };
        Some((profile, session, t.branch.clone(), title))
    }

    /// Archived, saying where it went: what it did goes on there.
    fn chat_gone(&mut self, chat: &Path, to: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.entry_mut(chat) {
            entry.note = format!("Taken to {to}");
        }
        self.archive_now(chat, None, window, cx);
    }

    /// A new task of the project at `repo`, its agent the chat's, going on
    /// with its conversation (as a question becomes a task).
    fn chat_to_task(&mut self, chat: &Path, repo: &Path, files: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((profile, session, chat_branch, title)) = self.chat_agent(chat) else { return };
        let Some(pi) = self.projects.iter().position(|p| p.path == repo) else { return };
        let branch = naming::branch_name_as(&title, &self.projects[pi].values().branch);
        let base = self.projects[pi].values().base.clone();
        let task = git::task_worktree_dir(repo, &branch);
        if let Some(why) = self.task_in_the_way(pi, &task, &branch) {
            window.push_notification(Notification::error(why).title("Could not make the task"), cx);
            return;
        }
        let prompt = self.find(chat).map(|(ci, cti)| self.projects[ci].tasks[cti].prompt.clone()).unwrap_or_default();
        // Its agent ends here before it goes on there: one conversation, one process.
        self.stop(chat, window, cx);
        let name = self.projects[pi].name.clone();
        let p = &mut self.projects[pi];
        p.collapsed = false;
        p.tasks.push(TaskEntry {
            path: task.clone(),
            branch: branch.clone(),
            title: title.clone(),
            last_active: state::now(),
            busy: Some("creating…".into()),
            prompt,
            created: state::now(),
            agent: profile.id.clone(),
            sessions: session.iter().map(|id| state::AgentSession { profile: profile.id.clone(), id: Some(id.clone()), started: state::now() }).collect(),
            fresh: session.is_none(),
            ..Default::default()
        });
        self.save_later(cx);
        cx.notify();
        let (repo, from) = (repo.to_path_buf(), chat.to_path_buf());
        cx.spawn_in(window, async move |this, cx| {
            let copy_env = state::settings().copy_env;
            let (task_dir, from_dir, carried) = (task.clone(), from.clone(), session.clone());
            let made = cx
                .background_spawn(async move {
                    let copy = crate::project_config::resolve(&repo).config.task.copy;
                    let made = git::new_task_worktree(&repo, &branch, &base, copy_env && copy.is_none());
                    if let (Ok((dir, _)), Some(copy)) = (&made, copy) {
                        crate::project_config::copy_ignored(&repo, dir, &copy);
                    }
                    let copied = match &made {
                        Ok(_) => {
                            questions::carry_session(&profile, &from_dir, &task_dir, carried.as_deref(), None);
                            copy_files(&from_dir, &files, &files_dest(&task_dir, &chat_branch))
                        }
                        Err(_) => Vec::new(),
                    };
                    made.map(|(_, told)| (told, copied, chat_branch))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match made {
                    Ok((told, copied, chat_branch)) => {
                        if let Some(entry) = this.entry_mut(&task) {
                            entry.busy = None;
                        }
                        if let Some(told) = told {
                            window.push_notification(Notification::info(told).title("On a branch there was already").autohide(false), cx);
                        }
                        this.switch(&task, window, cx);
                        this.task_made(&task, window, cx);
                        let there = format!("a task of its own, in a worktree made for it, {}, on branch {}; you may change files here", task.display(), this.entry_mut(&task).map(|e| e.branch.clone()).unwrap_or_default());
                        let told = told_moved(&from, &name, &there, &copied, &files_dest(&task, &chat_branch));
                        if let Some(view) = this.entry_mut(&task).and_then(|e| e.view.clone()) {
                            view.update(cx, |t, cx| t.queue_prompt(told, true, window, cx));
                        }
                        this.chat_gone(&from, format!("{name}: {title}"), window, cx);
                    }
                    Err(e) => {
                        this.drop_unmade(&task);
                        window.push_notification(Notification::error(e).title("Could not make the task"), cx);
                    }
                }
                this.save_later(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A question of the project at `repo`, in its main checkout: the
    /// chat's agent goes on there as one, from its conversation.
    fn chat_to_question(&mut self, chat: &Path, repo: &Path, files: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((profile, session, chat_branch, title)) = self.chat_agent(chat) else { return };
        let Some(name) = self.projects.iter().find(|p| p.path == repo).map(|p| p.name.clone()) else { return };
        let prompt = self.find(chat).map(|(ci, cti)| self.projects[ci].tasks[cti].prompt.clone()).unwrap_or_default();
        self.stop(chat, window, cx);
        let (from, root) = (chat.to_path_buf(), repo.to_path_buf());
        cx.spawn_in(window, async move |this, cx| {
            let (dir, dest) = (from.clone(), files_dest(&root, &chat_branch));
            let to = dest.clone();
            let copied = cx.background_spawn(async move { copy_files(&dir, &files, &to) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                // By its path: the list may have changed meanwhile.
                let Some(pi) = this.projects.iter().position(|p| p.path == root) else { return };
                let there = "a question asked in its main checkout, beside the project's own agent, which goes on with its work there: change files only when asked to".to_string();
                let mut told = told_moved(&from, &name, &there, &copied, &dest);
                // Its conversation not carried (its id never came): what it was asked, at least.
                if session.is_none() && !prompt.is_empty() {
                    told.push_str(&format!("\n\nThe chat began with: {prompt}"));
                }
                let chat = from.clone();
                let then: questions::AskedThen = Box::new(move |this, main, n, window, cx| {
                    if let Some(n) = n {
                        // Named as the chat was, not after what it is told of the move.
                        this.rename_question(main, n, title.clone(), cx);
                        this.chat_gone(&chat, format!("{name}: a question, {title}"), window, cx);
                    }
                });
                this.ask_going_on(pi, told, profile.id.clone(), session.map(|id| (id, from.clone())), then, window, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod ui_tests {
    /// Chats are tasks of a project the window never shows as one: not in
    /// the Spaces dialog, Settings' layers, the project in hand, a project's
    /// commands; a chat of All is seen there alone, dragged onto a space it
    /// is of that space. Its git is out of sight, its agent's git stops at
    /// its folder, its automation never runs.
    #[gpui_kit::test]
    fn a_chat_is_no_project_and_is_dragged_into_a_space(cx: &mut gpui_kit::TestAppContext) {
        use crate::state::{ProjectState, State, TaskState};
        use crate::workspace::Workspace;
        use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
        use gpui_kit::{AppContext as _, Bounds, MouseButton, Point, WindowBounds, WindowOptions, px, size};
        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ideae-chats-ui-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // SAFETY: set before anything of the app reads them, one window at a time.
        unsafe {
            std::env::set_var("IDEAE_STATE", dir.join("state.json"));
            std::env::set_var("IDEAE_NO_DAEMON", "1");
        }
        let (repo, chats) = (dir.join("repo"), dir.join("chats"));
        let worktrees = crate::git::task_worktrees(&chats);
        let (loose, sorted) = (worktrees.join("chat-1"), worktrees.join("chat-2"));
        let chat = |path: &std::path::Path, title: &str, space: Option<&str>| TaskState { path: path.to_path_buf(), branch: path.file_name().unwrap().to_string_lossy().into(), title: title.into(), chat_space: space.map(str::to_string), ..Default::default() };
        let saved = State {
            spaces: vec![crate::workspace::spaces::Space { id: "w".into(), name: "Work".into(), ..Default::default() }],
            projects: vec![
                ProjectState { path: chats.clone(), tasks: vec![chat(&loose, "Loose chat", None), chat(&sorted, "Work chat", Some("w"))], ..Default::default() },
                ProjectState { path: repo.clone(), tasks: vec![TaskState { path: repo.clone(), branch: "main".into(), main: true, ..Default::default() }], ..Default::default() },
            ],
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
        let row = |path: &std::path::Path| gpui_kit::SharedString::from(format!("task-{}", path.display()));
        workspace.update(cx, |w, cx| {
            let ci = w.chats_project().expect("the chats' project");
            assert_eq!(w.projects[ci].name, "No project");
            assert!(!w.in_space(ci) && w.first_project().is_some_and(|pi| !w.projects[pi].chats), "never the project a new task goes to");
            assert!(w.is_chat(&loose) && !w.is_chat(&repo));
            // Settings: kept in its place, not offered.
            let drafts = w.layer_drafts();
            assert_eq!(drafts.projects.iter().map(|p| p.chats).collect::<Vec<_>>(), [true, false]);
            // Its commands: no branch, variants or comparing.
            let hand = crate::commands::InHand { chat: true, ..crate::commands::InHand::basic(&w.projects[ci].tasks[0]) };
            use crate::commands::TaskCommand as T;
            assert!(hand.allows(T::Archive) && hand.allows(T::Rename));
            assert!(!hand.allows(T::AnotherVariant) && !hand.allows(T::CopyBranchName) && !hand.allows(T::CompareWithBranch));
            // Shown in hand, a chat is no project in hand.
            w.active = Some(loose.clone());
            assert_eq!((w.active_project(), w.project_in_hand()), (None, None));
            w.active = None;
            cx.notify();
        });
        // Its agent's and terminals' git stops at the chats' folder; another task's is not told.
        assert_eq!(super::ceiling_env(&loose), Some(("GIT_CEILING_DIRECTORIES".to_string(), worktrees.display().to_string())));
        assert_eq!(super::ceiling_env(&repo.join("t")), None);
        assert!(super::holds(&chats) && super::holds(&loose.join("notes")) && !super::holds(&repo));
        assert_eq!(workspace.update(cx, |w, _| w.add_project(&chats)), None, "the chats' folder is not added as a project");
        // All: both chats, in the block above the projects.
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("chats-header").is_some());
            assert!(window.try_find(row(&loose)).is_some() && window.try_find(row(&sorted)).is_some());
            assert!(window.try_find("chat-spaces").is_none(), "the spaces to drop on only while a chat is dragged");
        })
        .unwrap();
        // The Spaces dialog sorts the projects, not the chats.
        cx.update_window(handle.into(), |_, window, cx| {
            workspace.update(cx, |w, cx| w.spaces_dialog(window, cx));
            window.render_frame(cx);
            let ci = workspace.read(cx).chats_project().unwrap();
            assert!(window.try_find(gpui_kit::SharedString::from(format!("sort-{}-all", 1 - ci))).is_some());
            assert!(window.try_find(gpui_kit::SharedString::from(format!("sort-{ci}-all"))).is_none(), "no row for the chats");
            gpui_kit::component::WindowExt::close_all_dialogs(window, cx);
        })
        .unwrap();
        // The loose chat dragged onto Work: of that space then.
        cx.update_window(handle.into(), |_, window, cx| {
            let at = window.find(row(&loose)).bounds().center();
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_move(at + Point { x: px(4.), y: px(20.) }, Some(MouseButton::Left), cx);
            let chip = window.find("chat-space-w").bounds().center();
            window.pointer_move(chip, Some(MouseButton::Left), cx);
            window.pointer_up(chip, MouseButton::Left, cx);
            window.render_frame(cx);
            assert!(window.try_find("chat-spaces").is_none(), "gone with the drag");
        })
        .unwrap();
        workspace.update(cx, |w, _| {
            let (pi, ti) = w.find(&loose).unwrap();
            assert_eq!(w.projects[pi].tasks[ti].chat_space.as_deref(), Some("w"));
        });
        // In Work: both of its chats; the block goes with none to show.
        cx.update_window(handle.into(), |_, window, cx| {
            workspace.update(cx, |w, cx| w.switch_space(Some("w".into()), window, cx));
            window.render_frame(cx);
            assert!(window.try_find(row(&loose)).is_some() && window.try_find(row(&sorted)).is_some());
            workspace.update(cx, |w, cx| {
                for t in w.projects.iter_mut().flat_map(|p| &mut p.tasks) {
                    t.chat_space = None;
                }
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.try_find("chats-header").is_none(), "no chat of this space: no block");
        })
        .unwrap();
        cx.quit();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::{copy_files, files_of, prepare};

    /// A chat's folder: a repository with a commit, made once; its files
    /// but git's and ideae's, copied into a project where git leaves them out.
    #[test]
    fn a_chat_s_files_go_to_a_project_out_of_its_commits() {
        let dir = std::env::temp_dir().join(format!("ideae-chats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (root, chat, project) = (dir.join("chats"), dir.join("chat"), dir.join("project"));
        prepare(&root).unwrap();
        prepare(&root).unwrap();
        assert!(crate::git::git_status(&root, &["rev-parse", "--verify", "-q", "HEAD^{commit}"]).is_ok(), "a commit to start worktrees from");
        for (rel, text) in [("notes/plan.md", "plan"), ("run.sh", "echo"), (".git/HEAD", "x"), (".ideae/out/said.md", "x")] {
            std::fs::create_dir_all(chat.join(rel).parent().unwrap()).unwrap();
            std::fs::write(chat.join(rel), text).unwrap();
        }
        let files = files_of(&chat);
        assert_eq!(files, vec![std::path::PathBuf::from("notes/plan.md"), "run.sh".into()]);
        prepare(&project).unwrap();
        let dest = project.join(".ideae/out/chat-1");
        assert_eq!(copy_files(&chat, &files, &dest).len(), 2);
        assert_eq!(std::fs::read_to_string(dest.join("notes/plan.md")).unwrap(), "plan");
        let status = crate::git::git_status(&project, &["status", "--porcelain", "--untracked-files=all"]).unwrap();
        assert!(status.trim().is_empty(), "nothing to commit: {status}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
