//! The window's state kept: written whole to state.json when it changed, its machine's part to the store; read
//! back at the start.

use super::*;

impl Workspace {
    /// A project as it was saved (or as the store has it), its judges'
    /// verdicts and its tasks' checks taken in.
    pub(super) fn project_of_saved(&mut self, p: &state::ProjectState) -> Project {
        let mut project = Project::new(p.path.clone());
        project.space = p.space_id.clone();
        project.collapsed = p.collapsed;
        project.check = p.check.clone();
        project.check_auto = p.check_auto;
        project.settings = p.settings.clone();
        project.trusted = p.trusted.clone();
        project.hints_off = p.hints_off.iter().cloned().collect();
        project.made_by_agents = p.made_by_agents.clone();
        crate::project_config::set_own(&p.path, p.own.clone());
        // What the judge said and how the checks went: paid for, kept.
        for (group, verdict) in &p.verdicts {
            self.groups.judges.insert(group.clone(), verdict.clone());
            self.groups.judged.insert(group.clone());
        }
        self.groups.stale_verdicts.extend(p.stale_verdicts.iter().cloned());
        for t in &p.tasks {
            if let Some(check) = &t.check {
                self.groups.checks.insert(t.path.clone(), check.clone());
            }
        }
        project.tasks = p.tasks.iter().map(TaskEntry::of_saved).collect();
        project
    }

    pub(super) fn restore(&mut self, saved: &State, window: &mut Window, cx: &mut Context<Self>) {
        for p in &saved.projects {
            let project = self.project_of_saved(p);
            self.projects.push(project);
        }
        self.tell_user_browsers();
        let open: Vec<PathBuf> = saved
            .projects
            .iter()
            .flat_map(|p| &p.tasks)
            // A remote task's path is on its host, not here.
            .filter(|t| t.open && (crate::hosts::is_remote(&t.path) || t.path.exists()))
            .map(|t| t.path.clone())
            .collect();
        // The one in view now; the rest after the window is up (`restoring`).
        self.restoring = open.into_iter().rev().collect();
        if let Some(active) = saved.active_task.as_ref().filter(|p| self.find(p).is_some()) {
            self.restoring.retain(|p| p != active);
            self.switch(active, window, cx);
        }
    }

    /// A task as it is saved: what it has, its tabs from its view when it runs.
    pub(super) fn task_state(&self, t: &TaskEntry, cx: &App) -> TaskState {
        TaskState {
            record: t.rec.clone(),
            open: t.live.view.is_some() || self.restoring.contains(&t.path),
            session: match &t.live.view {
                Some(view) => view.read(cx).session(cx),
                None => t.session.clone(),
            },
            check: self.groups.checks.get(&t.path).filter(|run| run.is_over()).cloned(),
        }
    }

    pub(super) fn snapshot(&self, cx: &App) -> State {
        State {
            appearance: Some(self.appearance.label().to_lowercase()),
            sidebar_width: Some(f32::from(self.sidebar.sidebar_width)),
            sidebar_rail: self.sidebar.sidebar_rail,
            rail_width: Some(f32::from(self.sidebar.rail_width)),
            side_panel_width: cx.try_global::<SidePanelWidth>().map(|w| f32::from(w.0)),
            side_lower: cx.try_global::<crate::task::SideLayout>().map(|layout| layout.below),
            side_tabs_above: cx.try_global::<crate::task::SideLayout>().is_some_and(|layout| !layout.tabs_below()),
            side_split: cx.try_global::<crate::task::SideLayout>().and_then(|layout| layout.split).map(f32::from),
            told_unlisted: self.told_unlisted,
            active_collapsed: self.sidebar.active_collapsed,
            starred_collapsed: self.sidebar.starred_collapsed,
            tickets_shown: self.tickets.shown,
            // Lists gone are not kept folded.
            tickets_folded: {
                let mut folds = self.tickets.folds.clone();
                let lists = self.ticket_lists();
                folds.lists.retain(|name| lists.iter().any(|l| &l.name == name));
                folds
            },
            presenting: self.presenting.as_ref().map(|p| state::PresentingState { kept: p.kept.iter().cloned().collect(), since: p.since }),
            spaces: self.spaces.clone(),
            space: self.space_name(self.space.as_deref()),
            space_id: self.space.clone(),
            power_saving: crate::lsp::POWER_SAVING.load(std::sync::atomic::Ordering::Relaxed),
            window: self.window_place.clone(),
            settings: state::settings(),
            active_task: self.active.clone(),
            zoom: crate::zoom::current(cx),
            crew: self.crew.records(),
            learn_counts: crate::learn::counts(),
            // Set as it is written (crate::machine::sync).
            machine_rev: 0,
            projects: self
                .projects
                .iter()
                .map(|p| {
                let old = crate::layers::OldFields::from_overrides(&p.settings);
                ProjectState {
                    path: p.path.clone(),
                    space: self.space_name(p.space.as_deref()),
                    space_id: p.space.clone(),
                    settings: p.settings.clone(),
                    collapsed: p.collapsed,
                    check: p.check.clone(),
                    check_auto: p.check_auto,
                    base: old.base,
                    worktrees: old.worktrees,
                    lsp_off: old.lsp_off,
                    pr_off: old.pr_off,
                    check_to_agent: old.check_to_agent,
                    own: crate::project_config::own(&p.path),
                    trusted: p.trusted.clone(),
                    hints_off: p.hints_off.iter().cloned().collect(),
                    agent: old.agent,
                    made_by_agents: p.made_by_agents.clone(),
                    verdicts: self
                        .groups.judges
                        .iter()
                        .filter(|(group, run)| run.is_over() && p.tasks.iter().any(|t| &t.group == *group))
                        .map(|(group, run)| (group.clone(), run.clone()))
                        .collect(),
                    // Sorted: a set lists itself in each process's order, which would look like a change to another window.
                    stale_verdicts: {
                        let mut stale: Vec<String> = self.groups.stale_verdicts.iter().filter(|group| p.tasks.iter().any(|t| &t.group == *group)).cloned().collect();
                        stale.sort();
                        stale
                    },
                    tasks: p
                        .tasks
                        .iter()
                        // One being archived is kept till it is: the app may quit before.
                        .filter(|t| t.saved_now())
                        .map(|t| self.task_state(t, cx))
                        .collect(),
                }
                })
                .collect(),
        }
    }

    /// Tasks the snapshot leaves out as they are busy (a remote one connecting,
    /// one being made): not gone, so the store keeps them as they were.
    fn kept_aside(&self) -> Vec<PathBuf> {
        self.projects.iter().flat_map(|p| &p.tasks).filter(|t| !t.saved_now()).map(|t| t.path.clone()).collect()
    }

    fn snapshot_for_store(&self, cx: &App) -> (State, u64, Vec<PathBuf>) {
        (self.snapshot(cx), crate::machine::taken_in(self.store), self.kept_aside())
    }

    /// On disk when it returns: before the window or the app goes.
    pub fn save(&mut self, cx: &App) {
        let snapshot = self.snapshot_for_store(cx);
        self.saves.save_seq += 1;
        write_state(&self.saves.last_saved, self.saves.save_seq, snapshot);
        crate::secrets::flush();
    }

    /// The now-and-then save: what it takes from the UI thread is the copy
    /// of the state; turning it into text and writing it happen off it.
    pub(crate) fn save_later(&mut self, cx: &mut Context<Self>) {
        // A task added or renamed: the load readout names it so at once; one come, gone or moved, the title bar's sums.
        if self.tell_what_is_hidden() {
            cx.notify();
        }
        let snapshot = self.snapshot_for_store(cx);
        self.saves.save_seq += 1;
        let (seq, last) = (self.saves.save_seq, self.saves.last_saved.clone());
        cx.background_spawn(async move { write_state(&last, seq, snapshot) }).detach();
    }
}

/// What was last saved: its turn, the text written, and what it was made
/// of before the store was asked, the same unless the model changed.
#[derive(Default)]
pub(crate) struct LastSaved {
    seq: u64,
    json: String,
    made_of: String,
}

/// Writes the state when it is not what was written last, saves in the
/// order they were asked for.
/// The store first (crate::machine), then state.json with its rev.
/// `snapshot`: the state, and where the model was when it was taken (crate::machine::taken_in).
fn write_state(last: &std::sync::Mutex<LastSaved>, seq: u64, (mut snapshot, taken_in, aside): (State, u64, Vec<PathBuf>)) {
    let mut last = last.lock().unwrap();
    if seq < last.seq {
        return;
    }
    last.seq = seq;
    // Saved every few seconds whatever happened: nothing changed, neither the
    // daemon is asked nor the file written.
    let made_of = format!("{taken_in} {aside:?} {}", serde_json::to_string(&snapshot).unwrap_or_default());
    // Another machine's store that an earlier save did not reach is brought now.
    if crate::machine::remote_owed() {
        last.made_of.clear();
    }
    if made_of == last.made_of {
        return;
    }
    let brought = crate::machine::sync(&mut snapshot, taken_in, &aside);
    let json = serde_json::to_string_pretty(&snapshot).unwrap_or_default();
    if json != last.json {
        match state::save(&json) {
            Ok(()) => last.json = json,
            Err(e) => {
                eprintln!("saving state: {e}");
                last.made_of.clear();
                return;
            }
        }
    }
    last.made_of = if brought { made_of } else { String::new() };
}

/// The state as last written, and the number of the save that wrote it:
/// a write that comes after a later one is dropped.
#[derive(Default)]
pub(super) struct Saves {
    pub(super) last_saved: std::sync::Arc<std::sync::Mutex<LastSaved>>,
    pub(super) save_seq: u64,
}
