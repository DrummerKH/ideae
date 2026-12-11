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
    closes: String = "refs".to_string(),
        "Ticket in a pull request", "What a request's description says of its tickets: fixes (the tracker may close them when it is merged), refs, or none. Asked each time; this is the first choice.",
        [Global, Space, Team, Project];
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
    /// Which files are tests', by `values.tests` and the built-in rules.
    pub tests: std::sync::Arc<crate::test_files::TestFiles>,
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
            merge_entry(&mut resolved, entry, layer);
        }
        for snippet in overrides.prompts.iter().filter(|s| !s.id.trim().is_empty()) {
            resolved.prompts.retain(|(s, _)| s.id != snippet.id);
            if !snippet.text.trim().is_empty() {
                resolved.prompts.push((snippet.clone(), layer));
            }
        }
    }
    resolved.integrations.retain(|(entry, _)| !entry.disabled);
    resolved.tests = std::sync::Arc::new(crate::test_files::TestFiles::new(&resolved.values.tests));
    resolved
}

fn merge_entry(resolved: &mut Resolved, entry: &Entry, layer: Layer) {
    if entry.id.trim().is_empty() {
        resolved.errors.push(format!("An integration without an id ({}) is left out.", layer.label()));
        return;
    }
    if let Some((known, _)) = resolved.integrations.iter_mut().find(|(e, _)| e.id == entry.id) {
        known.over(entry);
        known.disabled = entry.disabled;
        return;
    }
    if entry.disabled {
        return;
    }
    let given = |s: &Option<String>| s.as_deref().is_some_and(|s| !s.trim().is_empty());
    if !given(&entry.kind) || !given(&entry.url) {
        resolved.errors.push(format!("Integration \"{}\" ({}) needs a kind and a url to be added; it is left out.", entry.id, layer.label()));
        return;
    }
    resolved.integrations.push((entry.clone(), layer));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A space's snippets moved to Settings as it goes: its own kept, one it
    /// turned off not turned off for every project.
    #[test]
    fn a_space_s_snippets_go_to_settings_not_its_turning_off() {
        let snippet = |id: &str, text: &str| Snippet { id: id.into(), text: text.into() };
        let mut settings = crate::state::Settings { prompts: vec![snippet("review", "Review it")], ..Default::default() };
        let space = Overrides { prompts: vec![snippet("review", ""), snippet("ship", "Ship it")], ..Default::default() };
        into_global(&space, &mut settings);
        assert_eq!(settings.prompts, [snippet("review", "Review it"), snippet("ship", "Ship it")]);
    }

    fn entry(id: &str, kind: Option<&str>, url: Option<&str>) -> Entry {
        Entry { id: id.into(), kind: kind.map(Into::into), url: url.map(Into::into), ..Default::default() }
    }

    /// Chrome reached from another machine is yours to allow, for a space
    /// or a project of yours alone: a team's file can neither allow nor forbid it.
    #[test]
    fn a_team_never_says_whether_its_agents_drive_chrome_here() {
        let global = Overrides { remote_browser: Some(false), ..Default::default() };
        let team = Overrides { remote_browser: Some(true), ..Default::default() }.allowed_in(Layer::Team);
        assert_eq!(team.remote_browser, None, "a team's file cannot hold it");
        let mine = Overrides { remote_browser: Some(true), ..Default::default() };
        let resolved = resolve(&global, None, Some(&team), &mine);
        assert!(resolved.values.remote_browser);
        assert_eq!(resolved.from.remote_browser, Layer::Project);
        let space = Overrides { remote_browser: Some(true), ..Default::default() };
        let by_space = resolve(&global, Some(&space), None, &Overrides::default());
        assert!(by_space.values.remote_browser && by_space.from.remote_browser == Layer::Space);
        assert!(!resolve(&global, None, None, &Overrides::default()).values.remote_browser, "off unless allowed");
    }

    #[test]
    fn the_most_specific_layer_that_sets_a_value_wins() {
        let global = Overrides { agent: Some("claude".into()), pull_requests: Some(true), ..Default::default() };
        let space = Overrides { agent: Some("codex".into()), language_servers: Some(false), ..Default::default() };
        let project = Overrides { language_servers: Some(true), ..Default::default() };
        let r = resolve(&global, Some(&space), None, &project);
        assert_eq!((r.values.agent.as_str(), r.from.agent), ("codex", Layer::Space));
        assert_eq!((r.values.language_servers, r.from.language_servers), (true, Layer::Project));
        assert_eq!((r.values.pull_requests, r.from.pull_requests), (true, Layer::Global));
        assert_eq!((r.values.check_to_agent, r.from.check_to_agent), (0, Layer::Default));
        // In no space: Global and its own alone.
        let alone = resolve(&global, None, None, &project);
        assert_eq!((alone.values.agent.as_str(), alone.from.agent), ("claude", Layer::Global));
    }

    /// A team's own rules of what a test is, from its .ideae.toml, go to every place that asks; a project's own
    /// take their place.
    #[test]
    fn a_team_names_its_tests() {
        let team = team_layer("[project]\ntests = [\"qa/**\", \"**/*.t\"]\n").unwrap();
        let resolved = resolve(&Overrides::default(), None, Some(&team), &Overrides::default());
        assert_eq!((resolved.values.tests.len(), resolved.from.tests), (2, Layer::Team));
        assert!(resolved.tests.is_test("qa/smoke.sh") && resolved.tests.is_test("lib/a.t") && resolved.tests.is_test("tests/a.rs"));
        assert!(!resolved.tests.is_test("src/a.rs"));
        let own = Overrides { tests: Some(vec!["integration/**".into()]), ..Default::default() };
        let resolved = resolve(&Overrides::default(), None, Some(&team), &own);
        assert!(resolved.tests.is_test("integration/a.go") && !resolved.tests.is_test("qa/smoke.sh"));
    }

    #[test]
    fn a_layer_sets_only_what_it_may() {
        // A team's file choosing the agent, or a space the base branch: not theirs to choose.
        let team = Overrides { agent: Some("codex".into()), base: Some("develop".into()), ..Default::default() };
        let space = Overrides { base: Some("main".into()), ..Default::default() };
        let r = resolve(&Overrides::default(), Some(&space), Some(&team), &Overrides::default());
        assert_eq!((r.values.agent.as_str(), r.from.agent), ("", Layer::Default));
        assert_eq!((r.values.base.as_str(), r.from.base), ("develop", Layer::Team));
        let mine = Overrides { base: Some("release".into()), ..Default::default() };
        assert_eq!(resolve(&Overrides::default(), None, Some(&team), &mine).values.base, "release", "yours over the team's");
        assert_eq!(team.clone().allowed_in(Layer::Team), Overrides { base: Some("develop".into()), ..Default::default() });
    }

    #[test]
    fn a_list_is_put_together_by_id() {
        let global = Overrides { integrations: vec![entry("acme", Some("jira"), Some("https://acme.example.atlassian.net"))], ..Default::default() };
        let space = Overrides {
            integrations: vec![
                Entry { id: "acme".into(), keys: Some(vec!["DEV".into()]), ..Default::default() },
                entry("gl", Some("gitlab"), Some("https://gitlab.example.com")),
                // An unknown id without what it is: told, left out.
                entry("half", Some("jira"), None),
            ],
            ..Default::default()
        };
        let project = Overrides { integrations: vec![Entry { id: "gl".into(), disabled: true, ..Default::default() }], ..Default::default() };
        let r = resolve(&global, Some(&space), None, &project);
        assert_eq!(r.integrations.len(), 1, "gl is turned off in the project");
        let (acme, from) = &r.integrations[0];
        assert_eq!((acme.keys.clone(), acme.url.as_deref(), *from), (Some(vec!["DEV".to_string()]), Some("https://acme.example.atlassian.net"), Layer::Global));
        assert_eq!(r.errors.len(), 1);
        assert!(r.errors[0].contains("half"));
        // Turned off where it is added: as if it were not.
        let off = Overrides { integrations: vec![Entry { disabled: true, ..entry("x", Some("jira"), Some("https://x.example.com")) }], ..Default::default() };
        assert!(resolve(&off, None, None, &Overrides::default()).integrations.is_empty());
        // Turned off above, on again below.
        let again = Overrides { integrations: vec![Entry { id: "gl".into(), ..Default::default() }], ..Default::default() };
        let mut space_only = space.clone();
        space_only.integrations.retain(|e| e.id == "gl");
        let r = resolve(&Overrides::default(), Some(&space_only), Some(&project), &again);
        assert_eq!(r.integrations.iter().map(|(e, _)| e.id.as_str()).collect::<Vec<_>>(), ["gl"]);
    }

    /// How to review in Settings is the Global layer's; a space's goes there as the space goes.
    #[test]
    fn how_to_review_is_settings_too() {
        let settings = crate::state::Settings { review_method: "skill:team-review".into(), ..Default::default() };
        assert_eq!(super::global_layer(&settings).review.as_deref(), Some("skill:team-review"));
        assert_eq!(super::global_layer(&crate::state::Settings::default()).review, None, "empty: not set there");
        let mut moved = crate::state::Settings::default();
        super::into_global(&super::Overrides { review: Some("Our checklist".into()), ..Default::default() }, &mut moved);
        assert_eq!(moved.review_method, "Our checklist", "a space's moved to Settings as it goes");
    }

    #[test]
    fn a_review_before_a_push_of_before_is_review_steps_before_a_push() {
        let read = |json: &str| serde_json::from_str::<Overrides>(json).unwrap().review_steps;
        assert_eq!(read(r#"{"review_before_push":true}"#).as_deref(), Some("push"));
        assert_eq!(read(r#"{"review_before_push":false}"#).as_deref(), Some("off"));
        assert_eq!(read(r#"{"review_steps":"step"}"#).as_deref(), Some("step"));
        assert_eq!(read("{}"), None);
        assert_eq!(team_layer("[project]\nreview_before_push = true\n").unwrap().review_steps.as_deref(), Some("push"));
        let written = serde_json::to_string(&Overrides { review_steps: Some("turn".into()), ..Default::default() }).unwrap();
        assert_eq!(written, r#"{"review_steps":"turn"}"#);
        assert_eq!(Values::default().review_steps, "off", "reviews cost: none unless asked");
    }

    #[test]
    fn the_team_file_sets_what_a_team_may() {
        let text = r#"
[task]
check = "cargo test"

[project]
base = "develop"
agent = "codex"
stand_hosts = "*.example.com"

[integrations.acme]
kind = "jira"
url = "https://example.atlassian.net"
keys = ["DEV"]
"#;
        let layer = team_layer(text).unwrap();
        assert_eq!(layer.base.as_deref(), Some("develop"));
        assert_eq!(layer.agent, None, "whose agent runs is not the team's to say");
        assert_eq!(layer.stand_hosts, None, "a repository's file names no site a new task's browser is signed in to");
        assert_eq!(layer.integrations, vec![Entry { keys: Some(vec!["DEV".into()]), ..entry("acme", Some("jira"), Some("https://example.atlassian.net")) }]);
        assert_eq!(team_layer("[task]\ncheck = \"x\"\n").unwrap(), Overrides::default());
        assert!(team_layer("[project\n").is_err());
    }

    /// Snippets by id from every layer, a team's from `[prompts]` in its
    /// file; a layer's text over the one under it, empty text one taken out.
    #[test]
    fn snippets_are_put_together_by_id() {
        let snippet = |id: &str, text: &str| Snippet { id: id.into(), text: text.into() };
        let team = team_layer("[prompts]\nreview = \"Review $1 as the team does\"\nnotes = \"Write the release notes\"\n").unwrap();
        assert_eq!(team.prompts, [snippet("notes", "Write the release notes"), snippet("review", "Review $1 as the team does")]);
        let global = Overrides { prompts: vec![snippet("tests", "Write tests first"), snippet("review", "Review $1")], ..Default::default() };
        let mine = Overrides { prompts: vec![snippet("notes", "")], ..Default::default() };
        let r = resolve(&global, None, Some(&team), &mine);
        let got: Vec<(&str, &str, Layer)> = r.prompts.iter().map(|(s, l)| (s.id.as_str(), s.text.as_str(), *l)).collect();
        assert_eq!(got, [("tests", "Write tests first", Layer::Global), ("review", "Review $1 as the team does", Layer::Team)]);
        let file = with_team_snippet("[task]\ncheck = \"x\" # kept\n", "fix", "Fix \"$1\"\nthen test").unwrap();
        assert!(file.starts_with("[task]\ncheck = \"x\" # kept\n"), "{file}");
        assert_eq!(team_layer(&file).unwrap().prompts, [snippet("fix", "Fix \"$1\"\nthen test")]);
        assert_eq!(new_snippet_id("fix", &["fix", "fix-2"]), "fix-3");
    }

    #[test]
    fn the_old_fields_are_read_and_written_back() {
        // A state of before layers: its fields become the project's layer.
        let old = OldFields { agent: Some("codex".into()), base: "develop".into(), worktrees: String::new(), lsp_off: true, pr_off: false, check_to_agent: 2 };
        let mut o = Overrides::default();
        old.reconcile(&mut o);
        assert_eq!(o, Overrides { agent: Some("codex".into()), base: Some("develop".into()), language_servers: Some(false), check_to_agent: Some(2), ..Default::default() });
        assert_eq!(OldFields::from_overrides(&o), old, "written back as they were read");
        // An older build turned language servers on again and changed nothing else: only that is taken.
        let changed = OldFields { lsp_off: false, ..old.clone() };
        let mut kept = Overrides { pull_requests: Some(true), ..o.clone() };
        changed.reconcile(&mut kept);
        assert_eq!(kept, Overrides { language_servers: None, pull_requests: Some(true), ..o });
    }

    #[test]
    fn a_move_tells_what_changes() {
        let work = Overrides { agent: Some("codex".into()), integrations: vec![entry("acme", Some("jira"), Some("https://a.example.com"))], ..Default::default() };
        let home = Overrides { integrations: vec![entry("lin", Some("linear"), Some("https://linear.app/x"))], ..Default::default() };
        let global = Overrides { agent: Some("claude".into()), ..Default::default() };
        let (before, after) = (resolve(&global, Some(&work), None, &Overrides::default()), resolve(&global, Some(&home), None, &Overrides::default()));
        let told = changes(&before, &after, |id, v| match id {
            "agent" => v.agent.clone(),
            _ => String::new(),
        });
        assert_eq!(told, ["Default agent: claude (was codex)", "Loses: acme", "Gets: lin"]);
    }

    #[test]
    fn a_request_s_title_has_its_key() {
        assert_eq!(request_title(DEFAULT_PR_TITLE, "DEV-1", "Fix the login"), "DEV-1 Fix the login");
        assert_eq!(request_title("[{key}] {title}", "DEV-1", "Fix"), "[DEV-1] Fix");
        assert_eq!(request_title(DEFAULT_PR_TITLE, "DEV-1", "DEV-1 Fix"), "DEV-1 Fix", "once");
        assert_eq!(request_title("{key}", "DEV-1", "Fix"), "DEV-1 Fix", "no {{title}}: the default");
        assert_eq!(request_title(DEFAULT_PR_TITLE, "", "Fix"), "Fix");
    }

    #[test]
    fn space_ids_differ() {
        let a = new_space_id(&[]);
        let b = new_space_id(&[&a]);
        assert_ne!(a, b);
        assert!(a.starts_with('s') && a.len() == 9);
    }
}
