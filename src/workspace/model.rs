//! What the window knows of a project and of each of its tasks: kept in the state, and what only this run has.

use super::*;

#[derive(Default)]
pub struct TaskEntry {
    /// What is saved of it (`t.title` and the like through Deref).
    pub rec: state::TaskRecord,
    /// The tabs to open when the task starts again.
    pub(super) session: TaskSession,
    /// What this run has of it and nothing saves: kept whole when another
    /// window changes what is saved (`take_saved`).
    pub live: TaskLive,
}

impl std::ops::Deref for TaskEntry {
    type Target = state::TaskRecord;
    fn deref(&self) -> &state::TaskRecord {
        &self.rec
    }
}

impl std::ops::DerefMut for TaskEntry {
    fn deref_mut(&mut self) -> &mut state::TaskRecord {
        &mut self.rec
    }
}

#[derive(Default)]
pub struct TaskLive {
    /// Running: its terminals, agent and editors. Kept while it is out of
    /// view, so coming back finds everything as it was.
    pub view: Option<Entity<TaskView>>,
    /// A git operation on it is running (creating, deleting).
    pub busy: Option<SharedString>,
    /// Files given its agent with its first prompt, while its worktree is made (variants).
    pub attached: crate::attach::Attached,
    /// When it was last in view, this run; its language servers sleep after
    /// a while out of view.
    pub left_view: Option<std::time::Instant>,
    /// Its pull request, and when `gh` was last asked.
    pub pr: Option<crate::pr::Pr>,
    /// The commit of its request's branch its own branch was last fetched for, where its own check and the host
    /// disagreed: fetched once a commit, again where that failed.
    pub fetched_for: String,
    pub pr_checked: Option<std::time::Instant>,
    /// Locked worktree (`git worktree lock`) whose locker is gone.
    pub locked: Option<String>,
    /// Where its worktree is when not on its branch, which stays the task's
    /// (`branch`): read from git, not saved.
    pub head: Option<git::Head>,
    /// A worktree an agent made for itself (side.rs), not a task of the user's.
    pub side: Option<side::Side>,
    /// Subagents its agents started, while they matter (children.rs): not saved.
    pub children: Vec<children::ChildRow>,
    /// Its agents whose turn ended with subagents at work in the background.
    /// With what each said when its turn ended.
    pub waiting: Vec<(crate::task::Who, Option<String>)>,
    pub scanning_children: bool,
    /// Subagents put away (done before a prompt of yours): not listed again from their files.
    pub children_gone: std::collections::HashSet<String>,
    /// Subagents not heard of whose transcript ended their turn: not listed again from their files; a hook of theirs,
    /// resumed, brings them back.
    pub children_ended: std::collections::HashSet<String>,
    /// Its listed subagents' transcripts, read as far as they were, by id.
    pub child_readers: std::collections::HashMap<String, ideae_core::children::Reader>,
    /// ideae's update_plan called by a subagent (its hook came first): the
    /// calls' prints, not taken for the task's plan when they come.
    pub child_plans: Vec<(String, std::time::Instant)>,
    /// Being made, or its host connected: what its view shows meanwhile (pending.rs).
    pub pending: Option<pending::Pending>,
}

impl TaskLive {
    /// The fetch for that commit failed (offline, a host gone): the next look at its request tries again.
    pub(super) fn fetch_failed(&mut self, head: &str) {
        if self.fetched_for == head {
            self.fetched_for.clear();
        }
    }
}

impl TaskEntry {
    /// A task as it was saved (or as the store has it): not running.
    pub(super) fn of_saved(t: &state::TaskState) -> Self {
        let mut session = t.session.clone();
        if !t.open {
            session.pause_agent();
        }
        TaskEntry { rec: t.record.clone(), session, live: TaskLive::default() }
    }

    /// What a saved task (another window's, by way of the store) has of the
    /// machine's, over this one's; its tabs and what runs stay.
    pub(super) fn take_saved(&mut self, t: &state::TaskState) {
        self.rec = t.record.clone();
        self.session.review = t.session.review.clone();
        self.session.viewed = t.session.viewed.clone();
        self.session.bookmarks = t.session.bookmarks.clone();
    }

    /// In the state now: not one being made, restored or deleted, which the
    /// store keeps as it was (`kept_aside`), unless it is a variant's or
    /// being archived.
    pub(super) fn saved_now(&self) -> bool {
        self.live.busy.is_none() || self.live.view.is_some() || !self.group.is_empty() || self.live.busy.as_deref() == Some(archive_ui::ARCHIVING)
    }

    /// Its agent, terminals and servers stopped (Pause), or not started in
    /// this run: no view, nothing under way.
    pub fn paused(&self) -> bool {
        self.live.view.is_none() && self.live.busy.is_none()
    }

    /// Its tabs shown in the sidebar: the open task's own, else as saved.
    pub fn kept(&self, cx: &App) -> Vec<state::Kept> {
        match &self.live.view {
            Some(view) => view.read(cx).kept().to_vec(),
            None => self.session.kept.clone(),
        }
    }

    /// Its request as a link: added, or brought up to date.
    pub fn set_pr_link(&mut self, pr: &crate::pr::Pr) {
        let link = state::TaskLink { what: "pr".into(), key: format!("#{}", pr.number), url: pr.url.clone(), ..Default::default() };
        match self.links.iter_mut().find(|l| l.what == "pr") {
            Some(known) => *known = link,
            None => self.links.push(link),
        }
    }

    /// Its own ticket: the first.
    pub fn ticket(&self) -> Option<&state::TaskLink> {
        self.links.iter().find(|l| l.is_ticket())
    }
}

impl TaskEntry {
    /// Made by the app (or restored) on a branch of its own, which stays its
    /// whatever its worktree is put on; one made elsewhere follows its worktree.
    pub fn owns_branch(&self) -> bool {
        !self.main && self.created > 0 && !self.branch.is_empty() && !self.branch.starts_with('(')
    }

    /// The agent's latest session, to find its file by. Unknown, it is
    /// the latest in the folder, unless questions asked there made others.
    pub fn session_ref(&self) -> Option<crate::agents::SessionRef> {
        let session = self.sessions.last().filter(|s| s.id.is_some() || self.asked == 0)?;
        // Of the machine it runs on.
        let profile = crate::agents::profiles_for(&self.path).0.into_iter().find(|p| p.id == session.profile)?;
        Some(crate::agents::SessionRef { profile, id: session.id.clone() })
    }

    pub fn label(&self) -> String {
        match (&self.title, self.live.side.as_ref().and_then(|s| s.about.as_ref())) {
            (title, _) if !title.is_empty() => title.clone(),
            // A subagent's branch is named after its id: what it was asked says more.
            (_, Some(about)) => about.clone(),
            _ => self.branch.clone(),
        }
    }
}

pub struct Project {
    pub path: PathBuf,
    pub name: String,
    /// The space it is sorted into, by id; none, and it is in every one.
    pub space: Option<String>,
    pub collapsed: bool,
    pub tasks: Vec<TaskEntry>,
    /// The command last run in every variant of a task: tests, a benchmark;
    /// and whether it runs by itself when the variants have finished.
    pub check: String,
    pub check_auto: bool,
    /// Whether the commands of `.ideae.toml` may run, by their trust key;
    /// and the hints not to show again. The settings kept for yourself are
    /// in project_config, read from any thread.
    pub trusted: std::collections::BTreeMap<String, bool>,
    pub hints_off: std::collections::BTreeSet<String>,
    /// Its own layer of the settings, and its team's: the `.ideae.toml` of
    /// its main checkout, as last read (`team_read`, the text's hash).
    pub settings: crate::layers::Overrides,
    pub team: crate::layers::Overrides,
    pub team_read: Option<u64>,
    /// Whether its recent commits have tickets' keys in their subjects: a
    /// task's commit box then starts with its ticket's key. Read once a run.
    pub keys_in_history: Option<bool>,
    /// What applies, all layers put together: worked out when one changes
    /// (`Workspace::resolve_projects`), never while drawing.
    pub resolved: std::sync::Arc<crate::layers::Resolved>,
    /// `resolved` was worked out at least once: a project added since the
    /// last time is not, and has only the defaults until it is.
    pub resolved_once: bool,
    /// Branches of origin whose PR was merged, and when they were looked for.
    pub merged_branches: Vec<crate::merged_branches::MergedBranch>,
    pub merged_checked: Option<std::time::Instant>,
    /// Worktrees its tasks' agents made where nothing else tells it, and
    /// the task of each ([`side`]).
    pub made_by_agents: std::collections::BTreeMap<PathBuf, PathBuf>,
    /// The chats' own (chats.rs): not listed among projects, its tasks
    /// shown above them.
    pub chats: bool,
}

#[cfg(all(test, unix))]
impl Project {
    /// Its tasks but the main thread, which every project has.
    pub fn work(&self) -> Vec<&TaskEntry> {
        self.tasks.iter().filter(|t| !t.main).collect()
    }
}

impl Project {
    /// What applies to it of the layered settings.
    pub fn values(&self) -> &crate::layers::Values {
        &self.resolved.values
    }

    pub(super) fn new(path: PathBuf) -> Self {
        let name = match chats::is_root(&path) {
            true => "No project".to_string(),
            false => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string()),
        };
        Self {
            name,
            space: None,
            collapsed: false,
            tasks: Vec::new(),
            check: String::new(),
            check_auto: false,
            trusted: Default::default(),
            hints_off: Default::default(),
            settings: Default::default(),
            team: Default::default(),
            team_read: None,
            keys_in_history: None,
            resolved: Default::default(),
            resolved_once: false,
            merged_branches: Vec::new(),
            merged_checked: None,
            made_by_agents: Default::default(),
            chats: chats::is_root(&path),
            path,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_failed_fetch_is_tried_again() {
        let mut live = super::TaskLive { fetched_for: "b2".into(), ..Default::default() };
        live.fetch_failed("a1");
        assert_eq!(live.fetched_for, "b2", "an earlier commit's: the later one's fetch stands");
        live.fetch_failed("b2");
        assert_eq!(live.fetched_for, "", "tried again");
    }
}
