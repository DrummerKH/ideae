//! What another window changed in this machine's store, taken into this
//! one's model (crate::machine): a task renamed or starred there, one made
//! or archived there, a project added there. Only what changed is taken,
//! field by field: what this window changed meanwhile and has not yet
//! brought to the store stays its own.
//!
//! An open task's work (review notes, viewed files, bookmarks) is given to
//! its view.

use super::*;
use ideae_core::store::Machine;

impl Workspace {
    /// Takes in what other windows change in the store, as they do.
    pub(super) fn follow_store(window: &mut Window, cx: &mut Context<Self>) {
        let Some(changed) = crate::machine::changes_elsewhere() else { return };
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(first) = changed.recv().await {
                // A burst of changes is fetched once a store.
                let mut stores = std::collections::BTreeSet::from([first]);
                while let Ok(more) = changed.try_recv() {
                    stores.insert(more);
                }
                for store in stores {
                    // One fetched before this window's own sync went in is fetched again.
                    for _ in 0..5 {
                        let again = match &store {
                            None => {
                                let Some(machine) = cx.background_spawn(async { crate::machine::fetch() }).await else { break };
                                this.update_in(cx, |this, window, cx| this.take_in_store(machine, window, cx))
                            }
                            #[cfg(unix)]
                            Some(host) => {
                                let asked = host.clone();
                                let Some(machine) = cx.background_spawn(async move { crate::machine::fetch_remote(&asked) }).await else { break };
                                let host = host.clone();
                                this.update_in(cx, |this, window, cx| this.take_in_host(&host, machine, false, window, cx))
                            }
                            #[cfg(not(unix))]
                            Some(_) => break,
                        };
                        match again {
                            Ok(true) => continue,
                            Ok(false) => break,
                            Err(_) => return,
                        }
                    }
                }
            }
        })
        .detach();
    }

    /// Whether what was fetched is older than what this window brought since: fetch again.
    pub(super) fn take_in_store(&mut self, machine: Machine, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match crate::machine::take_in(machine.clone()) {
            crate::machine::Fetched::Changes(changes) => self.take_in_changes(changes, machine, window, cx),
            crate::machine::Fetched::Stale => true,
            crate::machine::Fetched::Nothing => false,
        }
    }

    /// Another machine's store, fetched: what of it the projects of `host`
    /// this window shows have not yet. `first`: just connected, from what
    /// the window has of them (no more than their tabs).
    #[cfg(unix)]
    pub(super) fn take_in_host(&mut self, host: &str, machine: Machine, first: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let shown: Vec<PathBuf> = self.projects.iter().filter(|p| crate::hosts::split(&p.path).is_some_and(|(h, _)| h == host)).map(|p| p.path.clone()).collect();
        let first = first.then(|| crate::machine::of_host(&self.snapshot(cx), host));
        let again = match crate::machine::take_in_host(host, machine.clone(), &shown, first) {
            crate::machine::Fetched::Changes(changes) => self.take_in_changes(changes, machine, window, cx),
            crate::machine::Fetched::Stale => true,
            crate::machine::Fetched::Nothing => false,
        };
        self.find_more_elsewhere(host);
        cx.notify();
        again
    }

    /// What `host`'s store has that this window does not show, for its row.
    #[cfg(unix)]
    pub(super) fn find_more_elsewhere(&mut self, host: &str) {
        let more: Vec<(PathBuf, String)> = crate::machine::projects_there(host)
            .into_iter()
            .filter(|p| !self.projects.iter().any(|known| known.path == p.path))
            .map(|p| {
                let name = p.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.path.display().to_string());
                (p.path, name)
            })
            .collect();
        if more.is_empty() {
            self.hosts.more_elsewhere.remove(host);
        } else {
            self.hosts.more_elsewhere.insert(host.to_string(), more);
        }
    }

    /// Projects of `host`'s this window did not show, shown now: as its store has them.
    #[cfg(unix)]
    pub fn show_elsewhere(&mut self, host: &str, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let there = Machine { projects: crate::machine::projects_there(host).into_iter().filter(|p| paths.contains(&p.path)).collect(), ..Default::default() };
        let mut saved = State::default();
        crate::machine::overlay(&mut saved, &there);
        for p in &saved.projects {
            if !self.projects.iter().any(|known| known.path == p.path) {
                let mut project = self.project_of_saved(p);
                // Shown in the space in the window, as a project added there is.
                project.space = self.space.clone();
                self.projects.push(project);
            }
        }
        self.find_more_elsewhere(host);
        self.resolve_projects(cx);
        // Their worktrees, as made there by anyone.
        self.sync_worktrees(window, cx);
        self.save_later(cx);
        cx.notify();
    }

    fn take_in_changes(&mut self, changes: ideae_core::store::sync::Changes, machine: Machine, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Everything as the store has it, in the saved form the model is made of.
        let mut from = State::default();
        crate::machine::overlay(&mut from, &machine);
        let saved_project = |path: &Path| from.projects.iter().find(|p| p.path == path);
        let saved_task = |path: &Path| from.projects.iter().flat_map(|p| &p.tasks).find(|t| t.path == path);

        // Projects removed elsewhere: out at once, their views ended; the task in view, if it was one of theirs, the next one of another.
        let was_active = self.active.clone();
        for path in &changes.projects_removed {
            if let Some(pi) = self.projects.iter().position(|p| &p.path == path) {
                let gone = self.projects.remove(pi);
                for view in gone.tasks.into_iter().filter_map(|t| t.live.view) {
                    view.update(cx, |t, cx| t.shut_down(cx));
                }
            }
        }
        if was_active.as_ref().is_some_and(|a| self.find(a).is_none()) {
            self.active = None;
            let next = self.projects.iter().flat_map(|p| &p.tasks).filter(|t| t.live.view.is_some()).max_by_key(|t| t.last_active).map(|t| t.path.clone());
            if let Some(next) = next {
                self.switch(&next, window, cx);
            }
        }
        for p in &changes.projects_added {
            if self.projects.iter().any(|known| known.path == p.path) {
                continue;
            }
            if let Some(saved) = saved_project(&p.path) {
                let project = self.project_of_saved(saved);
                self.projects.push(project);
            }
        }
        for (path, fields) in &changes.projects {
            let (Some(saved), Some(pi)) = (saved_project(path), self.projects.iter().position(|p| &p.path == path)) else { continue };
            let project = &mut self.projects[pi];
            for field in fields.keys() {
                match field.as_str() {
                    "check" => project.check = saved.check.clone(),
                    "check_auto" => project.check_auto = saved.check_auto,
                    "settings" => project.settings = saved.settings.clone(),
                    "trusted" => project.trusted = saved.trusted.clone(),
                    "hints_off" => project.hints_off = saved.hints_off.iter().cloned().collect(),
                    "made_by_agents" => project.made_by_agents = saved.made_by_agents.clone(),
                    "own" => crate::project_config::set_own(path, saved.own.clone()),
                    "verdicts" => {
                        for (group, verdict) in &saved.verdicts {
                            self.groups.judges.insert(group.clone(), verdict.clone());
                            self.groups.judged.insert(group.clone());
                        }
                    }
                    "stale_verdicts" => self.groups.stale_verdicts.extend(saved.stale_verdicts.iter().cloned()),
                    _ => {}
                }
            }
        }
        for path in &changes.tasks_removed {
            // One being made here is this window's yet.
            if self.entry(path).is_some_and(|t| t.live.busy.is_none()) {
                self.gone_elsewhere(path, window, cx);
            }
        }
        for (project, task) in &changes.tasks_added {
            let Some(pi) = self.projects.iter().position(|p| &p.path == project) else { continue };
            if self.find(&task.path).is_some() {
                continue;
            }
            if let Some(saved) = saved_task(&task.path) {
                self.projects[pi].tasks.push(TaskEntry::of_saved(saved));
            }
        }
        for (path, fields) in &changes.tasks {
            let Some((pi, ti)) = self.find(path) else { continue };
            // Its saved form as this window has it, the fields changed elsewhere set over it.
            let mine = self.task_state(&self.projects[pi].tasks[ti], cx);
            let Ok(serde_json::Value::Object(mut json)) = serde_json::to_value(&mine) else { continue };
            for (k, v) in fields {
                match (k.as_str(), v) {
                    // Its work, a part of its session.
                    ("work", work) => {
                        let session = json.entry("session").or_insert_with(|| serde_json::json!({}));
                        for part in ["review", "viewed", "bookmarks"] {
                            session[part] = work.get(part).cloned().unwrap_or(serde_json::json!(null));
                        }
                    }
                    ("check", serde_json::Value::Null) => {
                        self.groups.checks.remove(path);
                    }
                    ("check", run) => {
                        if let Ok(run) = serde_json::from_value(run.clone()) {
                            self.groups.checks.insert(path.clone(), run);
                        }
                    }
                    (_, serde_json::Value::Null) => {
                        json.remove(k);
                    }
                    (_, v) => {
                        json.insert(k.clone(), v.clone());
                    }
                }
            }
            // Nulls of the session's parts: their defaults.
            if let Some(serde_json::Value::Object(session)) = json.get_mut("session") {
                session.retain(|_, v| !v.is_null());
            }
            match serde_json::from_value::<state::TaskState>(serde_json::Value::Object(json)) {
                Ok(theirs) => {
                    // An open task's work is its view's.
                    if fields.contains_key("work") {
                        if let Some(view) = self.projects[pi].tasks[ti].live.view.clone() {
                            let s = &theirs.session;
                            let (review, viewed, bookmarks) = (s.review.clone(), s.viewed.clone(), s.bookmarks.clone());
                            view.update(cx, |t, cx| t.take_work(review, viewed, bookmarks, cx));
                        }
                    }
                    let was_review = self.projects[pi].tasks[ti].review;
                    self.projects[pi].tasks[ti].take_saved(&theirs);
                    // Marked a review there, or the mark taken off: its view's Push and Changes follow.
                    let t = &self.projects[pi].tasks[ti];
                    if t.review != was_review
                        && let Some(view) = t.live.view.clone()
                    {
                        let review = t.review;
                        view.update(cx, |v, cx| v.set_as_review(review, cx));
                    }
                }
                Err(e) => eprintln!("ideae: a task changed elsewhere not taken in: {e}"),
            }
        }
        for (project, order) in &changes.orders {
            let Some(p) = self.projects.iter_mut().find(|p| &p.path == project) else { continue };
            // Those it does not list (being made here) after.
            p.tasks.sort_by_key(|t| order.iter().position(|o| *o == t.path).unwrap_or(usize::MAX));
        }
        if changes.crew {
            self.crew.take_in(&machine.crew, &changes.crew_before);
            // Proposals answered or made in another window: over their agents' tabs here as they are now.
            let open: Vec<PathBuf> = self.projects.iter().flat_map(|p| &p.tasks).filter(|t| t.live.view.is_some()).map(|t| t.path.clone()).collect();
            for root in open {
                self.tell_proposals(&root, window, cx);
            }
        }
        if changes.settings || changes.profiles {
            let mut settings = state::settings();
            let mut fields = serde_json::Map::new();
            if let Some(machine) = machine.settings.as_object().filter(|_| changes.settings) {
                fields.extend(machine.clone());
            }
            if changes.profiles {
                fields.insert("agents".into(), serde_json::Value::Array(machine.profiles.clone()));
            }
            match settings.take_machine(&fields) {
                Ok(()) => {
                    let old = state::settings();
                    state::set_settings(settings.clone());
                    self.on_settings_changed(&old, &settings, false, cx);
                }
                Err(e) => eprintln!("ideae: the machine's settings changed elsewhere not taken in: {e}"),
            }
        }
        self.resolve_projects(cx);
        self.save_later(cx);
        cx.notify();
        false
    }

    /// A task archived or deleted in another window: out of this one, its
    /// view ended (its teardown ran there).
    fn gone_elsewhere(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        if let Some(view) = self.projects[pi].tasks[ti].live.view.take() {
            view.update(cx, |t, cx| t.shut_down(cx));
        }
        self.projects[pi].tasks.remove(ti);
        if self.active.as_deref() == Some(path) {
            self.active = None;
            let next = self.projects.iter().flat_map(|p| &p.tasks).filter(|t| t.live.view.is_some()).max_by_key(|t| t.last_active).map(|t| t.path.clone());
            if let Some(next) = next {
                self.switch(&next, window, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests;
