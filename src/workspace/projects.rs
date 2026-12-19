//! Projects added, removed and put in order; their worktrees followed on disk, their base branches fetched.

use super::*;

impl Workspace {
    /// Fetches the base branch of projects with a remote, each as often as
    /// Settings say; the task views see the new refs on their next poll.
    pub(super) fn fetch_bases(&mut self, cx: &mut Context<Self>) {
        let minutes = state::settings().fetch_minutes;
        // Not while saving power: a fetch wakes the network for every project.
        if minutes == 0 || crate::lsp::POWER_SAVING.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let every = std::time::Duration::from_secs(u64::from(minutes) * 60);
        let now = std::time::Instant::now();
        // With each project, the other bases its tasks have (a request's branch, its New tasks from).
        let due: Vec<(PathBuf, Vec<String>)> = self
            .projects
            .iter()
            .filter(|p| !crate::hosts::is_remote(&p.path))
            .filter(|p| self.fetched.get(&p.path).is_none_or(|at| now.duration_since(*at) >= every))
            .map(|p| {
                let mut bases: Vec<String> = p.tasks.iter().filter(|t| !t.main).filter_map(|t| base_hint(t.live.pr.as_ref(), &p.values().base)).collect();
                bases.sort();
                bases.dedup();
                (p.path.clone(), bases)
            })
            .collect();
        if due.is_empty() {
            return;
        }
        for (path, _) in &due {
            self.fetched.insert(path.clone(), now);
        }
        cx.background_spawn(crate::procs::on_thread(move || {
            for (repo, bases) in due {
                if let Err(e) = git::fetch_base(&repo) {
                    if std::env::var_os("IDEAE_DEBUG").is_some() {
                        eprintln!("fetch {}: {e}", repo.display());
                    }
                }
                git::fetch_task_bases(&repo, &bases);
            }
        }))
        .detach();
    }

    /// Adds a repository (by any path inside it) and returns its index.
    /// Not the chats' folder: it is no project (chats.rs).
    pub fn add_project(&mut self, path: &Path) -> Option<usize> {
        Some(self.add_project_root(project_root(path).filter(|root| !chats::holds(root))?))
    }

    pub(super) fn add_project_root(&mut self, root: PathBuf) -> usize {
        if let Some(ix) = self.project_at(&root) {
            return ix;
        }
        // A project added while a space is in the window is one of that space.
        let mut project = Project::new(root);
        project.space = self.space.clone();
        self.projects.push(project);
        self.projects.len() - 1
    }

    pub fn add_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = match picked.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) => return,
                // No folder picker (no desktop portal): say how else to add one.
                _ => {
                    let _ = this.update_in(cx, |_, window, cx| {
                        let told = "The folder picker is not available here. Start ideae with the repository instead: ideae /path/to/repo";
                        window.push_notification(Notification::error(told).title("Add project"), cx);
                    });
                    return;
                }
            };
            let picked_any = !paths.is_empty();
            // The chats' folder is not one to add: a chat goes into a project from its line over the tabs.
            let (roots, of_chats) = cx
                .background_spawn(async move {
                    let (of_chats, rest): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|path| chats::holds(path));
                    (rest.iter().filter_map(|path| project_root(path)).filter(|root| !chats::holds(root)).inspect(|root| { git::adopt(root); }).collect::<Vec<_>>(), !of_chats.is_empty())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if of_chats {
                    window.push_notification(Notification::info("That is ideae's own folder of chats, not a project: a chat goes on in a project from To a project… over its tabs.").title("Add project"), cx);
                } else if picked_any && roots.is_empty() {
                    window.push_notification(Notification::error("Not in a git repository: a project is a git repository's folder.").title("Add project"), cx);
                }
                for root in roots {
                    this.add_project_root(root);
                }
                this.sync_worktrees(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn remove_project(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get(ix) else { return };
        let running: Vec<PathBuf> = p.tasks.iter().filter(|t| t.live.view.is_some()).map(|t| t.path.clone()).collect();
        let name = p.name.clone();
        let path = p.path.clone();
        let this = cx.weak_entity();
        let told = if crate::hosts::is_remote(&path) {
            "It stays on its machine, with its tasks, for its own window and others; running tasks here are stopped. Shown again from its machine's row below the projects."
        } else {
            "Its files and worktrees stay on disk; running tasks are stopped."
        };
        crate::dialogs::confirm(window, cx, this, crate::dialogs::Ask::new(format!("Remove {name} from the list?"), "Remove", crate::dialogs::Danger::No).told(told), move |this, window, cx| {
            for task in &running {
                this.stop(task, window, cx);
            }
            this.projects.retain(|p| p.path != path);
            this.forget_links_to(&path, cx);
            // Another machine's stays there, with its deferred tasks: shown no more here, offered again.
            if let Some((host, _)) = crate::hosts::split(&path) {
                #[cfg(unix)]
                this.find_more_elsewhere(&host);
                let _ = host;
            } else {
                // Its deferred tasks no longer come back: archives like the others.
                let (root, project) = (this.archive_dir.clone(), path.clone());
                cx.background_spawn(async move { crate::archive::undefer_project(&root, &project) }).detach();
            }
            cx.notify();
        });
    }

    /// Brings the task list in line with `git worktree list`: worktrees made
    /// outside the app appear, removed ones go.
    pub fn sync_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A remote project's worktrees are listed on its host, once it is connected.
        let repos: Vec<(PathBuf, std::collections::BTreeMap<PathBuf, PathBuf>)> = self
            .projects
            .iter()
            .filter(|p| !crate::hosts::is_remote(&p.path) || crate::hostfs::reachable(&p.path))
            .map(|p| (p.path.clone(), p.made_by_agents.clone()))
            .collect();
        // The branch each task owns, and since when.
        let owned: std::collections::HashMap<PathBuf, (String, u64)> =
            self.projects.iter().flat_map(|p| &p.tasks).filter(|t| t.owns_branch()).map(|t| (t.path.clone(), (t.branch.clone(), t.created))).collect();
        cx.spawn_in(window, async move |this, cx| {
            let lists = cx
                .background_spawn(async move {
                    repos
                        .into_iter()
                        .map(|(r, made)| {
                            let worktrees = git::worktrees(&r);
                            // Where each task's worktree is, and whether a branch it is on is its own work renamed.
                            let heads: std::collections::HashMap<PathBuf, (git::Head, bool)> = worktrees
                                .iter()
                                .skip(1)
                                .filter_map(|w| {
                                    let (own, since) = owned.get(&w.path)?;
                                    let head = git::head_of(&w.path, &w.branch);
                                    let grew = head.doing.is_none() && !head.branch.is_empty() && git::grew_from(&w.path, own, &head.branch, *since);
                                    Some((w.path.clone(), (head, grew)))
                                })
                                .collect();
                            let all: Vec<PathBuf> = worktrees.iter().map(|w| w.path.clone()).collect();
                            // An agent's worktrees, with what they hold beyond the branch they came from.
                            let sides: std::collections::HashMap<PathBuf, side::Side> = worktrees
                                .iter()
                                .skip(1)
                                .filter(|w| !w.in_use())
                                .filter_map(|w| {
                                    // Whose it is, as its agent's hook told, before what its place says.
                                    let parent = made
                                        .get(&w.path)
                                        .map(|task| all.contains(task).then(|| task.clone()))
                                        .or_else(|| side::made_by_agent(&w.path, &all))?;
                                    let from = parent.as_ref().unwrap_or(&all[0]);
                                    let base = worktrees.iter().find(|o| &o.path == from).map(|o| o.branch.clone()).unwrap_or_default();
                                    let (ahead, dirty) = git::work_beyond_kept(&w.path, &base);
                                    // Claude Code's notes of it are on its machine.
                                    let child = if crate::hosts::is_remote(&w.path) { None } else { side::subagent(&w.path, from) };
                                    let about = child.as_ref().and_then(|c| c.about.clone());
                                    Some((w.path.clone(), side::Side { parent, ahead, dirty, about, child }))
                                })
                                .collect();
                            // Removed since: forgotten. One not made yet (its hook comes
                            // before the command runs) is not on disk either way.
                            let gone: Vec<PathBuf> = made.keys().filter(|path| !all.contains(path) && crate::hostfs::stat(path).is_err()).cloned().collect();
                            (worktrees, sides, r, gone, heads)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let restoring = this.restoring.clone();
                for (worktrees, mut sides, repo, gone, mut heads) in lists {
                    let Some(p) = this.projects.iter_mut().find(|p| p.path == repo) else { continue };
                    for path in gone {
                        p.made_by_agents.remove(&path);
                    }
                    // Not readable now (unmounted, git missing): leave it be.
                    if worktrees.first().is_none_or(|w| w.path != repo) {
                        continue;
                    }
                    // Not a repository, or git cannot read it now: its tasks stay.
                    if worktrees[0].branch == git::NO_GIT {
                        match p.tasks.iter_mut().find(|t| t.main) {
                            Some(main) => main.branch.clear(),
                            None => p.tasks.insert(0, TaskEntry { rec: crate::state::TaskRecord { path: p.path.clone(), main: true, ..Default::default() }, ..Default::default() }),
                        }
                        continue;
                    }
                    // Worktrees locked by a live process (Claude Code subagents)
                    // are that process's for now: not tasks.
                    let worktrees: Vec<_> = worktrees.into_iter().enumerate().filter(|(i, w)| *i == 0 || !w.in_use()).map(|(_, w)| w).collect();
                    for wt in worktrees.iter().skip(1) {
                        // One the user made a task of keeps being theirs.
                        let side = sides.remove(&wt.path);
                        match p.tasks.iter_mut().find(|t| t.path == wt.path) {
                            Some(t) => {
                                let was = t.branch.clone();
                                match heads.remove(&wt.path).filter(|_| t.owns_branch()) {
                                    Some((head, grew)) => {
                                        if grew {
                                            t.branch = head.branch.clone();
                                        }
                                        t.live.head = head.off(&t.branch).is_some().then_some(head);
                                    }
                                    None => {
                                        t.branch = wt.branch.clone();
                                        t.live.head = None;
                                    }
                                }
                                // Renamed: how far its review was read goes with the name.
                                if !was.is_empty() && !t.branch.is_empty() && was != t.branch {
                                    let (path, new) = (t.path.clone(), t.branch.clone());
                                    cx.background_spawn(async move { git::rename_review_mark(&path, &was, &new) }).detach();
                                }
                                if let Some(view) = t.live.view.clone() {
                                    let (own, off) = (t.branch.clone(), t.live.head.as_ref().and_then(|h| h.off(&t.branch)));
                                    view.update(cx, |v, cx| v.set_own_branch(own, off, cx));
                                }
                                t.live.locked = wt.locked.clone();
                                t.live.side = side.filter(|_| t.title.is_empty() && t.group.is_empty() && t.prompt.is_empty());
                            }
                            None => p.tasks.push(TaskEntry {
                                rec: crate::state::TaskRecord {
                                    path: wt.path.clone(),
                                    branch: wt.branch.clone(),
                                    title: String::new(),
                                    main: false,
                                    starred: false,
                                    last_active: 0,
                                    port_slot: 0,
                                    ..Default::default()
                                },
                                session: TaskSession::default(),
                                live: TaskLive { locked: wt.locked.clone(), side, ..Default::default() },
                                ..Default::default()
                            }),
                        }
                    }
                    // Every project has its main thread, paused until opened.
                    if !p.tasks.iter().any(|t| t.main) {
                        p.tasks.insert(0, TaskEntry { rec: crate::state::TaskRecord { path: p.path.clone(), main: true, ..Default::default() }, ..Default::default() });
                    }
                    if let Some(main) = p.tasks.iter_mut().find(|t| t.main) {
                        main.branch = worktrees[0].branch.clone();
                    }
                    // One of the last run not loaded yet is as good as loaded:
                    // dropped here, its terminals would be ended as nobody's.
                    p.tasks.retain(|t| {
                        t.main || t.live.busy.is_some() || t.live.view.is_some() || restoring.contains(&t.path) || worktrees.iter().any(|w| w.path == t.path)
                    });
                }
                this.dissolve_lonely_groups();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn move_project(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from == to || from >= self.projects.len() || to > self.projects.len() {
            return;
        }
        let p = self.projects.remove(from);
        let to = if to > from { to - 1 } else { to };
        self.projects.insert(to.min(self.projects.len()), p);
        cx.notify();
    }

    /// Moves a task within its project to just before `to` (or the end).
    pub fn move_task(&mut self, path: &Path, project: usize, to: Option<usize>, cx: &mut Context<Self>) {
        let Some((pi, from)) = self.find(path) else { return };
        if pi != project {
            return;
        }
        let tasks = &mut self.projects[pi].tasks;
        let task = tasks.remove(from);
        let to = to.map_or(tasks.len(), |to| if to > from { to - 1 } else { to }).min(tasks.len());
        tasks.insert(to, task);
        cx.notify();
    }
}
