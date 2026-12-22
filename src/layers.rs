//! Settings in layers: Global (Settings), a space's, the team's (the
//! repository's `.ideae.toml`) and a project's own. A value is the one of
//! the most specific layer that sets it; a list with ids (integrations) is
//! put together from all of them, each layer adding to it, changing an
//! entry by its id or turning one off.
//!
//! Resolved once per project when a layer changes (`Workspace::resolve_projects`)
//! and kept as an `Arc`: nothing here is worked out while drawing.

use serde::{Deserialize, Serialize};

/// Where a value comes from, the least specific first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Hash)]
pub enum Layer {
    #[default]
    Default,
    Global,
    Space,
    Team,
    Project,
}

impl Layer {
    pub fn label(self) -> &'static str {
        match self {
            Layer::Default => "default",
            Layer::Global => "Settings",
            Layer::Space => "space",
            Layer::Team => "team (.ideae.toml)",
            Layer::Project => "project",
        }
    }
}

/// A setting that layers set: its id (the field's name), what it is
/// called, and the layers it may be set in.
pub struct Field {
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub layers: &'static [Layer],
}

impl Field {
    pub fn allowed(&self, layer: Layer) -> bool {
        self.layers.contains(&layer)
    }
}

/// One entry of a list put together by id: what a layer says of it.
/// A layer that names an id no layer before it did adds the entry, and
/// must give its `kind` and `url`; one that names a known id changes the
/// fields it gives; `disabled` takes the entry out.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// What it is called where it is shown; its host when not set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The ticket keys' prefixes it owns (`DEV`, `OPS`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<String>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// How you read it, yours alone: `token` (in the keyring, by host and
    /// account), `cli` (gh, glab). A team's file never says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
    /// Whose token: Jira Cloud's email; empty for a token on its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The address the token was given for: one a team's file changes since
    /// is not sent it until you say so again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bound: Option<String>,
    /// A task's agent may read its tickets with your token (the MCP tool
    /// `ticket`); off unless you turn it on, never by a team's file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_read: Option<bool>,
}

impl Entry {
    fn over(&mut self, layer: &Entry) {
        if let Some(kind) = &layer.kind {
            self.kind = Some(kind.clone());
        }
        if let Some(url) = &layer.url {
            self.url = Some(url.clone());
        }
        if let Some(name) = &layer.name {
            self.name = Some(name.clone());
        }
        if let Some(keys) = &layer.keys {
            self.keys = Some(keys.clone());
        }
        for (field, value) in [(&mut self.auth, &layer.auth), (&mut self.account, &layer.account), (&mut self.bound, &layer.bound)] {
            if value.is_some() {
                *field = value.clone();
            }
        }
        if layer.agent_read.is_some() {
            self.agent_read = layer.agent_read;
        }
    }
}

/// A prompt kept to insert again (Insert snippet…, a new task's prompt):
/// `$1`…`$n` where what changes goes. A layer's of an id a layer under it
/// has replaces it; empty text takes it out.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct Snippet {
    pub id: String,
    pub text: String,
}

/// Declares the layered settings: each one's type, default, title, what
/// it does and the layers it may be set in. Out of it come [`Overrides`]
/// (what one layer sets, every field optional), [`Values`] (what applies),
/// [`Sources`] (which layer each came from) and [`FIELDS`].
macro_rules! layered {
    ($( $(#[$meta:meta])* $name:ident : $ty:ty = $default:expr, $title:literal, $about:literal, [$($layer:ident),+]; )*) => {
        /// What one layer sets; what it does not set is left to the layers under it.
        #[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
        #[serde(default)]
        pub struct Overrides {
            $(
                $(#[$meta])*
                #[serde(skip_serializing_if = "Option::is_none")]
                pub $name: Option<$ty>,
            )*
            #[serde(skip_serializing_if = "Vec::is_empty")]
            pub integrations: Vec<Entry>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            pub prompts: Vec<Snippet>,
        }

        /// What applies, every setting given.
        #[derive(Clone, PartialEq, Debug)]
        pub struct Values {
            $( pub $name: $ty, )*
        }

        impl Default for Values {
            fn default() -> Self {
                Self { $( $name: $default, )* }
            }
        }

        /// Which layer each value of [`Values`] came from.
        #[derive(Clone, Copy, PartialEq, Debug, Default)]
        pub struct Sources {
            $( pub $name: Layer, )*
        }

        impl Sources {
            pub fn of(&self, id: &str) -> Layer {
                match id {
                    $( stringify!($name) => self.$name, )*
                    _ => Layer::Default,
                }
            }
        }

        pub const FIELDS: &[Field] = &[
            $( Field { id: stringify!($name), title: $title, about: $about, layers: &[$(Layer::$layer),+] }, )*
        ];

        impl Overrides {
            /// How many settings it holds, its list's entries counted.
            pub fn count(&self) -> usize {
                0 $( + usize::from(self.$name.is_some()) )* + self.integrations.len() + self.prompts.len()
            }

            pub fn is_empty(&self) -> bool {
                self.count() == 0
            }

            pub fn is_set(&self, id: &str) -> bool {
                match id {
                    $( stringify!($name) => self.$name.is_some(), )*
                    _ => false,
                }
            }

            pub fn clear(&mut self, id: &str) {
                match id {
                    $( stringify!($name) => self.$name = None, )*
                    _ => {}
                }
            }

            /// Only what `layer` may hold: a team's file cannot choose
            /// whose agent runs, nor a project the folder of all worktrees.
            pub fn allowed_in(mut self, layer: Layer) -> Self {
                $(
                    if ![$(Layer::$layer),+].contains(&layer) {
                        self.$name = None;
                    }
                )*
                self
            }

            fn apply(&self, layer: Layer, values: &mut Values, sources: &mut Sources) {
                $(
                    if let Some(value) = &self.$name && [$(Layer::$layer),+].contains(&layer) {
                        values.$name = value.clone();
                        sources.$name = layer;
                    }
                )*
            }
        }
    };
}

/// When a task's work is reviewed (`review_steps`), the first choice
/// after off the one that costs least.
pub const REVIEW_STEPS: [(&str, &str); 4] = [("off", "Off"), ("push", "Before a push"), ("step", "Each step done"), ("turn", "At the end of each turn")];

/// `review_steps` as a layer gives it: a name, or the switch of before
/// (`review_before_push`), true being before a push.
fn review_steps_of_before<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Said {
        Switch(bool),
        Name(String),
    }
    Ok(Some(match Said::deserialize(d)? {
        Said::Switch(on) => if on { "push" } else { "off" }.to_string(),
        Said::Name(name) => name,
    }))
}

/// A request's title unless a layer says otherwise.
pub const DEFAULT_PR_TITLE: &str = "{key} {title}";

layered! {
    agent: String = String::new(),
        "Default agent", "The agent new tasks run, unless the new-task dialog chooses another.",
        [Global, Space, Project];
    worktrees_dir: String = String::new(),
        "Worktrees folder", "New tasks' worktrees go in a folder of each project's name in it; empty: beside each repository.",
        [Global, Space];
    worktrees: String = String::new(),
        "Worktrees in", "The folder this project's new tasks' worktrees go in; empty: as the folder above says.",
        [Project];
    base: String = String::new(),
        "New tasks from", "The branch new tasks start from (develop, origin/release); empty: the remote's default branch.",
        [Team, Project];
    pull_requests: bool = true,
        "Pull request status", "Tasks' pull requests are asked of gh: their state, CI and review on each task.",
        [Global, Space, Project];
    remote_browser: bool = false,
        "Agents there drive Chrome here", "A project on another machine: its agents are given IDEAE_BROWSER_CDP, and the task's Chrome here is reached at that port there. Only your user's processes there get through, and its root: on only for machines whose root you trust. Never a team's file's to say.",
        [Global, Space, Project];
    language_servers: bool = true,
        "Language servers", "Completion, types and go to definition from a server. Which servers run is in Settings → Language servers.",
        [Space, Project];
    check_to_agent: u32 = 0,
        "Failed check back to the agent", "How many times in a row a failed check goes back to the agent by itself; 0: only by a click.",
        [Space, Project];
    branch: String = crate::naming::DEFAULT_TEMPLATE.to_string(),
        "Branch of a ticket's task", "How a task whose title starts with a ticket's key names its branch: {key}, {summary} (camelCase words), {slug} (dashed words), {rand}.",
        [Global, Space, Team, Project];
    pr_title: String = DEFAULT_PR_TITLE.to_string(),
        "Pull request's title", "The title of a pull or merge request of a task with a ticket: {key} and {title}, the commit's subject or the task's title. Its ticket's tracker finds it by the key.",
        [Global, Space, Team, Project];
    links_open_in: String = "tab".to_string(),
        "Links open in", "Where a task's links open (its ticket, its pull request, an address in its terminal, its chat or a Markdown file): a tab of your own browser in the task, its space's, or the system's browser. This machine's addresses open in the task's own browser either way.",
        [Global, Space, Project];
    stand_hosts: String = String::new(),
        "Stand hosts", "Hosts of your dev stands besides those found: a new task's browser starts signed in to them as the project's last task was, and to no other site. Found are localhost, hosts its pages were served from by this machine or its containers, and hosts that resolve here. Space-parted; *.app.test for a domain and its subdomains.",
        [Global, Space, Project];
    review: String = String::new(),
        "How to review", "What Review… tells the agent after what it reviews: the team's method, in place of ideae's (the whole diff, one concern at a time, each finding tried, those that hold put on their lines with report_findings), or skill:<name>, a skill of the agent's that reviews, called in its place where the agent has it (Review… says when it has not). Empty: ideae's.",
        [Global, Space, Team, Project];
    /// A layer of before said `review_before_push = true`: before a push.
    #[serde(alias = "review_before_push", deserialize_with = "review_steps_of_before")]
    review_steps: String = "off".to_string(),
        "Review steps", "When a reviewer of the task's own, an agent that only reads, goes over its work: each step its agent marks done, the end of each turn, before a push (with or without a plan), or never. Its findings come into Changes on their lines, to keep or drop. Each review is an agent run, paid as any: before a push costs least.",
        [Space, Team, Project];
    reviewer: String = String::new(),
        "Reviewer agent", "The agent that reviews: another model reads the work afresh. Empty: the task's own agent.",
        [Space, Project];
    review_to_agent: u32 = 0,
        "Findings back to the agent", "How many rounds in a row a reviewer's findings go to the task's agent by themselves, to fix; 0: only by a click (Keep, then Send to agent).",
        [Space, Project];
    tests: Vec<String> = Vec::new(),
        "Test files", "Files that are tests' besides those ideae tells by itself (a folder of tests, a name as tests have it in its language): globs from the project's root, comma-parted (qa/**, **/*.t). Their places are listed apart, their files marked in Changes.",
        [Global, Space, Team, Project];
    translations: Vec<String> = Vec::new(),
        "Translation files", "Files that are translations' besides those ideae tells by itself (a folder of them such as l10n/ or locales/, gettext, XLIFF, ARB or Apple's strings, an Android values*/strings.xml, one named by its language as messages_de.properties): globs from the project's root, comma-parted. Their files are marked in Changes, and can be put apart there.",
        [Global, Space, Team, Project];
    closes: String = "refs".to_string(),
        "Ticket in a pull request", "What a request's description says of its tickets: fixes (the tracker may close them when it is merged), refs, or none. Asked each time; this is the first choice.",
        [Global, Space, Team, Project];
    /// Both of a pair hold each other's key: written so, read as linked when either does.
    linked: Vec<String> = Vec::new(),
        "Linked projects", "Projects this one works with: their agents and this one's ask each other's agents and propose tasks there, each task asked of you.",
        [Project];
    linked_declined: bool = false,
        "Other projects kept from agents", "An agent here asked which other projects it may work with, and you kept them apart: it is not asked again. One named to it can still be asked for.",
        [Project];
    space_linked: bool = false,
        "Projects work together", "Every project of this space, those added later too, is linked with the others: their agents ask each other's agents and propose tasks there, each task asked of you.",
        [Space];
    about: String = String::new(),
        "About, for agents", "What agents of linked projects are told of this one when they ask which they may work with: what it is, what is where.",
        [Team, Project];
}

/// What applies to a project: its values and where each came from, and
/// its integrations, each with the layer that added it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Resolved {
    pub values: Values,
    pub from: Sources,
    pub integrations: Vec<(Entry, Layer)>,
    /// Snippets of prompts, each with the layer that gave its text.
    pub prompts: Vec<(Snippet, Layer)>,
    /// Entries left out, and why: shown, never a reason to stop.
    pub errors: Vec<String>,
    /// Which files are tests' and translations', by `values.tests`, `values.translations` and the built-in rules.
    pub kinds: std::sync::Arc<crate::file_kinds::FileKinds>,
}

/// The layers of a project, the least specific first; a project in no
/// space sees Global and its own alone.
pub fn resolve(global: &Overrides, space: Option<&Overrides>, team: Option<&Overrides>, project: &Overrides) -> Resolved {
    let mut resolved = Resolved::default();
    let layers = [(Layer::Global, Some(global)), (Layer::Space, space), (Layer::Team, team), (Layer::Project, Some(project))];
    for (layer, overrides) in layers {
        let Some(overrides) = overrides else { continue };
        overrides.apply(layer, &mut resolved.values, &mut resolved.from);
        for entry in &overrides.integrations {
            merge_entry(&mut resolved.integrations, &mut resolved.errors, entry, layer);
        }
        for snippet in overrides.prompts.iter().filter(|s| !s.id.trim().is_empty()) {
            resolved.prompts.retain(|(s, _)| s.id != snippet.id);
            if !snippet.text.trim().is_empty() {
                resolved.prompts.push((snippet.clone(), layer));
            }
        }
    }
    resolved.integrations.retain(|(entry, _)| !entry.disabled);
    resolved.kinds = std::sync::Arc::new(crate::file_kinds::FileKinds::new(&resolved.values.tests, &resolved.values.translations));
    resolved
}

/// A project's integrations alone, merged as `resolve` merges them: none of its values, prompts or file kinds.
pub fn integrations_of(global: &[Entry], space: Option<&Overrides>, team: Option<&Overrides>, project: &Overrides) -> Vec<(Entry, Layer)> {
    let (mut integrations, mut errors) = (Vec::new(), Vec::new());
    let layers = [(Layer::Global, Some(global)), (Layer::Space, space.map(|o| o.integrations.as_slice())), (Layer::Team, team.map(|o| o.integrations.as_slice())), (Layer::Project, Some(project.integrations.as_slice()))];
    for (layer, entries) in layers {
        for entry in entries.into_iter().flatten() {
            merge_entry(&mut integrations, &mut errors, entry, layer);
        }
    }
    integrations.retain(|(entry, _)| !entry.disabled);
    integrations
}

fn merge_entry(integrations: &mut Vec<(Entry, Layer)>, errors: &mut Vec<String>, entry: &Entry, layer: Layer) {
    if entry.id.trim().is_empty() {
        errors.push(format!("An integration without an id ({}) is left out.", layer.label()));
        return;
    }
    if let Some((known, _)) = integrations.iter_mut().find(|(e, _)| e.id == entry.id) {
        known.over(entry);
        known.disabled = entry.disabled;
        return;
    }
    if entry.disabled {
        return;
    }
    let given = |s: &Option<String>| s.as_deref().is_some_and(|s| !s.trim().is_empty());
    if !given(&entry.kind) || !given(&entry.url) {
        errors.push(format!("Integration \"{}\" ({}) needs a kind and a url to be added; it is left out.", entry.id, layer.label()));
        return;
    }
    integrations.push((entry.clone(), layer));
}

/// The Global layer: what Settings hold of the layered settings.
pub fn global_layer(settings: &crate::state::Settings) -> Overrides {
    Overrides {
        agent: Some(settings.default_agent.clone()),
        worktrees_dir: Some(settings.worktrees_dir.clone()),
        pull_requests: Some(settings.pr_status),
        remote_browser: Some(settings.remote_browser),
        integrations: settings.integrations.clone(),
        prompts: settings.prompts.clone(),
        // Empty: the default, not set here.
        branch: Some(settings.branch_template.clone()).filter(|t| !t.trim().is_empty()),
        pr_title: Some(settings.pr_title.clone()).filter(|t| !t.trim().is_empty()),
        closes: Some(settings.pr_closes.clone()).filter(|t| !t.trim().is_empty()),
        stand_hosts: Some(settings.stand_hosts.clone()).filter(|t| !t.trim().is_empty()),
        links_open_in: Some(settings.links_open_in.clone()).filter(|t| !t.trim().is_empty()),
        review: Some(settings.review_method.clone()).filter(|t| !t.trim().is_empty()),
        tests: Some(settings.test_files.clone()).filter(|t| !t.is_empty()),
        translations: Some(settings.translation_files.clone()).filter(|t| !t.is_empty()),
        ..Default::default()
    }
}

/// Puts what a layer sets into Settings, where Global keeps it: a space's
/// settings moved there when the space goes.
pub fn into_global(overrides: &Overrides, settings: &mut crate::state::Settings) {
    if let Some(agent) = &overrides.agent {
        settings.default_agent = agent.clone();
    }
    if let Some(dir) = &overrides.worktrees_dir {
        settings.worktrees_dir = dir.clone();
    }
    if let Some(on) = overrides.pull_requests {
        settings.pr_status = on;
    }
    if let Some(on) = overrides.remote_browser {
        settings.remote_browser = on;
    }
    if let Some(t) = &overrides.branch {
        settings.branch_template = t.clone();
    }
    if let Some(t) = &overrides.pr_title {
        settings.pr_title = t.clone();
    }
    if let Some(t) = &overrides.closes {
        settings.pr_closes = t.clone();
    }
    if let Some(t) = &overrides.stand_hosts {
        settings.stand_hosts = t.clone();
    }
    if let Some(t) = &overrides.links_open_in {
        settings.links_open_in = t.clone();
    }
    if let Some(t) = &overrides.review {
        settings.review_method = t.clone();
    }
    if let Some(t) = &overrides.tests {
        settings.test_files = t.clone();
    }
    if let Some(t) = &overrides.translations {
        settings.translation_files = t.clone();
    }
    for entry in &overrides.integrations {
        match settings.integrations.iter_mut().find(|e| e.id == entry.id) {
            Some(known) => *known = entry.clone(),
            None => settings.integrations.push(entry.clone()),
        }
    }
    // A snippet the space turned off (no text) was off there only: the one of Settings stays.
    for snippet in overrides.prompts.iter().filter(|s| !s.text.is_empty()) {
        put_snippet(&mut settings.prompts, snippet.clone());
    }
}

/// A snippet into a layer's list: one of its id replaced.
pub fn put_snippet(list: &mut Vec<Snippet>, snippet: Snippet) {
    match list.iter_mut().find(|s| s.id == snippet.id) {
        Some(known) => *known = snippet,
        None => list.push(snippet),
    }
}

/// An id for a new snippet out of `name`, none of `taken`.
pub fn new_snippet_id(name: &str, taken: &[&str]) -> String {
    let base = if name.trim().is_empty() { "snippet".to_string() } else { name.trim().to_string() };
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id.as_str()) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// A `.ideae.toml` with the snippet `id` set in its `[prompts]`, the rest
/// of the file as it was.
pub fn with_team_snippet(text: &str, id: &str, body: &str) -> Result<String, String> {
    let mut doc = text.parse::<toml_edit::DocumentMut>().map_err(|e| format!("{}: {e}", crate::services::FILE))?;
    if !doc.contains_key("prompts") {
        doc.insert("prompts", toml_edit::Item::Table(toml_edit::Table::new()));
    }
    let table = doc["prompts"].as_table_mut().ok_or_else(|| format!("{}: [prompts] is not a table", crate::services::FILE))?;
    table[id] = toml_edit::value(body);
    Ok(doc.to_string())
}

/// The team's layer out of a `.ideae.toml`: `[project]` and
/// `[integrations.<id>]`, what a team may set and no more.
pub fn team_layer(text: &str) -> Result<Overrides, String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct File {
        project: Overrides,
        integrations: std::collections::BTreeMap<String, Entry>,
        prompts: std::collections::BTreeMap<String, String>,
    }
    let file: File = toml::from_str(text).map_err(|e| format!("{}: {e}", crate::services::FILE))?;
    let mut layer = file.project.allowed_in(Layer::Team);
    layer.integrations = file
        .integrations
        .into_iter()
        .map(|(id, mut entry)| {
            entry.id = id;
            // Whose token, and for where: yours to say, not the file's.
            (entry.auth, entry.account, entry.bound, entry.agent_read) = (None, None, None, None);
            entry
        })
        .collect();
    layer.prompts = file.prompts.into_iter().map(|(id, text)| Snippet { id, text }).collect();
    Ok(layer)
}

/// What changed for a project between two resolutions, as told when it
/// moves to another space: each setting whose value is not what it was,
/// and the integrations it lost and got.
pub fn changes(before: &Resolved, after: &Resolved, describe: impl Fn(&str, &Values) -> String) -> Vec<String> {
    let mut told = Vec::new();
    for field in FIELDS {
        let (was, is) = (describe(field.id, &before.values), describe(field.id, &after.values));
        if was != is {
            told.push(format!("{}: {is} (was {was})", field.title));
        }
    }
    let ids = |r: &Resolved| r.integrations.iter().map(|(e, _)| e.id.clone()).collect::<std::collections::BTreeSet<_>>();
    let (had, has) = (ids(before), ids(after));
    let lost: Vec<String> = had.difference(&has).cloned().collect();
    let got: Vec<String> = has.difference(&had).cloned().collect();
    if !lost.is_empty() {
        told.push(format!("Loses: {}", lost.join(", ")));
    }
    if !got.is_empty() {
        told.push(format!("Gets: {}", got.join(", ")));
    }
    told
}

// ---------------------------------------------------------------- what applies where

/// Each project's resolution, set by the window when it changes, read from
/// any thread or view by a task's root (a task view's request, its commit box).
static PROJECTS: std::sync::RwLock<Option<std::collections::HashMap<std::path::PathBuf, std::sync::Arc<Resolved>>>> = std::sync::RwLock::new(None);

pub fn set_project(project: &std::path::Path, resolved: std::sync::Arc<Resolved>) {
    PROJECTS.write().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert(project.to_path_buf(), resolved);
}

/// What applies to the project a task's root is of; the defaults when none is known.
pub fn of_root(root: &std::path::Path) -> std::sync::Arc<Resolved> {
    let project = crate::project_config::project_of(root);
    PROJECTS.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|all| all.get(&project).or_else(|| all.get(root)).cloned()).unwrap_or_default()
}

/// The title of a task's request: the template with its key and the title
/// the commits give; as it is when that title has the key already.
pub fn request_title(template: &str, key: &str, title: &str) -> String {
    if key.is_empty() || title.contains(key) {
        return title.to_string();
    }
    let template = if template.contains("{title}") { template } else { DEFAULT_PR_TITLE };
    template.replace("{key}", key).replace("{title}", title).trim().to_string()
}

// ---------------------------------------------------------------- the state of before

/// A project's settings as `state.json` had them before layers, in fields
/// of their own. Read into its `Overrides`, and written back from them so
/// that an older build reads what it wrote.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct OldFields {
    pub agent: Option<String>,
    pub base: String,
    pub worktrees: String,
    pub lsp_off: bool,
    pub pr_off: bool,
    pub check_to_agent: u32,
}

impl OldFields {
    pub fn from_overrides(o: &Overrides) -> Self {
        Self {
            agent: o.agent.clone(),
            base: o.base.clone().unwrap_or_default(),
            worktrees: o.worktrees.clone().unwrap_or_default(),
            lsp_off: o.language_servers == Some(false),
            pr_off: o.pull_requests == Some(false),
            check_to_agent: o.check_to_agent.unwrap_or(0),
        }
    }

    /// Takes into `o` what the old fields say otherwise than `o` would
    /// have written them: an older build changed them since.
    pub fn reconcile(&self, o: &mut Overrides) {
        let written = Self::from_overrides(o);
        if written.agent != self.agent {
            o.agent = self.agent.clone();
        }
        if written.base != self.base {
            o.base = Some(self.base.clone()).filter(|b| !b.is_empty());
        }
        if written.worktrees != self.worktrees {
            o.worktrees = Some(self.worktrees.clone()).filter(|w| !w.is_empty());
        }
        if written.lsp_off != self.lsp_off {
            o.language_servers = self.lsp_off.then_some(false);
        }
        if written.pr_off != self.pr_off {
            o.pull_requests = self.pr_off.then_some(false);
        }
        if written.check_to_agent != self.check_to_agent {
            o.check_to_agent = Some(self.check_to_agent).filter(|n| *n > 0);
        }
    }
}

/// A new id for a space: short, never one of `taken`.
pub fn new_space_id(taken: &[&str]) -> String {
    let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) as u64 ^ u64::from(std::process::id());
    loop {
        // xorshift: distinct enough for a handful of spaces.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let id = format!("s{:08x}", seed as u32);
        if !taken.contains(&id.as_str()) {
            return id;
        }
    }
}

/// A layer after an edit of it as it was (`opened`) into `draft`: the fields
/// the edit changed from the draft, the others as the layer is `now`, which
/// may have changed meanwhile (a link made from an agent's card).
pub fn merged(now: &Overrides, opened: &Overrides, draft: &Overrides) -> Overrides {
    use serde_json::{Map, Value};
    let as_map = |o: &Overrides| match serde_json::to_value(o) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    let (mut out, opened_map, draft_map) = (as_map(now), as_map(opened), as_map(draft));
    let keys: std::collections::BTreeSet<&String> = opened_map.keys().chain(draft_map.keys()).collect();
    for key in keys {
        if opened_map.get(key) != draft_map.get(key) {
            match draft_map.get(key) {
                Some(value) => out.insert(key.clone(), value.clone()),
                None => out.remove(key),
            };
        }
    }
    serde_json::from_value(Value::Object(out)).unwrap_or_else(|_| draft.clone())
}

/// How two projects are linked for their agents.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Linked {
    /// Linked by name: either holds the other's key.
    Pair,
    /// Both are in a space that links all of its projects.
    Space,
}

/// A project as links read it: its key (its path), its space's id, its own layer.
pub type LinkSide<'a> = (&'a str, Option<&'a str>, &'a Overrides);

/// Whether `a` and `b` are linked, and how; `space_links` says whether a space (by id) links all of its projects.
pub fn linked(a: LinkSide, b: LinkSide, space_links: impl Fn(&str) -> bool) -> Option<Linked> {
    let names = |o: &Overrides, key: &str| o.linked.as_ref().is_some_and(|l| l.iter().any(|k| k == key));
    if a.0 != b.0 && (names(a.2, b.0) || names(b.2, a.0)) {
        return Some(Linked::Pair);
    }
    match (a.1, b.1) {
        (Some(x), Some(y)) if x == y && a.0 != b.0 && space_links(x) => Some(Linked::Space),
        _ => None,
    }
}

/// `a` (key `a_key`) and `b` linked both ways; neither keeps other projects from its agents any more.
pub fn link(a: &mut Overrides, a_key: &str, b: &mut Overrides, b_key: &str) {
    for (own, other) in [(a, b_key), (b, a_key)] {
        let list = own.linked.get_or_insert_with(Vec::new);
        if !list.iter().any(|k| k == other) {
            list.push(other.to_string());
        }
        own.linked_declined = None;
    }
}

/// Their link by name undone, both ways; a space's is the space's.
pub fn unlink(a: &mut Overrides, a_key: &str, b: &mut Overrides, b_key: &str) {
    for (own, other) in [(a, b_key), (b, a_key)] {
        if let Some(list) = own.linked.as_mut() {
            list.retain(|k| k != other);
            if list.is_empty() {
                own.linked = None;
            }
        }
    }
}

#[cfg(test)]
mod tests;
