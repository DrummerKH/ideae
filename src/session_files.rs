//! Where a project's agents' past sessions are, for Insights: Claude Code's
//! transcripts of its folders and their subagents', Codex's rollouts that
//! ran there, its tasks' chats, its questions' (apart), and what archived
//! tasks keep of theirs; the skills offered to its agents and the rules
//! they are given. Once a project, the prompts of those sessions go to the
//! store of what you repeat (prompts.rs), as hashes only. No gpui; nothing
//! here is for the UI thread but [`Wanted::new`] and [`backfill_due`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ideae_core::sessions::{self, Finding, Kind, Of, Skill, Transcript};

use crate::agents::Profile;
use crate::state::{AgentSession, QuestionState};

/// Transcripts read at most: the latest.
const MOST: usize = 400;
/// Codex rollouts looked into for the folder they ran in: the latest.
const ROLLOUTS: usize = 1500;

/// A task's sessions, as the window knows them.
#[derive(Clone, Debug, Default)]
pub struct TaskSessions {
    pub path: PathBuf,
    pub sessions: Vec<AgentSession>,
    pub questions: Vec<QuestionState>,
    /// What you repeat counts it by: variants of one task are one.
    pub key: String,
}

/// What finding a project's sessions takes: taken on the UI thread, looked
/// for in the background.
#[derive(Clone, Debug, Default)]
pub struct Wanted {
    pub project: PathBuf,
    pub tasks: Vec<TaskSessions>,
    pub profiles: Vec<Profile>,
    pub archive_root: PathBuf,
    /// What ideae put in agents' input (tasks' first prompts): not yours.
    pub put: Vec<String>,
}

impl Wanted {
    pub fn new(project: &Path, tasks: Vec<TaskSessions>, put: Vec<String>) -> Self {
        let profiles = crate::state::with_settings(|s| s.agents.clone());
        Wanted { project: project.to_path_buf(), tasks, profiles, archive_root: crate::archive::root(), put }
    }

    fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Claude Code's folders of every profile that runs it (GLM's too), and
    /// the default one.
    fn claude_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> =
            self.profiles.iter().filter(|p| matches!(p.kind, crate::agents::Kind::Claude | crate::agents::Kind::Glm)).filter_map(crate::agents::claude::config_dir).collect();
        dirs.extend(crate::agents::claude::config_dir(&Profile::claude_code()));
        dirs.sort();
        dirs.dedup();
        dirs
    }

    fn codex_homes(&self) -> Vec<PathBuf> {
        let mut homes: Vec<PathBuf> = self.profiles.iter().filter(|p| p.kind == crate::agents::Kind::Codex).filter_map(crate::agents::codex::home).collect();
        homes.extend(crate::agents::codex::home(&Profile { kind: crate::agents::Kind::Codex, ..Profile::default() }));
        homes.sort();
        homes.dedup();
        homes
    }

    /// A folder agents of the project work in: the checkout, a task's
    /// worktree, a worktree beside it of a task gone.
    fn owns(&self, cwd: &Path) -> bool {
        let beside = PathBuf::from(format!("{}.worktrees", self.project.display()));
        cwd.starts_with(&self.project) || cwd.starts_with(&beside) || self.tasks.iter().any(|t| cwd.starts_with(&t.path))
    }

    /// The sessions of the project's questions, now and before.
    fn question_ids(&self) -> BTreeSet<String> {
        self.tasks.iter().flat_map(|t| &t.questions).flat_map(|q| q.session.iter().chain(&q.before)).cloned().collect()
    }
}

/// Where a project's index and the findings you hid are kept.
pub fn files_of(project: &Path) -> (PathBuf, PathBuf) {
    let name = format!("{:016x}", sessions::hash(project.to_string_lossy().as_bytes()));
    let dir = crate::state::state_dir().join("insights");
    (dir.join(format!("{name}.idx")), dir.join(format!("{name}.hidden")))
}

fn mtime(path: &Path) -> u64 {
    std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

fn jsonl_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl") && p.is_file()).collect()
}

/// Every one of these sessions has a transcript among those found.
fn all_found(ids: &[Option<&String>], found: &BTreeMap<PathBuf, Transcript>) -> bool {
    !ids.is_empty() && ids.iter().all(|id| id.is_some_and(|id| found.keys().any(|p| p.file_stem().is_some_and(|s| s.to_string_lossy().ends_with(id.as_str())))))
}

/// The project's transcripts of every agent, the latest [`MOST`].
pub fn find(w: &Wanted) -> Vec<Transcript> {
    let mut found: BTreeMap<PathBuf, Transcript> = BTreeMap::new();
    fn add(found: &mut BTreeMap<PathBuf, Transcript>, t: Transcript) {
        found.entry(t.path.clone()).or_insert(t);
    }
    let questions = w.question_ids();
    let of = |id: &str| if questions.contains(id) { Of::Question } else { Of::Main };
    // Claude Code: a folder by working directory, a subagent's under its session's.
    let names: BTreeSet<String> = w.tasks.iter().map(|t| t.path.as_path()).chain([w.project.as_path()]).map(crate::agents::claude::project_dir).collect();
    let beside = format!("{}-worktrees-", crate::agents::claude::project_dir(&w.project));
    for config in w.claude_dirs() {
        for dir in std::fs::read_dir(config.join("projects")).into_iter().flatten().flatten() {
            let name = dir.file_name().to_string_lossy().into_owned();
            if !names.contains(&name) && !name.starts_with(&beside) {
                continue;
            }
            for file in jsonl_in(&dir.path()) {
                let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                for sub in jsonl_in(&dir.path().join(&stem).join("subagents")) {
                    add(&mut found, Transcript::new(sub, Kind::Claude, Of::Subagent));
                }
                add(&mut found, Transcript::new(file, Kind::Claude, of(&stem)));
            }
        }
    }
    // Codex: rollouts by day, each saying where it ran.
    for home in w.codex_homes() {
        for path in rollouts(&home.join("sessions")) {
            let Some(cwd) = rollout_cwd(&path) else { continue };
            if !w.owns(Path::new(&cwd)) {
                continue;
            }
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let question = questions.iter().any(|id| stem.ends_with(id.as_str()));
            add(&mut found, Transcript::new(path, Kind::Codex, if question { Of::Question } else { Of::Main }));
        }
    }
    // Sessions the tasks know of, wherever their agent keeps them.
    for t in &w.tasks {
        for s in &t.sessions {
            let Some(profile) = w.profile(&s.profile).filter(|p| !p.acp) else { continue };
            let kind = match profile.kind {
                crate::agents::Kind::Claude | crate::agents::Kind::Glm => Kind::Claude,
                crate::agents::Kind::Codex => Kind::Codex,
                _ => continue,
            };
            let Some(id) = s.id.as_deref() else { continue };
            if let Some(path) = profile.adapter().transcript(profile, &t.path, Some(id)).filter(|p| p.file_stem().is_some_and(|s| s.to_string_lossy().ends_with(id))) {
                add(&mut found, Transcript::new(path, kind, Of::Main));
            }
        }
        // Chats: the task's own, and each question's beside it. Not one
        // whose agent kept all of its sessions in transcripts read above
        // (Claude Code, Codex behind an adapter): counted twice.
        let kept = |ids: Vec<Option<&String>>| all_found(&ids, &found);
        let own_kept = kept(t.sessions.iter().filter(|s| w.profile(&s.profile).is_some_and(|p| p.acp)).map(|s| s.id.as_ref()).collect());
        let kept: Vec<bool> = t.questions.iter().map(|q| kept(q.session.iter().chain(&q.before).map(Some).collect())).collect();
        let chat = crate::acp::journal_found(&t.path, None);
        if !own_kept && chat.is_file() {
            add(&mut found, Transcript { cwd: Some(t.path.clone()), ..Transcript::new(chat, Kind::Acp, Of::Main) });
        }
        for (q, _) in t.questions.iter().zip(kept).filter(|(_, kept)| !kept) {
            let chat = crate::acp::journal_found(&t.path, Some(&format!("q-{}", q.id)));
            if chat.is_file() {
                add(&mut found, Transcript { cwd: Some(t.path.clone()), ..Transcript::new(chat, Kind::Acp, Of::Question) });
            }
        }
    }
    for t in archived(w, &found) {
        add(&mut found, t);
    }
    let mut all: Vec<(u64, Transcript)> = found.into_values().map(|t| (mtime(&t.path), t)).collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter().take(MOST).map(|(_, t)| t).collect()
}

/// Codex's rollouts under `sessions/YYYY/MM/DD/`, the latest [`ROLLOUTS`].
fn rollouts(sessions: &Path) -> Vec<PathBuf> {
    let dirs = |p: &Path| -> Vec<PathBuf> { std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect() };
    let mut found: Vec<(u64, PathBuf)> = Vec::new();
    for year in dirs(sessions) {
        for month in dirs(&year) {
            for day in dirs(&month) {
                for file in jsonl_in(&day) {
                    if file.file_name().is_some_and(|n| n.to_string_lossy().starts_with("rollout-")) {
                        found.push((mtime(&file), file));
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().take(ROLLOUTS).map(|(_, p)| p).collect()
}

/// The folder a rollout ran in, as its first line says.
fn rollout_cwd(path: &Path) -> Option<String> {
    use std::io::{BufRead as _, Read as _};
    let file = std::fs::File::open(path).ok()?;
    let mut line = String::new();
    std::io::BufReader::new(file.take(1 << 18)).read_line(&mut line).ok()?;
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    v["payload"]["cwd"].as_str().or_else(|| v["cwd"].as_str()).map(str::to_string)
}

/// What the project's archived tasks keep of their sessions: the agent's
/// own files where they still are, else taken out of the archive once
/// (into `insights/archived/`, gone with the archive).
fn archived(w: &Wanted, found: &BTreeMap<PathBuf, Transcript>) -> Vec<Transcript> {
    // A folder per project: one project's read never clears another's.
    let cache = crate::state::state_dir().join("insights").join("archived").join(format!("{:016x}", sessions::hash(w.project.to_string_lossy().as_bytes())));
    let mut kept = BTreeSet::new();
    let mut out = Vec::new();
    for item in crate::archive::list(&w.archive_root).into_iter().filter(|a| a.meta.project == w.project && !crate::archive::is_stub(&a.file)) {
        let meta = &item.meta;
        let into = cache.join(format!("{:016x}", sessions::hash(item.file.to_string_lossy().as_bytes())));
        kept.insert(into.clone());
        let mut wanted: Vec<(Transcript, PathBuf)> = Vec::new();
        for (n, s) in meta.sessions.iter().enumerate() {
            let kind = match s.kind {
                crate::agents::Kind::Claude | crate::agents::Kind::Glm => Kind::Claude,
                crate::agents::Kind::Codex => Kind::Codex,
                _ => continue,
            };
            let profile = w.profile(&s.profile).cloned().unwrap_or_else(|| Profile { kind: s.kind, ..Profile::claude_code() });
            if profile.acp {
                continue;
            }
            let base = profile.adapter().session_base(&profile, &meta.worktree);
            for f in &s.files {
                let of = if f.contains("/subagents/") { Of::Subagent } else { Of::Main };
                let own = base.as_ref().map(|b| b.join(f));
                let taken = into.join("sessions").join(n.to_string()).join(f);
                wanted.push((Transcript::new(own.filter(|p| p.is_file()).unwrap_or_else(|| taken.clone()), kind, of), taken));
            }
        }
        let chat = crate::acp::journal_path(&meta.worktree);
        let chat_taken = into.join("chat.jsonl");
        let missing = wanted.iter().any(|(t, taken)| t.path == *taken) || !chat.is_file();
        let done = into.join(".done");
        if missing && !done.exists() {
            let _ = std::fs::remove_dir_all(&into);
            if crate::archive::extract_sessions(&item.file, &into).is_ok() {
                let _ = std::fs::write(&done, "");
            }
        }
        out.extend(wanted.into_iter().map(|(t, _)| t).filter(|t| t.path.is_file()));
        let chat = if chat.is_file() { chat } else { chat_taken };
        let chats: Vec<Option<&String>> = meta.sessions.iter().filter(|s| w.profile(&s.profile).is_some_and(|p| p.acp)).map(|s| s.id.as_ref()).collect();
        if !all_found(&chats, found) && chat.is_file() {
            out.push(Transcript { cwd: Some(meta.worktree.clone()), ..Transcript::new(chat, Kind::Acp, Of::Main) });
        }
    }
    // What was taken out of archives gone goes too.
    for dir in std::fs::read_dir(&cache).into_iter().flatten().flatten() {
        if !kept.contains(&dir.path()) {
            let _ = std::fs::remove_dir_all(dir.path());
        }
    }
    out
}

/// The skills offered to the project's agents: its own `.claude/skills/`
/// and yours; those only you may call (`disable-model-invocation`) left out.
pub fn skills(w: &Wanted) -> Vec<Skill> {
    let mut found = Vec::new();
    let dirs = std::iter::once((w.project.join(".claude").join("skills"), true)).chain(w.claude_dirs().into_iter().map(|d| (d.join("skills"), false)));
    for (dir, own) in dirs {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path().join("SKILL.md");
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let front = frontmatter(&text);
            if front.get("disable-model-invocation").is_some_and(|v| v == "true") {
                continue;
            }
            let name = front.get("name").cloned().unwrap_or_else(|| entry.file_name().to_string_lossy().into_owned());
            let description = front.get("description").cloned().unwrap_or_default();
            found.push(Skill { name, since: mtime(&path), path, description, own });
        }
    }
    found
}

/// A SKILL.md's frontmatter: its `key: value` lines, a value folded over
/// the indented lines under it (`>`, `|`) taken as one.
pub(crate) fn frontmatter(text: &str) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let Some(rest) = text.strip_prefix("---") else { return found };
    let Some((head, _)) = rest.split_once("\n---") else { return found };
    let mut key: Option<String> = None;
    for line in head.lines() {
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(k) = &key {
                let v: &mut String = found.entry(k.clone()).or_default();
                if !v.is_empty() {
                    v.push(' ');
                }
                v.push_str(line.trim());
            }
            continue;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        let v = if matches!(v, ">" | "|" | ">-" | "|-") { "" } else { v.trim_matches(|c| c == '"' || c == '\'') };
        key = Some(k.trim().to_string());
        found.insert(k.trim().to_string(), v.to_string());
    }
    found
}

/// The project's rules for agents: its CLAUDE.md and AGENTS.md.
fn rules(project: &Path) -> String {
    ["CLAUDE.md", "AGENTS.md"].iter().filter_map(|f| std::fs::read_to_string(project.join(f)).ok()).collect::<Vec<_>>().join("\n")
}

fn hidden(file: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(file).map(|t| t.lines().map(str::to_string).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

/// The project's findings, its index brought up to date: and how many
/// sessions they are of. With `backfill`, the prompts of before go to the
/// store of what you repeat, once.
pub fn read(w: &Wanted, backfill: bool) -> (Vec<Finding>, usize) {
    let transcripts = find(w);
    let (index_file, hidden_file) = files_of(&w.project);
    // The index of before this one's format.
    let _ = std::fs::remove_file(index_file.with_extension("json"));
    let index = sessions::update(&index_file, &transcripts);
    let ctx = sessions::Context { skills: skills(w), rules: rules(&w.project), now: crate::state::now() };
    let found = sessions::findings(&index, &hidden(&hidden_file), &ctx);
    if backfill {
        backfill_once(w, Some(&transcripts));
    }
    (found, index.files.len())
}

/// Whether the project's prompts of before are still to be given in this
/// run: true once a project.
pub fn backfill_due(project: &Path) -> bool {
    static ASKED: std::sync::Mutex<BTreeSet<PathBuf>> = std::sync::Mutex::new(BTreeSet::new());
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).insert(project.to_path_buf())
}

/// The prompts of the project's sessions of before, given to the store of
/// what you repeat once: by the task they were said in and the day, what
/// ideae put in left out.
pub fn backfill_once(w: &Wanted, transcripts: Option<&[Transcript]>) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let store = crate::prompts::Store::here();
    let project = w.project.display().to_string();
    if store.backfilled(&project) {
        return;
    }
    let found;
    let transcripts = match transcripts {
        Some(t) => t,
        None => {
            found = find(w);
            &found
        }
    };
    store.backfill(&project, &said_before(w, transcripts));
}

fn said_before(w: &Wanted, transcripts: &[Transcript]) -> Vec<(String, String, u32)> {
    let mut said = Vec::new();
    for t in transcripts.iter().filter(|t| t.of != Of::Subagent) {
        let (cwd, prompts) = sessions::prompts_of(t);
        let task = if cwd.is_empty() { t.cwd.as_ref().map(|c| c.display().to_string()).unwrap_or_default() } else { cwd };
        if task.is_empty() {
            continue;
        }
        // Counted as a prompt sent now is: by the task's key, its variants one.
        let task = w.tasks.iter().find(|k| k.path.as_os_str() == task.as_str()).map_or(task, |k| k.key.clone());
        let written = (mtime(&t.path) / 86_400) as u32;
        for (text, at) in prompts {
            let Some(own) = crate::prompts::own_part(&text, &w.put) else { continue };
            if own.starts_with("[Sent by ideae") {
                continue;
            }
            let day = if at > 0 { (at / 86_400) as u32 } else { written };
            said.push((task.clone(), own, day));
        }
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ideae-session-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn claude_at(config: &Path) -> Profile {
        let mut p = Profile::claude_code();
        p.env.insert("CLAUDE_CONFIG_DIR".into(), config.display().to_string());
        p
    }

    /// A project's transcripts: its folders' and the worktrees beside it,
    /// a subagent's apart, a question's by its session (now or before a
    /// clear), Codex's by where they ran; another project's not.
    #[test]
    fn a_project_s_transcripts_of_every_agent_are_found() {
        let dir = temp("find");
        let config = dir.join("claude");
        let project = PathBuf::from("/w/app");
        let task = PathBuf::from("/elsewhere/task");
        for (folder, file) in [("-w-app", "main-1"), ("-w-app-worktrees-fix-it", "q-old"), ("-w-app2", "other"), ("-elsewhere-task", "t-1")] {
            std::fs::create_dir_all(config.join("projects").join(folder)).unwrap();
            std::fs::write(config.join("projects").join(folder).join(format!("{file}.jsonl")), "{}\n").unwrap();
        }
        let subagents = config.join("projects/-elsewhere-task/t-1/subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        std::fs::write(subagents.join("agent-a.jsonl"), "{}\n").unwrap();
        let codex = dir.join("codex");
        let day = codex.join("sessions/2026/12/01");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join("rollout-2026-12-01T10-00-00-0199.jsonl"), "{\"type\":\"session_meta\",\"payload\":{\"id\":\"0199\",\"cwd\":\"/w/app.worktrees/b\"}}\n").unwrap();
        std::fs::write(day.join("rollout-2026-12-01T11-00-00-0200.jsonl"), "{\"type\":\"session_meta\",\"payload\":{\"id\":\"0200\",\"cwd\":\"/w/app2\"}}\n").unwrap();
        let mut codex_profile = Profile { id: "codex".into(), kind: crate::agents::Kind::Codex, ..Profile::default() };
        codex_profile.env.insert("CODEX_HOME".into(), codex.display().to_string());
        let question = QuestionState { id: 1, session: Some("q-new".into()), before: vec!["q-old".into()], ..QuestionState::default() };
        let w = Wanted {
            project: project.clone(),
            tasks: vec![TaskSessions { key: task.display().to_string(), path: task, sessions: vec![], questions: vec![question] }],
            profiles: vec![claude_at(&config), codex_profile],
            archive_root: dir.join("archive"),
            put: vec![],
        };
        let mut found: Vec<(String, Kind, Of)> = find(&w)
            .into_iter()
            .filter(|t| t.path.starts_with(&dir))
            .map(|t| (t.path.strip_prefix(&dir).unwrap().display().to_string().replace('\\', "/"), t.kind, t.of))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                ("claude/projects/-elsewhere-task/t-1.jsonl".into(), Kind::Claude, Of::Main),
                ("claude/projects/-elsewhere-task/t-1/subagents/agent-a.jsonl".into(), Kind::Claude, Of::Subagent),
                ("claude/projects/-w-app-worktrees-fix-it/q-old.jsonl".into(), Kind::Claude, Of::Question),
                ("claude/projects/-w-app/main-1.jsonl".into(), Kind::Claude, Of::Main),
                ("codex/sessions/2026/12/01/rollout-2026-12-01T10-00-00-0199.jsonl".to_string(), Kind::Codex, Of::Main),
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_skill_s_frontmatter_is_read() {
        let f = frontmatter("---\nname: deploy-docs\ndescription: >\n  Builds the docs and\n  publishes them.\ndisable-model-invocation: true\n---\n# Deploy\n");
        assert_eq!(f["name"], "deploy-docs");
        assert_eq!(f["description"], "Builds the docs and publishes them.");
        assert_eq!(f["disable-model-invocation"], "true");
        assert!(frontmatter("# no frontmatter").is_empty());
    }

    /// The prompts of old sessions, by the task they were said in and the
    /// day; what ideae put in, and what it sent, not yours.
    #[test]
    fn prompts_of_before_are_yours_by_task_and_day() {
        let dir = temp("said");
        let file = dir.join("s.jsonl");
        let line = |text: &str| serde_json::json!({ "type": "user", "cwd": "/w/app.worktrees/a", "timestamp": "2026-12-01T10:00:00Z", "message": { "content": text } }).to_string();
        std::fs::write(&file, [line("Fix the login form and keep the email after an error"), line("[Sent by ideae, not typed: a review.] Review it"), line("Make the new task")].join("\n") + "\n").unwrap();
        let w = Wanted { put: vec!["Make the new task".into()], ..Wanted::default() };
        let said = said_before(&w, &[Transcript::new(file, Kind::Claude, Of::Main)]);
        let day = (ideae_core::time::epoch("2026-12-01T10:00:00Z").unwrap() / 86_400) as u32;
        assert_eq!(said, [("/w/app.worktrees/a".to_string(), "Fix the login form and keep the email after an error".to_string(), day)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
