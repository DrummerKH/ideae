//! Add project → Clone a repository…: one of the code hosts you are signed
//! in to (its integration's, or github.com and gitlab.com through gh and
//! glab), a repository of yours chosen from its list or typed (a path
//! there, or any address), and the folder it goes in. Cloned, it is a
//! project, its main thread open.

use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    notification::Notification,
    v_flex,
};
use gpui_kit::{TestSupportExt as _, prelude::FluentBuilder as _, *};

use super::Workspace;
use crate::integrations::repos::{self, Origin, Progress, Repo, Source};

/// Rows shown at most: more are found by typing.
const SHOWN: usize = 200;

#[derive(Default)]
struct Cloning {
    sources: Vec<Source>,
    source: usize,
    /// Each source's list by host: none while it is asked.
    lists: HashMap<String, Option<Result<Vec<Repo>, String>>>,
    /// A repository of the list, by its path.
    chosen: Option<String>,
    busy: bool,
    error: Option<String>,
    /// Closed while cloning: what came of it is a notification.
    closed: bool,
    /// Closed by its id: another dialog may be over it by then (what ssh asks).
    dialog: Option<gpui_kit::component::dialog::DialogId>,
    progress: Progress,
}

impl Cloning {
    fn source(&self) -> Option<&Source> {
        self.sources.get(self.source)
    }

    /// What goes: an address typed, else the repository chosen, else the
    /// one the words typed leave, else a path typed.
    fn origin(&self, typed: &str) -> Option<Origin> {
        let source = self.source()?;
        let hosted = |path: &str| Origin::Hosted { source: source.clone(), path: path.to_string() };
        let only = || match self.lists.get(&source.host) {
            Some(Some(Ok(all))) if !typed.trim().is_empty() => match rows(all, typed).0.as_slice() {
                [one] => Some(one.path.clone()),
                _ => None,
            },
            _ => None,
        };
        match (Origin::read(typed, Some(source)), &self.chosen) {
            (Some(url @ Origin::Url(_)), _) => Some(url),
            (_, Some(path)) => Some(hosted(path)),
            // A path typed is that one, whatever row has its words.
            (Some(path), None) => Some(path),
            (None, None) => only().map(|path| hosted(&path)),
        }
    }
}

/// The folders `projects` are in, those with the most first (the latest
/// added first among equals), home written `~`. At most [`FOLDERS`].
fn folders_of<'a>(projects: impl DoubleEndedIterator<Item = &'a std::path::Path>, home: Option<&std::path::Path>) -> Vec<String> {
    let mut counted: Vec<(PathBuf, usize)> = Vec::new();
    for parent in projects.rev().filter_map(|p| p.parent()) {
        match counted.iter_mut().find(|(f, _)| f == parent) {
            Some((_, n)) => *n += 1,
            None => counted.push((parent.to_path_buf(), 1)),
        }
    }
    // Stable: the latest added stays first among equals.
    counted.sort_by(|a, b| b.1.cmp(&a.1));
    counted
        .into_iter()
        .take(FOLDERS)
        .map(|(folder, _)| match home {
            Some(home) if folder == home => "~".to_string(),
            Some(home) if folder.starts_with(home) => format!("~/{}", folder.strip_prefix(home).unwrap_or(&folder).display()),
            _ => folder.display().to_string(),
        })
        .collect()
}

/// Folders of projects offered at most.
const FOLDERS: usize = 6;

/// The repositories of a list that have each word typed, and how many more.
fn rows<'a>(all: &'a [Repo], typed: &str) -> (Vec<&'a Repo>, usize) {
    let words: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
    let found: Vec<&Repo> = all
        .iter()
        .filter(|r| {
            let (path, about) = (r.path.to_lowercase(), r.description.to_lowercase());
            words.iter().all(|w| path.contains(w.as_str()) || about.contains(w.as_str()))
        })
        .collect();
    let more = found.len().saturating_sub(SHOWN);
    (found.into_iter().take(SHOWN).collect(), more)
}

impl Workspace {
    /// The code hosts this window's settings set up (Settings, the space's), then the public ones.
    fn clone_sources(&self) -> Vec<Source> {
        let global = crate::state::with_settings(crate::layers::global_layer);
        let space = self.space.as_ref().and_then(|id| self.spaces.iter().find(|s| &s.id == id)).map(|s| &s.settings);
        let resolved = crate::layers::resolve(&global, space, None, &crate::layers::Overrides::default());
        repos::sources(&crate::integrations::of_resolved(&resolved))
    }

    /// The folders this machine's projects are in, to clone into one of them.
    fn clone_folders(&self) -> Vec<String> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        folders_of(self.projects.iter().filter(|p| !p.chats && !crate::hosts::is_remote(&p.path)).map(|p| p.path.as_path()), home.as_deref())
    }

    pub fn clone_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = Rc::new(RefCell::new(Cloning { sources: self.clone_sources(), ..Default::default() }));
        let typed = cx.new(|cx| InputState::new(window, cx).placeholder("Type to narrow, or a path there (owner/repo), or any address (https://…, git@host:…)"));
        // Where a clone goes unless told: where most projects are, else home.
        let folders = Rc::new(self.clone_folders());
        let folder_text = folders.first().cloned().unwrap_or_else(|| "~".into());
        let folder = cx.new(|cx| InputState::new(window, cx).default_value(folder_text));
        // A repository chosen goes when what is typed leaves it out.
        let listening = Rc::new(vec![cx.subscribe_in(&typed, window, {
            let state = state.clone();
            move |_, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    let mut s = state.borrow_mut();
                    let host = s.source().map(|source| source.host.clone()).unwrap_or_default();
                    let kept = match (&s.chosen, s.lists.get(&host)) {
                        (Some(path), Some(Some(Ok(all)))) => rows(all, &text).0.iter().any(|r| &r.path == path),
                        _ => false,
                    };
                    if !kept {
                        s.chosen = None;
                    }
                    s.error = None;
                    drop(s);
                    window.refresh();
                }
            }
        })]);
        // A source's list, asked once.
        let load: Rc<dyn Fn(&mut Window, &mut App)> = {
            let state = state.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let Some(source) = state.borrow().source().cloned() else { return };
                if state.borrow().lists.contains_key(&source.host) {
                    return;
                }
                state.borrow_mut().lists.insert(source.host.clone(), None);
                let state = state.clone();
                window
                    .spawn(cx, async move |cx| {
                        let job = source.clone();
                        let listed = cx.background_spawn(crate::procs::on_thread(move || repos::list(&job).map_err(|e| e.to_string()))).await;
                        state.borrow_mut().lists.insert(source.host, Some(listed));
                        let _ = cx.update(|window, _| window.refresh());
                    })
                    .detach();
            })
        };
        load(window, cx);
        let this = cx.weak_entity();
        let apply: Rc<dyn Fn(&mut Window, &mut App)> = {
            let (state, typed, folder, this) = (state.clone(), typed.clone(), folder.clone(), this.clone());
            Rc::new(move |window: &mut Window, cx: &mut App| {
                if state.borrow().busy {
                    return;
                }
                let Some(origin) = state.borrow().origin(&typed.read(cx).value()) else {
                    state.borrow_mut().error = Some("Choose a repository, or type its path or address.".into());
                    return window.refresh();
                };
                let place = folder.read(cx).value().trim().to_string();
                if place.is_empty() {
                    state.borrow_mut().error = Some("Say which folder it goes in.".into());
                    return window.refresh();
                }
                let place = crate::git::home_expanded(&place);
                {
                    let mut s = state.borrow_mut();
                    s.busy = true;
                    s.error = None;
                    s.progress = Progress::default();
                }
                window.refresh();
                let (state, this) = (state.clone(), this.clone());
                let progress = state.borrow().progress.clone();
                window
                    .spawn(cx, async move |cx| {
                        let job = origin.clone();
                        let mut cloning = cx.background_spawn(crate::procs::on_thread(move || {
                            if !place.is_absolute() {
                                return Err(format!("{} is not a whole path", place.display()));
                            }
                            std::fs::create_dir_all(&place).map_err(|e| format!("{}: {e}", place.display()))?;
                            let into = repos::target(&place, &job)?;
                            repos::clone(&job, &into, &progress)?;
                            // As a folder picked is added: its repository's own, links followed.
                            let root = super::project_root(&into).ok_or_else(|| format!("{} is not a git repository once cloned", into.display()))?;
                            crate::git::adopt(&root);
                            Ok(root)
                        }));
                        // What git says of its progress, shown as it goes.
                        let done = loop {
                            let tick = cx.background_executor().timer(std::time::Duration::from_millis(250));
                            match futures::future::select(cloning, tick).await {
                                futures::future::Either::Left((done, _)) => break done,
                                futures::future::Either::Right((_, still)) => {
                                    cloning = still;
                                    if !state.borrow().closed {
                                        let _ = cx.update(|window, _| window.refresh());
                                    }
                                }
                            }
                        };
                        let _ = cx.update(|window, cx| {
                            let closed = state.borrow().closed;
                            match done {
                                Ok(root) => {
                                    let _ = this.update(cx, |w, cx| {
                                        let ix = w.add_project_root(root);
                                        w.sync_worktrees(window, cx);
                                        w.open_main(ix, window, cx);
                                        cx.notify();
                                    });
                                    if let Some(id) = state.borrow().dialog.filter(|_| !closed) {
                                        window.close_dialog_by_id(id, cx);
                                    }
                                }
                                Err(why) if closed => window.push_notification(Notification::error(why).title(format!("{}: not cloned", origin.label())), cx),
                                Err(why) => {
                                    let mut s = state.borrow_mut();
                                    s.busy = false;
                                    s.error = Some(why);
                                }
                            }
                            window.refresh();
                        });
                    })
                    .detach();
            })
        };
        let choose_folder: Rc<dyn Fn(&mut Window, &mut App)> = {
            let folder = folder.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Clone here".into()) });
                let folder = folder.clone();
                window
                    .spawn(cx, async move |cx| {
                        if let Ok(Ok(Some(paths))) = picked.await {
                            if let Some(path) = paths.into_iter().next() {
                                let _ = cx.update(|window, cx| folder.update(cx, |f, cx| f.set_value(path.display().to_string(), window, cx)));
                            }
                        }
                    })
                    .detach();
            })
        };
        let focused = Rc::new(std::cell::Cell::new(false));
        let opened = state.clone();
        let id = window.open_dialog(cx, move |dialog, _, _| {
            let _ = &listening;
            let (state, typed, folder, load, apply, choose_folder, focused, folders) = (state.clone(), typed.clone(), folder.clone(), load.clone(), apply.clone(), choose_folder.clone(), focused.clone(), folders.clone());
            let busy = state.borrow().busy;
            let (closing, ok, footer_apply) = (state.clone(), apply.clone(), apply.clone());
            dialog
                .title("Clone a repository")
                .w(px(640.))
                .on_close(move |_, _, _| closing.borrow_mut().closed = true)
                .on_ok(move |_, window, cx| {
                    ok(window, cx);
                    false
                })
                .content(move |content, window, cx| {
                    if !focused.replace(true) {
                        let typed = typed.clone();
                        window.defer(cx, move |window, cx| typed.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    let muted = cx.theme().muted_foreground;
                    let s = state.borrow();
                    let text = typed.read(cx).value().to_string();
                    // The code hosts, as a row of choices.
                    let sources = h_flex().flex_wrap().gap_1().items_center().child(div().text_sm().mr_1().child("From")).children(s.sources.iter().enumerate().map(|(ix, source)| {
                        let (state, load) = (state.clone(), load.clone());
                        Button::new(("clone-source", ix)).small().ghost().label(source.label.clone()).tooltip(source.host.clone()).selected(ix == s.source).disabled(busy).on_click(move |_, window, cx| {
                            {
                                let mut s = state.borrow_mut();
                                s.source = ix;
                                s.chosen = None;
                                s.error = None;
                            }
                            load(window, cx);
                            window.refresh();
                        })
                    }));
                    let list_of = s.source().and_then(|source| s.lists.get(&source.host)).cloned().flatten();
                    let mut list = v_flex().id("clone-list").gap_0p5().h(px(300.)).overflow_y_scroll();
                    match &list_of {
                        None => list = list.child(div().p_2().text_xs().text_color(muted).child("Asking for your repositories…")),
                        Some(Err(why)) => list = list.child(div().p_2().text_xs().text_color(muted).child(format!("{why}. A path or an address typed above is cloned all the same."))),
                        Some(Ok(all)) => {
                            let (shown, more) = rows(all, &text);
                            if shown.is_empty() {
                                list = list.child(div().p_2().text_xs().text_color(muted).child(if all.is_empty() { "No repositories of yours there." } else { "None has these words." }));
                            }
                            // The row of what goes: chosen, typed, or the one the words leave.
                            let goes = match s.origin(&text) {
                                Some(Origin::Hosted { path, .. }) => Some(path),
                                _ => None,
                            };
                            for (ix, repo) in shown.into_iter().enumerate() {
                                let on = goes.as_deref() == Some(repo.path.as_str());
                                let marks = [(repo.private, "private"), (repo.fork, "fork"), (repo.archived, "archived")].into_iter().filter(|(on, _)| *on).map(|(_, m)| m);
                                let (state, path, apply) = (state.clone(), repo.path.clone(), apply.clone());
                                list = list.child(
                                    v_flex()
                                        .id(("clone-row", ix))
                                        .test_support()
                                        .px_2()
                                        .py_1()
                                        .rounded(cx.theme().radius)
                                        .cursor_pointer()
                                        .when(on, |row| row.bg(cx.theme().accent))
                                        .hover(|row| row.bg(cx.theme().accent.opacity(0.6)))
                                        .child(h_flex().gap_2().child(div().flex_1().min_w_0().truncate().text_sm().child(repo.path.clone())).children(marks.map(|m| div().flex_none().text_xs().text_color(muted).child(m))))
                                        .when(!repo.description.is_empty(), |row| row.child(div().text_xs().text_color(muted).truncate().child(repo.description.clone())))
                                        .on_click(move |event, window, cx| {
                                            if busy {
                                                return;
                                            }
                                            // A click chooses it, another leaves it; a double click clones it.
                                            let twice = event.click_count() >= 2;
                                            {
                                                let mut s = state.borrow_mut();
                                                s.chosen = if s.chosen.as_deref() == Some(path.as_str()) && !twice { None } else { Some(path.clone()) };
                                                s.error = None;
                                            }
                                            if twice {
                                                apply(window, cx);
                                            }
                                            window.refresh();
                                        }),
                                );
                            }
                            if more > 0 {
                                list = list.child(div().p_2().text_xs().text_color(muted).child(format!("and {more} more: type to narrow")));
                            }
                        }
                    }
                    // What it does, as chosen and typed; how it goes; what went wrong.
                    let place = folder.read(cx).value().trim().to_string();
                    let said = match (&s.error, s.busy, s.origin(&text)) {
                        (Some(e), _, _) => div().text_xs().text_color(cx.theme().danger).child(e.clone()),
                        (None, true, _) => {
                            let now = s.progress.lock().unwrap_or_else(|e| e.into_inner()).clone();
                            div().text_xs().text_color(muted).truncate().child(if now.is_empty() { "Cloning…".to_string() } else { now })
                        }
                        (None, false, Some(origin)) => div().text_xs().text_color(muted).child(format!("Clones {} into {}/{}", origin.label(), place.trim_end_matches('/'), origin.name())),
                        (None, false, None) => div().text_xs().text_color(muted).child("Your sign-in to the host is its CLI's (gh, glab), and git's for an address; ssh asks here what it needs."),
                    };
                    let choose = choose_folder.clone();
                    // The folders other projects are in, a click away; none to offer for one alone, already in the field.
                    let offered = (folders.len() > 1).then(|| {
                        h_flex().flex_wrap().gap_1().children(folders.iter().enumerate().map(|(ix, f)| {
                            let (folder, f) = (folder.clone(), f.clone());
                            Button::new(("clone-folder-of", ix)).xsmall().ghost().label(f.clone()).selected(place.trim_end_matches('/') == f).disabled(busy).on_click(move |_, window, cx| {
                                folder.update(cx, |input, cx| input.set_value(f.clone(), window, cx));
                                window.refresh();
                            })
                        }))
                    });
                    content.child(
                        v_flex()
                            .gap_2()
                            .child(sources)
                            .child(Input::new(&typed))
                            .child(list)
                            .child(
                                v_flex().gap_1().child(div().text_xs().text_color(muted).child("Into the folder")).child(
                                    h_flex().gap_2().child(div().flex_1().child(Input::new(&folder))).child(Button::new("clone-folder").small().outline().label("Choose…").disabled(busy).on_click(move |_, window, cx| choose(window, cx))),
                                )
                                .children(offered),
                            )
                            .child(said),
                    )
                })
                .footer(h_flex().justify_end().child(Button::new("clone-project").primary().label(if busy { "Cloning…" } else { "Clone" }).disabled(busy).on_click(move |_, window, cx| footer_apply(window, cx))))
        });
        opened.borrow_mut().dialog = Some(id);
    }
}

#[cfg(test)]
mod tests {
    use super::{Cloning, Origin, Repo, SHOWN, Source, folders_of, rows};
    use std::path::Path;
    use crate::integrations::Kind;

    #[test]
    fn rows_have_each_word_typed() {
        let repo = |path: &str, description: &str| Repo { path: path.into(), description: description.into(), ..Default::default() };
        let all = [repo("acme/web", "The site"), repo("acme/api", "Billing service"), repo("me/dotfiles", "")];
        let paths = |typed: &str| rows(&all, typed).0.into_iter().map(|r| r.path.as_str()).collect::<Vec<_>>();
        assert_eq!(paths(""), ["acme/web", "acme/api", "me/dotfiles"]);
        assert_eq!(paths("ACME billing"), ["acme/api"]);
        assert_eq!(paths("acme site"), ["acme/web"]);
        assert!(paths("nothing").is_empty());
        let many: Vec<Repo> = (0..SHOWN + 5).map(|i| repo(&format!("o/r{i}"), "")).collect();
        assert_eq!(rows(&many, "o/").1, 5);
    }

    #[test]
    fn folders_are_those_of_most_projects_first() {
        let projects = ["/h/src/a", "/h/work/b", "/h/src/c", "/srv/d", "/h/work/e", "/h/work/f", "/h/x"].map(Path::new);
        assert_eq!(folders_of(projects.into_iter(), Some(Path::new("/h"))), ["~/work", "~/src", "~", "/srv"]);
        assert_eq!(folders_of([Path::new("/h/src/a"), Path::new("/srv/b")].into_iter(), None), ["/srv", "/h/src"], "the latest added first among equals");
        assert!(folders_of(std::iter::empty(), None).is_empty());
    }

    #[test]
    fn what_goes_is_an_address_the_one_chosen_or_the_one_left() {
        let gh = Source { kind: Kind::GitHub, host: "github.com".into(), label: "GitHub".into() };
        let repo = |path: &str| Repo { path: path.into(), ..Default::default() };
        let mut s = Cloning { sources: vec![gh.clone()], ..Default::default() };
        s.lists.insert("github.com".into(), Some(Ok(vec![repo("acme/web"), repo("acme/api")])));
        let path = |o: Option<Origin>| match o {
            Some(Origin::Hosted { path, .. }) => path,
            Some(Origin::Url(url)) => url,
            None => String::new(),
        };
        assert_eq!(path(s.origin("")), "", "nothing chosen or typed");
        assert_eq!(path(s.origin("acme")), "", "two left");
        assert_eq!(path(s.origin("web")), "acme/web", "one left");
        assert_eq!(path(s.origin("other/thing")), "other/thing", "a path typed");
        s.lists.insert("github.com".into(), Some(Ok(vec![repo("acme/web-legacy"), repo("acme/api")])));
        assert_eq!(path(s.origin("acme/web")), "acme/web", "a path typed, not the one row that has it");
        s.chosen = Some("acme/api".into());
        assert_eq!(path(s.origin("acme")), "acme/api");
        assert_eq!(path(s.origin("git@host:x/y.git")), "git@host:x/y.git", "an address over the one chosen");
    }
}
