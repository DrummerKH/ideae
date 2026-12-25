//! What survives a restart: projects, their tasks and each task's tabs, kept
//! in `~/.local/share/ideae/state.json` (`%LOCALAPPDATA%\ideae` on Windows).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
pub struct State {
    pub appearance: Option<String>,
    pub sidebar_width: Option<f32>,
    /// The sidebar is a narrow rail that opens under the pointer.
    pub sidebar_rail: bool,
    /// The rail's width, as it was dragged.
    pub rail_width: Option<f32>,
    pub side_panel_width: Option<f32>,
    /// The side panels of the lower half (a bit each; not set, Structure
    /// and Run), and how high it is.
    pub side_lower: Option<u8>,
    /// The Tabs panel is of the upper half: apart from `side_lower`, which
    /// builds of before it wrote without it.
    pub side_tabs_above: bool,
    pub side_split: Option<f32>,
    /// Told once that the app is not listed with the applications.
    pub told_unlisted: bool,
    pub active_collapsed: bool,
    pub starred_collapsed: bool,
    /// The sidebar showed Tickets in place of the projects.
    pub tickets_shown: bool,
    /// What you folded of Tickets.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tickets_folded: TicketFolds,
    /// A presentation that was on: it is on again after a restart, or the
    /// restart would show everything.
    pub presenting: Option<PresentingState>,
    /// The spaces projects are sorted into, and the one in the window;
    /// none for all of them.
    pub spaces: Vec<Space>,
    /// By its name, as older versions read it; and by its id, which a
    /// rename does not change.
    pub space: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    pub power_saving: bool,
    pub window: Option<WindowPlace>,
    /// What was chosen of them alone (`Settings::written`).
    #[serde(with = "chosen_only")]
    pub settings: Settings,
    pub active_task: Option<PathBuf>,
    /// Text size per kind of view.
    pub zoom: Zoom,
    pub projects: Vec<ProjectState>,
    /// Agents tasks' agents started, by the ids they were given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crew: Vec<CrewRecord>,
    /// How many times each shortcut was done without its keys (learn.rs).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub learn_counts: std::collections::BTreeMap<String, u32>,
    /// The machine's store's rev this was written at (crate::machine): a
    /// state.json without it was written by an older build since.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub machine_rev: u64,
}

/// A list of the sidebar's Tickets: the tickets a query of yours finds in
/// a tracker. Yours alone (Global's layer), never a team's file.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct TicketList {
    pub name: String,
    /// The integration asked, by its id: of any layer (Settings, a space,
    /// a project's own or its team's file).
    pub integration: String,
    /// In the tracker's language: Jira's JQL.
    pub query: String,
    /// A saved filter of the tracker's it follows instead, by its id (Jira's filter): its query read from it each
    /// time, so a change to it there is a change here.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub filter: String,
}

/// A ticket starred in Tickets: above your lists, each with all its sessions, till it is unstarred.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct StarredTicket {
    /// In capitals: `DEV-123`.
    pub key: String,
    /// The integration it was read with when starred, by its id; none when it was not read yet.
    pub integration: String,
}

/// What a list asks (`TicketList::asks`), of its query and saved filter: `filter <id>`, else the query on one line.
pub fn list_asks(query: &str, filter: &str) -> String {
    if filter.is_empty() { query.split_whitespace().collect::<Vec<_>>().join(" ") } else { format!("filter {filter}") }
}

/// What is folded of Tickets: lists by their names, Starred, With active sessions.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct TicketFolds {
    pub lists: std::collections::BTreeSet<String>,
    pub starred: bool,
    pub working: bool,
}

impl TicketFolds {
    pub(crate) fn is_folded(&self, fold: &crate::workspace::tickets_view::TicketFold) -> bool {
        use crate::workspace::tickets_view::TicketFold;
        match fold {
            TicketFold::List(name) => self.lists.contains(name),
            TicketFold::Starred => self.starred,
            TicketFold::Working => self.working,
        }
    }
}

impl TicketList {
    /// The list a Jira brings: your open tickets.
    pub fn default_for(integration: &str) -> Self {
        Self {
            name: "Assigned to me".into(),
            integration: integration.into(),
            query: "assignee = currentUser()\nAND resolution = Unresolved\nAND statusCategory != Done\nORDER BY Rank ASC".into(),
            filter: String::new(),
        }
    }

    /// What it asks its tracker, the same for two lists that find the same: its filter, else its query on one line.
    pub fn asks(&self) -> String {
        list_asks(&self.query, &self.filter)
    }

    /// The list a Jira brings, once: first among yours, unless one of yours asks the same; a list like
    /// them from then on. Whether it was due.
    pub fn seed(settings: &mut Settings, jira: Option<&str>) -> bool {
        let Some(jira) = jira.filter(|_| settings.default_ticket_list) else { return false };
        let list = Self::default_for(jira);
        if !settings.ticket_lists.iter().any(|l| l.integration == list.integration && l.asks() == list.asks()) {
            settings.ticket_lists.insert(0, list);
        }
        settings.default_ticket_list = false;
        true
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct PresentingState {
    pub kept: Vec<PathBuf>,
    pub since: u64,
}

impl State {
    /// Spaces get ids, and projects and the space in the window are found
    /// by them, else by name (a state of before ids, or one an older
    /// version wrote, which keeps names alone); a project's old fields
    /// changed by an older version go into its layer.
    pub fn normalize_layers(&mut self) {
        for at in 0..self.spaces.len() {
            let taken: Vec<String> = self.spaces.iter().map(|s| s.id.clone()).collect();
            if self.spaces[at].id.is_empty() || taken[..at].contains(&self.spaces[at].id) {
                let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
                self.spaces[at].id = crate::layers::new_space_id(&taken);
            }
        }
        let spaces = &self.spaces;
        let find = |id: &Option<String>, name: &Option<String>| -> Option<String> {
            id.as_ref()
                .and_then(|id| spaces.iter().find(|s| &s.id == id && name.as_ref().is_none_or(|n| n == &s.name)))
                .or_else(|| name.as_ref().and_then(|name| spaces.iter().find(|s| &s.name == name)))
                .map(|s| s.id.clone())
        };
        self.space_id = find(&self.space_id, &self.space);
        for p in &mut self.projects {
            p.space_id = find(&p.space_id, &p.space);
            let old = crate::layers::OldFields { agent: p.agent.clone(), base: p.base.clone(), worktrees: p.worktrees.clone(), lsp_off: p.lsp_off, pr_off: p.pr_off, check_to_agent: p.check_to_agent };
            old.reconcile(&mut p.settings);
        }
    }

    /// Whether a task is one to tell of, as the window was left: of the
    /// space that was in it, and not left out of a presentation.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub fn tells_of(&self, task: &std::path::Path) -> bool {
        let project = self.projects.iter().find(|p| p.tasks.iter().any(|t| t.path == task));
        let in_space = match (&self.space_id, project.and_then(|p| p.space_id.as_ref())) {
            (Some(shown), Some(its)) => shown == its,
            _ => true,
        };
        let presented = self.presenting.as_ref().is_none_or(|p| p.kept.iter().any(|kept| kept == task));
        in_space && presented
    }
}

/// A diff's tint of changed lines, in percent: the least, the usual, the most.
pub const DIFF_FILL: (u32, u32, u32) = (0, 12, 40);

/// The unchanged lines an arrow of a diff's gap shows: the least, the usual, the most.
pub const DIFF_EXPAND: (u32, u32, u32) = (1, 20, 100);

/// A struct and its Default from one list: each field with its default beside it.
macro_rules! with_defaults {
    ($(#[$meta:meta])* $vis:vis struct $name:ident { $($(#[$fmeta:meta])* $fvis:vis $field:ident: $ty:ty = $default:expr),* $(,)? }) => {
        $(#[$meta])* $vis struct $name { $($(#[$fmeta])* $fvis $field: $ty),* }

        impl Default for $name {
            fn default() -> Self {
                Self { $($field: $default),* }
            }
        }
    };
}

with_defaults! {
    /// What the user set in Settings (Ctrl+,).
    #[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
    #[serde(default)]
    pub struct Settings {
        /// The default agent's command, as older versions read it: kept in step
        /// with `agents`, of which it is the first when a state has none.
        pub agent: String = "claude".into(),
        /// Trackers and code hosts for every project (crate::integrations),
        /// the Global layer of the list a space and a project add to.
        #[serde(default)]
        pub integrations: Vec<crate::layers::Entry> = Vec::new(),
        /// Snippets of prompts for every project: the Global layer of `[prompts]`.
        #[serde(default)]
        pub prompts: Vec<crate::layers::Snippet> = Vec::new(),
        /// Tickets off: no marks, questions, variables or tools of tickets,
        /// and the integrations of a team's file stay silent.
        #[serde(default = "yes")]
        pub tickets: bool = true,
        /// The sidebar's Tickets: lists of tickets your queries find, in their order.
        #[serde(default)]
        pub ticket_lists: Vec<TicketList> = Vec::new(),
        /// The list a Jira brings (`TicketList::default_for`) still to come: put among yours once a Jira is set up.
        #[serde(default = "yes")]
        pub default_ticket_list: bool = true,
        /// Tickets starred, the latest first: Tickets' Starred, above your lists.
        #[serde(default)]
        pub starred_tickets: Vec<StarredTicket> = Vec::new(),
        /// Tickets' With active sessions, under Starred: the tickets of a session at work (Tickets' ⋯).
        #[serde(default)]
        pub tickets_working: bool = false,
        /// Tickets in the sidebar beside Sessions. Off: Sessions alone, the lists not read, a task's ticket mark
        /// opening its page; the lists and stars kept. The rest of tickets is `tickets`'.
        #[serde(default = "yes")]
        pub tickets_view: bool = true,
        /// Global's layer of how a ticket's task names its branch, its request's
        /// title, and what the request says of its tickets (crate::layers).
        #[serde(default)]
        pub branch_template: String = String::new(),
        #[serde(default)]
        pub pr_title: String = String::new(),
        #[serde(default)]
        pub pr_closes: String = String::new(),
        /// Hosts of dev stands a new task's browser is signed in to besides
        /// those found (browser/seed.rs): Global's layer of `stand_hosts`.
        #[serde(default)]
        pub stand_hosts: String = String::new(),
        /// Global's layer of `links_open_in`: system, tab; empty for the default.
        #[serde(default)]
        pub links_open_in: String = String::new(),
        /// Global's layer of `review`: how Review… has the agent review, a
        /// method in words or a skill of the agent's (`skill:<name>`); empty
        /// for ideae's.
        #[serde(default)]
        pub review_method: String = String::new(),
        /// Globs of files that are tests' besides those told by themselves:
        /// Global's layer of `tests`.
        #[serde(default)]
        pub test_files: Vec<String> = Vec::new(),
        /// Globs of files that are translations' besides those told by
        /// themselves: Global's layer of `translations`.
        #[serde(default)]
        pub translation_files: Vec<String> = Vec::new(),
        /// Sites a task's links always open in the system's browser, whatever
        /// `links_open_in` says: ones the user's own browser cannot sign in to.
        #[serde(default)]
        pub system_hosts: Vec<String> = Vec::new(),
        /// The agents to choose from (agents/mod.rs); none, and tasks get a
        /// plain shell. `--agent` and `--no-agent` on the command line win.
        #[serde(default)]
        pub agents: Vec<crate::agents::Profile> = vec![crate::agents::Profile::claude_code()],
        /// The one new tasks run, by its id.
        #[serde(default)]
        pub default_agent: String = crate::agents::DEFAULT_ID.into(),
        /// The one asked one-shot questions (commit messages, the variants'
        /// judge); empty for the default.
        #[serde(default)]
        pub quick_agent: String = String::new(),
        /// Language servers (program names) never started.
        pub lsp_off: Vec<String> = Vec::new(),
        /// Where tasks' worktrees go, a folder of each project's name in it;
        /// empty: beside each repository.
        pub worktrees_dir: String = String::new(),
        /// The hints said no more of, in every project ("check", "setup").
        pub hints_off: Vec<String> = Vec::new(),
        /// For a language with more than one server (`lsp::ALTERNATIVES`), the
        /// one it runs, by the language's key; none, the first.
        pub lsp_choice: std::collections::BTreeMap<String, String> = Default::default(),
        /// A licence key typed in Settings, on its way to the sealed store
        /// (`secrets`), never written here: empty to remove the one kept.
        #[serde(skip)]
        pub lsp_licence: Option<String> = None,
        /// Every task has its own language servers, not one for the project's
        /// tasks (`lsp_share`).
        pub lsp_separate: bool = false,
        /// The servers ideae installed are updated (`lsp_update`).
        pub lsp_update: bool = true,
        /// Only when the user says so, from the server's menu.
        pub lsp_update_ask: bool = false,
        /// Minutes a task out of view keeps its language servers.
        pub lsp_idle_minutes: u32 = 15,
        /// Minutes a chat agent with nothing to do keeps running in a task out
        /// of view; 0: no end.
        pub agent_idle_minutes: u32 = 30,
        /// A terminal agent too, when it can be resumed and nothing of its own
        /// runs on (`TaskView::put_agent_to_sleep`).
        pub sleep_terminal_agents: bool = false,
        /// A task's agent may ask other agents of its project and propose tasks
        /// (workspace/crew.rs): its MCP server lists those tools.
        pub agents_start_agents: bool = true,
        /// Minutes a question's agent with nothing to do keeps running out of
        /// sight, and days an open question nobody came back to stays open; 0:
        /// no end.
        pub question_sleep_minutes: u32 = 15,
        pub question_close_days: u32 = 3,
        /// Minutes a chat agent's question waits before it is declined; 0: it
        /// waits for you.
        pub agent_unanswered_minutes: u32 = 0,
        /// A chat on Auto asks its agent's model about a command the rules do
        /// not know, before you.
        #[serde(default = "yes")]
        pub judge_commands: bool = true,
        /// Minutes a question of a chat on Auto waits, while that model looks
        /// at commands, before it is declined with its reason; 0: as others do.
        #[serde(default = "auto_unanswered")]
        pub auto_unanswered_minutes: u32 = 3,
        /// What you always allow chat agents, by project ([`ideae_core::acp::policy::always_for`]).
        #[serde(default)]
        pub always_allowed: std::collections::BTreeMap<String, Vec<String>> = Default::default(),
        /// A chat shows every step of its agent's turns, not a line for them.
        #[serde(default)]
        pub chat_steps: bool = false,
        pub notifications: bool = true,
        /// A notification has the agent's words (its answer, its question);
        /// off, only "Finished" or "Needs your answer".
        pub notify_said: bool = true,
        /// A prompt you sent that you wrote in three other tasks of the
        /// project, on two days: offered to keep as a rule.
        pub offer_rules: bool = true,
        /// The window's corner its notices show in: top-left, top-right,
        /// bottom-left, bottom-right.
        pub notices_at: String = "bottom-right".into(),
        /// Copy the main checkout's ignored `.env*` files into new worktrees.
        pub copy_env: bool = true,
        pub pr_status: bool = true,
        /// Minutes between background fetches of each project's base branch;
        /// 0 for never.
        pub fetch_minutes: u32 = 5,
        /// Release builds ask GitHub for newer releases.
        pub check_updates: bool = true,
        /// Words in code end at the humps of camelCase and the underscores of
        /// snake_case, for moving, selecting and deleting by word.
        pub hump_words: bool = false,
        /// The editor's gutter marks what the branch changed since it left its
        /// base, not only since the last commit.
        pub gutter_since_base: bool = false,
        /// Agents keep Claude Code's LSP plugins (a rust-analyzer per agent…).
        pub agent_lsp: bool = false,
        /// A session that has used this many thousand tokens is told of, once;
        /// 0 for never.
        pub token_warn_k: u32 = 0,
        /// While presenting, code and terminals are this many percent of their size.
        pub present_zoom: u32 = 125,
        /// Milliseconds the pointer rests on the sidebar's rail before the
        /// whole sidebar opens; 0 for never.
        pub rail_open_ms: u32 = 750,
        /// Usages and implementations in tests listed too (their window's Tests).
        pub places_tests: bool = true,
        /// The theme drawn while light, by the name of its family: "Ayu", "Gruvbox"…
        pub theme: String = "Ayu".into(),
        /// The one drawn while dark; empty for the same family as [`Self::theme`].
        pub dark_theme: String = String::new(),
        /// A new task's prompt is sent once its agent is up, not left in the
        /// agent's input to finish.
        pub send_new_prompt: bool = true,
        /// A review's task first opens with Changes on its branch in the
        /// column beside its agent; off, as a tab behind the agent's (by default).
        pub review_changes_beside: bool = false,
        /// The family code is drawn in: one built in, or one installed.
        pub code_font: String = CODE_FONT.into(),
        /// Pairs such as `->` and `!=` are drawn as one sign where the font has one.
        pub ligatures: bool = true,
        /// The interface text's size in points, the whole window drawn to it (ui_scale.rs); None: as the system's
        /// text is scaled.
        pub interface_text: Option<f32> = None,
        /// Red and green told apart for eyes that do not (theme.rs `apart`): green drawn blue, red orange, and git's
        /// marks of a file in letters beside its name.
        pub color_blind: bool = false,
        /// A terminal's cell, in percent of the font's own width and height.
        pub terminal_letter_spacing: u32 = 100,
        pub terminal_line_height: u32 = 100,
        /// Pixels between a terminal's text and its edges.
        pub terminal_padding: u32 = 2,
        /// The title bar shows the machine's load, and what the agents took.
        pub show_load: bool = false,
        pub show_tokens: bool = false,
        /// A task in the sidebar shows how full its agent's context is.
        pub context_dial: bool = true,
        /// The language server's completions come up as you type, not only
        /// when asked for; its colors for names are drawn; a file is
        /// reformatted when saved by hand.
        pub complete_as_typed: bool = true,
        pub semantic_colors: bool = true,
        /// The language server's hints in the code: types after names,
        /// parameter names before arguments.
        pub inlay_hints: bool = true,
        /// Who last changed the cursor's line is told at the end of that line;
        /// off, in the file's header.
        pub blame_at_line_end: bool = true,
        /// Who last changed the cursor's line is told at all (where, blame_at_line_end says).
        pub line_blame: bool = true,
        /// An editor's line numbers, its spaces and tabs drawn, its indent guides, a map of the whole file beside it.
        pub line_numbers: bool = true,
        pub show_whitespace: bool = false,
        pub indent_guides: bool = true,
        pub minimap: bool = false,
        /// Files with these extensions (lowercase, no dot; "" for none) wrap their long lines.
        pub wrap_kinds: Vec<String> = Vec::new(),
        pub format_on_save: bool = false,
        /// A command with keys, chosen with the pointer, says its keys (learn.rs).
        pub learn_keys: bool = false,
        /// `.http` files: seconds a request may take, whether it follows
        /// redirects, checks the server's certificate and runs its scripts.
        pub http_timeout_secs: u32 = 60,
        pub http_follow_redirects: bool = true,
        pub http_verify_tls: bool = true,
        pub http_scripts: bool = true,
        /// The worktrees agents make for themselves are listed, folded under
        /// the task they came from.
        pub show_side_worktrees: bool = true,
        /// The subagents of an agent listed open under its row, not folded into one.
        pub subagents_open: bool = false,
        /// How much room a row of the sidebar takes: "compact" (one line a
        /// task), "default", "comfortable" (a title on two lines).
        pub sidebar_density: String = "default".into(),
        /// Whose tasks have their agent's mark in the list, with several agents: "other" (those not on their
        /// project's usual one), "always", "never".
        pub agent_marks: String = "other".into(),
        /// A project's rows under heads: its tasks, its reviews, and the questions of the tasks not listed (the
        /// paused ones'). Unset, as the style has it: on in Air.
        pub sidebar_groups: Option<bool> = None,
        /// How the window is laid out: "" Classic, dense; "air" Air, with more
        /// room, the sidebar's rows as cards and the task's parts plates on a
        /// darker ground (`crate::style`).
        pub style: String = String::new(),
        /// Air: pixels between a grip that is dragged (between regions, two
        /// columns, a pane and the one under it) and the plates either side.
        pub grip_room: u32 = 4,
        /// What the agent said shows under its task in Needs you, in the row's
        /// tooltip and in the notification.
        pub show_said: bool = true,
        /// A file opened to look at (a jump, a search result) takes the place of
        /// the one opened that way before, until it is edited.
        pub preview_tabs: bool = true,
        /// File tabs kept open; past it, those left longest close. 0 for no limit.
        pub tab_limit: u32 = 12,
        /// The side has a Tabs panel: the task's tabs listed one under another.
        pub tabs_in_side: bool = false,
        /// While that panel is in view, the panes have no row of tabs: a small
        /// label over each tells what it shows.
        pub no_tab_row: bool = false,
        /// The Changes tab starts with old and new one under the other.
        pub diff_unified: bool = false,
        /// Diffs leave out changes of whitespace and blank lines.
        pub diff_ignore_whitespace: bool = false,
        /// How strongly a diff tints the lines added and removed, in percent
        /// of their color: 0 leaves only their bar.
        pub diff_fill: u32 = DIFF_FILL.1,
        /// How many unchanged lines an arrow of a diff's gap shows at a time.
        pub diff_expand_lines: u32 = DIFF_EXPAND.1,
        /// Diffs show their files in a column beside them.
        pub diff_files: bool = false,
        /// Its width, as last dragged.
        pub diff_files_width: f32 = 240.,
        /// How much of a file's room its text takes beside its drawing, by what
        /// it is drawn as ("markdown", "svg", "table", "mermaid"), as last dragged.
        pub split_shares: std::collections::BTreeMap<String, f32> = std::collections::BTreeMap::new(),
        /// How a file is shown when it opens, by what it is drawn as, as last
        /// chosen: "code", "split", "preview".
        pub file_looks: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new(),
        /// Changed files as a list of paths, not a tree of folders: in the
        /// Changes panel and beside a diff.
        pub changes_flat: bool = false,
        /// The Changes panel has what is staged and what is not as two lists, a file staged in part in both; else one
        /// list, a box before each file for whether it goes into the commit.
        #[serde(default)]
        pub changes_staged_lists: bool = false,
        /// Tests apart: in the changed files' list (and so in a diff) the tests'
        /// after all the rest, under a heading of their own.
        #[serde(default)]
        pub changes_tests_apart: bool = false,
        /// Translations apart: the translations' files after the rest (and
        /// after the tests'), under a heading of their own.
        #[serde(default)]
        pub changes_translations_apart: bool = false,
        /// The headings of the files apart that are folded, by kind ("tests",
        /// "translations"): in every list of changed files at once.
        #[serde(default)]
        pub changes_folded_apart: Vec<String> = Vec::new(),
        /// A page of the task's own site is loaded again when its agent's turn ends.
        pub web_reload_after_turn: bool = true,
        /// An agent on another machine drives the task's Chrome here: its
        /// DevTools port is reached there, where that machine's other users
        /// reach it too. Off unless asked for.
        pub remote_browser: bool = false,
        /// Motion in Web tabs: "reduce" (a stream of frames slows with each
        /// animation), "full", or "" as the system asks.
        pub web_motion: String = "reduce".into(),
        /// Said once as the battery runs low: there is a power save mode.
        pub battery_hint: bool = true,
        /// The system does not go to sleep while an agent works, a setup or a
        /// check runs; the screen still dims and locks.
        pub keep_awake: bool = true,
        /// Nor while on the battery; off, only while plugged in.
        pub keep_awake_on_battery: bool = true,
        /// The Files panel goes to the file in the editor by itself.
        pub tree_follows: bool = false,
        /// What the Structure panel leaves out, and whether it is in the
        /// order of the names instead of the file's.
        pub structure_public: bool = false,
        pub structure_no_fields: bool = false,
        pub structure_sorted: bool = false,
        /// A pull, rebase, pick or revert that would conflict asks the agent
        /// to do it and resolve the conflicts.
        pub conflicts_to_agent: bool = true,
        /// While presenting: the sidebar is a rail, the files git ignores are
        /// not shown, the load and token readouts are hidden.
        pub present_rail: bool = true,
        pub present_veil: bool = true,
        pub present_hide_readouts: bool = true,
        /// Shortcuts set by hand, by id (keymap.rs): keystrokes such as
        /// "ctrl-e", empty for none.
        pub keys: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new(),
        /// A restored task's agent starts a new session told a summary, not
        /// its whole conversation again.
        pub restore_summary: bool = false,
        /// Days an archived task is kept, and a closed question; 0 for always.
        pub archive_keep_days: u32 = 90,
        /// What the archived list shows: "" both archived tasks and closed
        /// questions, "tasks" or "questions" alone.
        pub archived_shows: String = String::new(),
        /// The first start's word on which agents are installed was answered.
        /// A state from before it had its agents set up already.
        #[serde(default = "yes")]
        pub agents_welcomed: bool = false,
        /// Agents' own files (`~/.kimi-code/config.toml`) not to be offered
        /// ideae's hooks again (agents/own_config.rs).
        #[serde(default)]
        pub agent_hooks_declined: Vec<String> = Vec::new(),
        /// Edit prediction by a local model (predict/): None until the offer
        /// to turn it on is answered.
        pub edit_prediction: Option<bool> = None,
        /// "auto", or the id of a model (predict::assets::Model).
        pub prediction_model: String = "auto".into(),
        /// Linux and Windows: the menu names stay in the title bar; off, they are behind ☰.
        pub menu_bar_shown: bool = false,
        /// The settings chosen, by their names in the state: written even at
        /// their default, which the others follow when it changes. ↺ takes
        /// one out (`Settings::reset`).
        #[serde(skip)]
        pub chosen: std::collections::BTreeSet<String> = Default::default(),
    }
}

fn auto_unanswered() -> u32 {
    3
}

fn yes() -> bool {
    true
}

/// The percent a terminal's letter spacing and line height may be.
pub const SPACING: (u32, u32) = (50, 200);

/// The pixels a terminal's padding may be.
pub const TERMINAL_PADDING: (u32, u32) = (0, 48);
/// Air: the room beside a grip, its least and most.
pub const GRIP_ROOM: (u32, u32) = (0, 16);

/// Air: half the room between two plates a grip parts: the room beside the grip and half the grip's 4.
pub fn grip_half() -> f32 {
    with_settings(|s| s.grip_room) as f32 + 2.
}

/// Air: the room between two plates, a grip parting them or not.
pub fn plate_gap() -> f32 {
    grip_half() * 2.
}

/// Air: the room between the window's edges (its sides, its title bar, its foot; the strip of the side's marks on the
/// right) and the plates there. The right panel is a region of that edge, against the strip, not a plate off it.
pub const AIR_EDGE: f32 = 10.;

impl Settings {
    /// A state of before profiles: its agent command becomes the one
    /// profile, the default. After: the default named exists, and `agent`
    /// is its command, for an older version reading the state.
    pub fn normalize(&mut self) {
        self.diff_fill = self.diff_fill.clamp(DIFF_FILL.0, DIFF_FILL.2);
        self.diff_expand_lines = self.diff_expand_lines.clamp(DIFF_EXPAND.0, DIFF_EXPAND.2);
        if self.agents.is_empty() && !self.agent.trim().is_empty() {
            self.agents.push(crate::agents::Profile::from_command(&self.agent));
        }
        self.agents = std::mem::take(&mut self.agents).into_iter().map(crate::agents::Profile::mended).collect();
        for at in 0..self.agents.len() {
            if self.agents[at].id.is_empty() || self.agents[..at].iter().any(|p| p.id == self.agents[at].id) {
                let name = self.agents[at].name.clone();
                self.agents[at].id = crate::agents::new_profile_id(&name, &self.agents);
            }
        }
        if !self.agents.iter().any(|p| p.id == self.default_agent) {
            self.default_agent = self.agents.first().map(|p| p.id.clone()).unwrap_or_default();
        }
        if !self.quick_agent.is_empty() && !self.agents.iter().any(|p| p.id == self.quick_agent) {
            self.quick_agent.clear();
        }
        self.agent = self.default_profile().map(|p| p.command.clone()).unwrap_or_default();
        self.interface_text = self.interface_text.map(|size| size.clamp(LEAST_TEXT, MOST_TEXT));
        self.terminal_letter_spacing = self.terminal_letter_spacing.clamp(SPACING.0, SPACING.1);
        self.terminal_line_height = self.terminal_line_height.clamp(SPACING.0, SPACING.1);
        self.terminal_padding = self.terminal_padding.clamp(TERMINAL_PADDING.0, TERMINAL_PADDING.1);
        self.grip_room = self.grip_room.clamp(GRIP_ROOM.0, GRIP_ROOM.1);
    }

    /// Whether a file at `path` wraps its long lines.
    pub fn wraps(&self, path: &std::path::Path) -> bool {
        let kind = wrap_kind(path);
        self.wrap_kinds.iter().any(|k| *k == kind)
    }

    pub fn dark_theme(&self) -> &str {
        if self.dark_theme.is_empty() { &self.theme } else { &self.dark_theme }
    }

    pub fn profile(&self, id: &str) -> Option<&crate::agents::Profile> {
        self.agents.iter().find(|p| p.id == id)
    }

    pub fn default_profile(&self) -> Option<&crate::agents::Profile> {
        self.profile(&self.default_agent).or_else(|| self.agents.first())
    }

    /// Who answers one-shot questions.
    pub fn quick_profile(&self) -> Option<&crate::agents::Profile> {
        self.profile(&self.quick_agent).or_else(|| self.default_profile())
    }

    /// More than one agent to choose from: marks and choices show.
    pub fn several_agents(&self) -> bool {
        self.agents.len() > 1
    }
}

/// In the state's settings: the keys chosen, of a build that keeps what was
/// chosen (beside them only the Machine layer, for a daemon there). A
/// state without it has every setting, the defaults of then among them.
const CHOSEN_ONLY: &str = "chosen_only";

/// Defaults of the builds that wrote every setting, where they are not
/// the ones now: a state of then at one of them had it by default.
const DEFAULTS_BEFORE: &[(&str, fn() -> serde_json::Value)] = &[("agents_start_agents", || false.into())];

type Fields = serde_json::Map<String, serde_json::Value>;

fn fields(settings: &Settings) -> Fields {
    match serde_json::to_value(settings) {
        Ok(serde_json::Value::Object(all)) => all,
        _ => Fields::new(),
    }
}

impl Settings {
    pub fn is_chosen(&self, key: &str) -> bool {
        self.chosen.contains(key)
    }

    /// As the state keeps them: what was chosen, and what is not as by
    /// default (set by no hand: a state's of before, normalized).
    pub fn written(&self) -> serde_json::Result<serde_json::Value> {
        let serde_json::Value::Object(mut all) = serde_json::to_value(self)? else {
            return Err(serde::ser::Error::custom("the settings are not a map"));
        };
        let default = fields(&Settings::default());
        let chosen: Vec<String> = all.iter().filter(|(k, v)| self.chosen.contains(*k) || default.get(*k) != Some(*v)).map(|(k, _)| k.clone()).collect();
        // The Machine layer and the profiles whole: a daemon there makes its store of state.json
        // (StoreOpenHere), knowing no defaults. Read back, they are not chosen for being there.
        let machine = |k: &str| k == "agents" || ideae_core::store::migrate::MACHINE_FIELDS.contains(&k);
        all.retain(|k, _| chosen.contains(k) || machine(k));
        all.insert(CHOSEN_ONLY.into(), chosen.into());
        Ok(serde_json::Value::Object(all))
    }

    /// Read from the state: what it has is chosen; of a state of before,
    /// what was not as by default then (`DEFAULTS_BEFORE`), the others as
    /// by default now.
    pub fn read(value: serde_json::Value) -> Result<Settings, serde_json::Error> {
        let serde_json::Value::Object(mut given) = value else { return serde_json::from_value(value) };
        let listed = given.remove(CHOSEN_ONLY);
        if let Some(serde_json::Value::Array(chosen)) = &listed {
            let chosen: Vec<&str> = chosen.iter().filter_map(serde_json::Value::as_str).collect();
            given.retain(|k, _| chosen.contains(&k.as_str()));
        } else if listed.is_none() {
            let before: Vec<(String, serde_json::Value)> = DEFAULTS_BEFORE.iter().map(|(k, v)| (k.to_string(), v())).collect();
            for (k, v) in &before {
                given.entry(k.clone()).or_insert_with(|| v.clone());
            }
            let mut then: Settings = serde_json::from_value(serde_json::Value::Object(given))?;
            then.normalize();
            let mut by_default = fields(&Settings::default());
            by_default.extend(before);
            given = fields(&then).into_iter().filter(|(k, v)| by_default.get(k) != Some(v)).collect();
        }
        // What is not there is as by default, not as an older state's missing field reads.
        let mut all = fields(&Settings::default());
        let chosen = given.keys().cloned().collect();
        all.extend(given);
        let mut settings: Settings = serde_json::from_value(serde_json::Value::Object(all))?;
        settings.chosen = chosen;
        Ok(settings)
    }

    /// One setting back to its default, not chosen any more.
    pub fn reset(&mut self, key: &str) {
        self.chosen.remove(key);
        let mut all = fields(self);
        match fields(&Settings::default()).remove(key) {
            Some(default) => all.insert(key.into(), default),
            None => all.remove(key),
        };
        if let Ok(mut back) = serde_json::from_value::<Settings>(serde_json::Value::Object(all)) {
            back.chosen = std::mem::take(&mut self.chosen);
            back.lsp_licence = self.lsp_licence.take();
            // A default agent of the defaults may be a profile removed since.
            back.normalize();
            *self = back;
        }
    }

    /// What changed since `old` is chosen, but what was taken out of the
    /// chosen since (reset).
    fn choose_changed(&mut self, old: &Settings) {
        if self == old {
            return;
        }
        let (now, was) = (fields(self), fields(old));
        let keys: std::collections::BTreeSet<&String> = now.keys().chain(was.keys()).collect();
        for key in keys {
            if now.get(key) != was.get(key) && !(old.chosen.contains(key) && !self.chosen.contains(key)) {
                self.chosen.insert(key.clone());
            }
        }
    }

    /// Those of `machine` (the store's Machine layer, every field it keeps)
    /// taken in: one another window changed is chosen, or not when it is at
    /// its default now; the others keep their marks.
    pub fn take_machine(&mut self, machine: &Fields) -> serde_json::Result<()> {
        let default = fields(&Settings::default());
        let mut all = fields(self);
        let changed: Vec<&String> = machine.iter().filter(|(k, v)| all.get(*k) != Some(*v)).map(|(k, _)| k).collect();
        for (k, v) in machine {
            all.insert(k.clone(), v.clone());
        }
        let mut taken: Settings = serde_json::from_value(serde_json::Value::Object(all))?;
        taken.chosen = std::mem::take(&mut self.chosen);
        taken.lsp_licence = self.lsp_licence.take();
        for k in changed {
            if default.get(k) == machine.get(k) {
                taken.chosen.remove(k);
            } else {
                taken.chosen.insert(k.clone());
            }
        }
        *self = taken;
        Ok(())
    }
}

/// The state's settings: what was chosen alone, every field when read.
mod chosen_only {
    use super::Settings;
    use serde::{Deserialize as _, Serialize as _};

    pub fn serialize<S: serde::Serializer>(settings: &Settings, to: S) -> Result<S::Ok, S::Error> {
        settings.written().map_err(serde::ser::Error::custom)?.serialize(to)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Settings, D::Error> {
        Settings::read(serde_json::Value::deserialize(from)?).map_err(serde::de::Error::custom)
    }
}

/// The state as the machine's store takes it in (crate::machine): every
/// setting it keeps, at its default too, not only those chosen.
pub fn for_store(state: &State) -> serde_json::Result<serde_json::Value> {
    let mut value = serde_json::to_value(state)?;
    value["settings"] = serde_json::to_value(&state.settings)?;
    Ok(value)
}

static SETTINGS: std::sync::RwLock<Option<Settings>> = std::sync::RwLock::new(None);

/// The settings in force, readable from any thread.
pub fn settings() -> Settings {
    if let Some(s) = SETTINGS.read().unwrap().as_ref() {
        return s.clone();
    }
    let loaded = load().settings;
    *SETTINGS.write().unwrap() = Some(loaded.clone());
    loaded
}

/// One thing out of the settings, without a copy of them all.
pub fn with_settings<T>(read: impl FnOnce(&Settings) -> T) -> T {
    if let Some(s) = SETTINGS.read().unwrap().as_ref() {
        return read(s);
    }
    read(&settings())
}

/// The settings as the state just read has them, unless set already.
pub fn init_settings(settings: &Settings) {
    let mut current = SETTINGS.write().unwrap();
    if current.is_none() {
        *current = Some(settings.clone());
    }
}

/// Changes one agent profile in the settings in force, when `change` says
/// it changed anything.
pub fn update_profile(id: &str, change: impl FnOnce(&mut crate::agents::Profile) -> bool) {
    let mut settings = settings();
    let changed = settings.agents.iter_mut().find(|p| p.id == id).is_some_and(change);
    if changed {
        set_settings(settings);
    }
}

/// The settings in force from now; what changed of them is chosen, but
/// what `settings` was reset of (chosen before, not now).
pub fn set_settings(mut settings: Settings) {
    settings.normalize();
    settings.agents.iter_mut().for_each(crate::agents::Profile::settle);
    let mut current = SETTINGS.write().unwrap();
    if let Some(old) = current.as_ref() {
        settings.choose_changed(old);
    }
    *current = Some(settings);
}

/// The window's size and place. Wayland lets no app choose its position;
/// there the size and the maximized state still come back.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
pub struct WindowPlace {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    pub fullscreen: bool,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
pub struct ProjectState {
    /// The main worktree.
    pub path: PathBuf,
    /// The space it is sorted into, by its name (for older versions) and
    /// by its id; none, and it is in every one.
    pub space: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    /// Its own layer of the settings (crate::layers). `agent`, `base`,
    /// `worktrees`, `lsp_off`, `pr_off` and `check_to_agent` below are
    /// written from it for older versions, and read into it when an older
    /// version changed them.
    #[serde(skip_serializing_if = "crate::layers::Overrides::is_empty")]
    pub settings: crate::layers::Overrides,
    pub collapsed: bool,
    pub tasks: Vec<TaskState>,
    /// The command last run in every variant of a task, and whether it
    /// runs by itself when they have finished.
    pub check: String,
    pub check_auto: bool,
    /// What the judge said of each group of variants, and the groups that
    /// changed since it spoke.
    pub verdicts: std::collections::BTreeMap<String, Run>,
    pub stale_verdicts: Vec<String>,
    /// Project settings kept for yourself ("Only for me"): used in place
    /// of the repository's `.ideae.toml`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own: Option<crate::project_config::Config>,
    /// Whether the commands of `.ideae.toml` may run, by their trust key:
    /// asked once for each version of them.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub trusted: std::collections::BTreeMap<String, bool>,
    /// Hints asked not to be shown again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hints_off: Vec<String>,
    /// The agent its new tasks run, by profile id; none for the default.
    /// Here and not in `.ideae.toml`: whose subscription runs is personal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Where its new tasks branch from (`develop`, `origin/release`); empty
    /// for the remote's default branch.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base: String,
    /// The folder its tasks' worktrees go in; empty for what Settings say.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub worktrees: String,
    /// No language servers in this project's tasks.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lsp_off: bool,
    /// Its tasks' pull requests are not asked of gh.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pr_off: bool,
    /// How many times in a row a check failed after its agent's turn goes
    /// back to it by itself, on this machine; 0: only by a click.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub check_to_agent: u32,
    /// Worktrees an agent made with `git worktree add` outside the places
    /// that tell (beside the repository), and the task whose agent did.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub made_by_agents: std::collections::BTreeMap<PathBuf, PathBuf>,
}

/// A task as it is saved: what the window keeps of it (`TaskEntry`)
/// and the state writes (`TaskState`, flattened, its keys as before).
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct TaskRecord {
    /// The worktree; for the main thread, the project's own path.
    pub path: PathBuf,
    pub branch: String,
    pub title: String,
    /// The project's own worktree: one per project, never deleted.
    pub main: bool,
    pub starred: bool,
    /// Unix seconds of the last time it was in view.
    pub last_active: u64,
    /// Its share of the services' ports: 0 for the main checkout.
    pub port_slot: u32,
    /// One of several tries at the same task: the group they share (empty
    /// for a task on its own), its number there, and what its agent alone
    /// was told on top of the prompt.
    pub group: String,
    pub variant: u32,
    pub note: String,
    /// What the agent was told to start with, and when: Unix seconds.
    pub prompt: String,
    pub created: u64,
    /// When its agent's latest turn ended.
    pub done_at: u64,
    /// When it was last looked at: in view in the active window.
    #[serde(skip_serializing_if = "is_zero")]
    pub seen_at: u64,
    /// The commit a variant was made from: what its diff is counted against.
    pub base: String,
    /// The agent chosen when it was made, by profile id.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// A chat agent's choices for this task alone (a variant's model).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<(String, String)>,
    /// Its agents' sessions, the one it runs last.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<AgentSession>,
    /// The archive it was restored from, by key: archived again, it takes
    /// its place, unless that one keeps work the task did not get back.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub archive: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub archive_keep: bool,
    /// Made this run and not started yet, or its latest session recorded
    /// and not run: its agent starts a new session.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fresh: bool,
    /// A deferred task come back on its own, not opened yet: what its agent
    /// is told when it is (workspace.rs, `TaskEntry::woke`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub woke: Option<String>,
    /// Questions asked aside of its agent: open, and closed ones as history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<QuestionState>,
    /// How many questions it was ever asked: the next one's number.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub asked: u32,
    /// Started by the agent of this task (workspace/crew.rs): it starts
    /// none of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawned_by: Option<PathBuf>,
    /// Its tickets, its request and the addresses it was given; the first
    /// ticket is its own (the PR's title, `IDEAE_TICKET`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<TaskLink>,
    /// Its links were read once out of its prompt and branch (a task of
    /// before links): not again, or one removed would come back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub links_read: bool,
    /// On a colleague's request (made from its link): to review, not yours.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review: bool,
    /// A chat's: the space it was started in, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_space: Option<String>,
    /// The user's own note on it (who asked, a letter, tags): shown with it,
    /// archived with it, found by a search.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub memo: String,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
pub struct TaskState {
    #[serde(flatten)]
    pub record: TaskRecord,
    /// Running when the app quit, so started again with it.
    pub open: bool,
    pub session: TaskSession,
    /// How the command last run in every variant went in this one.
    pub check: Option<Run>,
}

impl std::ops::Deref for TaskState {
    type Target = TaskRecord;
    fn deref(&self) -> &TaskRecord {
        &self.record
    }
}

impl std::ops::DerefMut for TaskState {
    fn deref_mut(&mut self) -> &mut TaskRecord {
        &mut self.record
    }
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
pub struct TaskSession {
    pub tabs: Vec<TabSession>,
    /// Indices into `tabs`.
    pub left_active: Option<usize>,
    pub right_active: Option<usize>,
    pub focus_right: bool,
    /// The same for the lower panes of the left and right columns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_below_active: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_below_active: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub focus_below: bool,
    /// Folders open in the file tree.
    pub expanded: Vec<String>,
    /// The panel in the side's upper half: 0 Changes, 1 Files, 2 Structure,
    /// 3 Run; none when `side_closed`. And the one in its lower half.
    pub side_panel: u8,
    pub side_closed: bool,
    pub side_below: Option<u8>,
    /// Review comments not sent to the agent yet.
    pub review: Vec<ReviewNote>,
    /// Changed files marked viewed, with a hash of their diff then.
    pub viewed: std::collections::BTreeMap<String, u64>,
    /// Those marked viewed in the branch's diff (Changes → Branch), apart.
    pub branch_viewed: std::collections::BTreeMap<String, u64>,
    /// Changed files ticked whole for the next commit: as they are then, not as they were staged.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub ticked: std::collections::BTreeSet<String>,
    /// Bookmarked lines (0-based) by file, relative to the worktree.
    pub bookmarks: std::collections::BTreeMap<String, Vec<u32>>,
    /// The branch Changes → Branch is compared with, when one was picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Tabs shown in the sidebar under the task, as its questions are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<Kept>,
    /// When `.ideae/out/` was last looked at for the agent's results
    /// (seconds since the epoch): what it wrote since, with the window
    /// closed, is shown when the task opens.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub results_seen: u64,
    /// The agent's plan and the worktree as each step of it was done
    /// (task/steps.rs).
    #[serde(default, skip_serializing_if = "Steps::is_empty")]
    pub steps: Steps,
    /// What its reviewer read and said, and what that cost (task/steps.rs).
    #[serde(default, skip_serializing_if = "Reviews::is_empty")]
    pub reviews: Reviews,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Steps {
    /// The agent's plan as it last said it: each step's text and status
    /// (pending, in_progress, completed).
    pub plan: Vec<(String, String)>,
    /// The worktree as a git tree when the plan began, and HEAD then.
    pub base: String,
    pub head: String,
    /// The steps done, in their order, each with the worktree then.
    pub done: Vec<StepDone>,
    /// What the plan is kept with (task/steps.rs `PlanFrom`): another list
    /// of its agent's beside it is not followed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// The plan as it was approved, whole, in the worktree (`.ideae/out/…`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// The plans before this one, the latest last: their steps done still
    /// read By step.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub past: Vec<PastPlan>,
    /// The commit a reviewer last read before a push.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reviewed: String,
    /// What each source last told (a hash of its plan): a transcript read
    /// again (Codex's) brings its last plan again, which is no news.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub heard: std::collections::BTreeMap<String, u64>,
}

impl Steps {
    pub fn is_empty(&self) -> bool {
        *self == Steps::default()
    }
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct StepDone {
    pub text: String,
    pub tree: String,
    /// Unix seconds.
    pub at: u64,
    /// You saved files in it too, not its agent alone.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mixed: bool,
}

/// A plan another one followed, as it ended.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct PastPlan {
    pub plan: Vec<(String, String)>,
    pub base: String,
    pub done: Vec<StepDone>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// When another took its place, Unix seconds.
    pub ended: u64,
}

/// A task's reviews: how many ran, what each reviewer used, what they said.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Reviews {
    pub runs: u32,
    /// What each reviewer's question used, by its number: tokens, and USD
    /// where its agent tells a cost (a chat agent).
    pub spent: std::collections::BTreeMap<u32, (u64, f64)>,
    /// What the reviewers dropped from `spent` used, all together.
    pub older: (u64, f64),
    /// The worktree as the last review at a turn's end read it (a tree).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub turn_tree: String,
    /// The last reviews' ends, the latest last.
    pub done: Vec<ReviewDone>,
}

/// How many reviewers' use is kept apart, and how many reviews' ends.
pub const REVIEWS_KEPT: usize = 30;

impl Reviews {
    pub fn is_empty(&self) -> bool {
        *self == Reviews::default()
    }

    /// Tokens and USD of all the task's reviews.
    pub fn total(&self) -> (u64, f64) {
        self.spent.values().fold(self.older, |(t, c), (tokens, cost)| (t + tokens, c + cost))
    }

    /// A review asked of question `n`: its use counted from now on.
    pub fn asked(&mut self, n: u32) {
        self.runs += 1;
        self.spent.insert(n, (0, 0.));
        while self.spent.len() > REVIEWS_KEPT {
            let Some((&first, &(tokens, cost))) = self.spent.iter().next() else { break };
            self.spent.remove(&first);
            self.older = (self.older.0 + tokens, self.older.1 + cost);
        }
    }

    /// One more said, the oldest making room.
    pub fn ended(&mut self, done: ReviewDone) {
        self.done.push(done);
        let over = self.done.len().saturating_sub(REVIEWS_KEPT);
        self.done.drain(..over);
    }
}

/// What a review read and what its reviewer said of it.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct ReviewDone {
    /// Unix seconds.
    pub at: u64,
    /// What it read: "Step 2: ...", "The last turn", "Before a push".
    pub what: String,
    /// approve or changes; empty when it said none.
    pub verdict: String,
    pub summary: String,
    /// The files in the order to read the change, as it advised.
    pub reading_order: Vec<String>,
    pub findings: u32,
    pub question: u32,
}

impl TaskSession {
    /// Its agent is not running (paused, or the task not open when the app
    /// stopped): opened, the task does not start it until its tab is in front.
    pub fn pause_agent(&mut self) {
        for tab in self.tabs.iter_mut().filter(|t| t.kind == "agent") {
            tab.kind = "paused-agent".into();
        }
    }

    /// Its agent ran when this was saved, or there is no saving of it yet (a new task's).
    pub fn agent_runs(&self) -> bool {
        self.tabs.is_empty() || self.tabs.iter().any(|t| t.kind == "agent")
    }
}

/// A tab shown in the sidebar under its task (task/kept.rs): a file,
/// relative to the worktree, or a page; opened again if its tab was closed.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Kept {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// A page's title when it was kept: a file is named by its name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// Found in the results folder at a turn's end, not shown by its agent:
    /// listed under one folded row of them all, not each on its own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub found: bool,
}

impl Kept {
    pub fn name(&self) -> String {
        match &self.path {
            Some(path) => path.rsplit(['/', '\\']).next().unwrap_or(path).to_string(),
            None if !self.title.is_empty() => self.title.clone(),
            None => self.url.clone().unwrap_or_default(),
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
pub struct TabSession {
    /// agent, shell, changes, history, file, browser.
    pub kind: String,
    /// A file, relative to the worktree.
    pub path: Option<String>,
    /// 0-based cursor line of a file.
    pub line: u32,
    pub url: Option<String>,
    pub right: bool,
    /// In its column's lower pane.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub below: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preview: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// How a Web tab shows its page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<WebLook>,
    /// A file shown drawn, beside its text or instead of it: "split", "preview".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    /// What is folded in a file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folds: Vec<SavedFold>,
    /// A subagent's tab: what its files told of it (`line`: the number of
    /// the question whose agent started it, 0 the task's own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<ideae_core::children::Child>,
}

/// A fold by its first line, and that line's words: the file may have
/// changed by the time it opens again.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
pub struct SavedFold {
    pub line: u32,
    pub text: String,
}

/// A Web tab's screen, colors and DevTools, kept with the session.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct WebLook {
    /// A screen's name, as the tab's menu lists it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub turned: bool,
    /// "light", "dark", or empty for the IDE's.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub colors: String,
    /// "bottom" or "right" where DevTools is open.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub devtools: String,
}

// ---------------------------------------------------------------- what the views keep here

/// A set of projects; the mark it is known by in the title bar.
#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Space {
    /// What projects find it by: a rename keeps it (`State::normalize_layers`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    /// A sign or a few letters; drawn on `color` when it has one.
    pub icon: String,
    /// One of [`crate::workspace::spaces::COLORS`], counted from 1; 0 for none.
    pub color: u8,
    /// Its layer of the settings, over Global, under its projects' own.
    #[serde(skip_serializing_if = "crate::layers::Overrides::is_empty")]
    pub settings: crate::layers::Overrides,
}

/// Something run for a group off the UI thread, whose output is shown:
/// a check in a variant, the judge.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum RunState {
    /// Its turn has not come: checks run one after another.
    Waiting,
    Running,
    Passed,
    /// With its exit code.
    Failed(i32),
    Stopped,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Run {
    /// The command, for a check.
    pub what: String,
    pub state: RunState,
    pub seconds: f32,
    /// The end of what it printed: what its card shows.
    pub output: String,
    /// More of it, for the judge: a failing test is named above the end.
    pub(crate) log: String,
    /// For the judge: what its verdicts on this group took in all, and how
    /// many it has given.
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub asked: u32,
}

/// Sizes in points; `None` is the theme's code size, or for the sidebar
/// the size of a task's name it was drawn for.
#[derive(serde::Serialize, serde::Deserialize, Default, Clone, Copy, PartialEq, Debug)]
#[serde(default)]
pub struct Zoom {
    pub editor: Option<f32>,
    pub changes: Option<f32>,
    pub terminal: Option<f32>,
    pub sidebar: Option<f32>,
}

/// The code font of the editor, diffs and lists of code until Settings
/// names another; terminals keep gpui-cn's JetBrains Mono, which they draw
/// without ligatures anyway. Embedded (SIL OFL 1.1,
/// `assets/fonts/OFL-FiraCode.txt`), so the machine need not have it.
pub const CODE_FONT: &str = "Fira Code";

/// The interface text's least and most size.
pub const LEAST_TEXT: f32 = 10.;
pub const MOST_TEXT: f32 = 28.;

pub use ideae_core::store::records::{AgentSession, CrewRecord, QuestionState, ReviewNote, TaskLink};
/// Debug builds are a separate app: their own data, sockets, window class
/// and launcher, so a dev build never touches the release one's tasks.
pub use ideae_core::paths::APP_ID;
pub use ideae_core::paths::{data_dir, data_home, now, runtime_dir, state_dir, state_file as state_path};

pub fn load() -> State {
    let path = state_path();
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<State>(&bytes).map(|mut state| {
            state.settings.normalize();
            state.normalize_layers();
            state
        }).unwrap_or_else(|e| {
            // Keep the unreadable file for a look rather than overwrite it.
            eprintln!("state {}: {e}; starting empty", path.display());
            ideae_core::fsx::set_aside(&path, "bad");
            State::default()
        }),
        Err(_) => State::default(),
    }
}

/// Writes the serialized state; a crash mid-write leaves the old file whole.
pub fn save(json: &str) -> std::io::Result<()> {
    ideae_core::fsx::write_atomic(&state_path(), json.as_bytes())
}

fn is_zero<T: Default + PartialEq>(n: &T) -> bool {
    *n == T::default()
}

#[cfg(test)]
#[path = "state/tests/air.rs"]
mod air_tests;

#[cfg(test)]
#[path = "state/tests/agents.rs"]
mod agents_tests;

#[cfg(test)]
#[path = "state/tests/chosen.rs"]
mod chosen_tests;

#[cfg(test)]
#[path = "state/tests/spaces.rs"]
mod spaces_tests;

#[cfg(test)]
#[path = "state/tests/layers.rs"]
mod layers_tests;

#[cfg(test)]
#[path = "state/tests/record.rs"]
mod record_tests;

/// A file's kind for wrapping its lines: its extension, lowercase.
pub fn wrap_kind(path: &std::path::Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}
