//! Repositories to clone, as the code hosts you are signed in to list
//! them (`gh`, `glab`, run here), and the clone itself. Blocking: off the
//! UI thread.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::{IntError, Integration, Kind};

/// A code host to list repositories of: one an integration sets up, or
/// github.com and gitlab.com, signed in to by their CLIs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub kind: Kind,
    /// `github.com`, `gitlab.example.com:8443`.
    pub host: String,
    pub label: String,
}

impl Source {
    fn of(kind: Kind, host: &str, label: String) -> Self {
        Self { kind, host: host.to_string(), label }
    }
}

/// Those the integrations set up first, in their order; then the public
/// ones not among them. One a host.
pub fn sources(integrations: &[Integration]) -> Vec<Source> {
    let mut all: Vec<Source> = Vec::new();
    let set_up = integrations.iter().filter(|i| i.is_code_host()).map(|i| Source::of(i.kind, i.host(), i.name.clone()));
    let public = [Source::of(Kind::GitHub, "github.com", "GitHub".into()), Source::of(Kind::GitLab, "gitlab.com", "GitLab".into())];
    for source in set_up.chain(public) {
        if !all.iter().any(|s| s.host.eq_ignore_ascii_case(&source.host)) {
            all.push(source);
        }
    }
    all
}

/// A repository you can clone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Repo {
    /// `owner/repo`, `group/sub/project`.
    pub path: String,
    pub description: String,
    pub private: bool,
    pub fork: bool,
    pub archived: bool,
}

/// How many repositories are asked for at most: a page a hundred.
const PAGES: usize = 5;

/// Yours, your organizations' and those you work on, the last pushed first.
pub fn list(source: &Source) -> Result<Vec<Repo>, IntError> {
    list_with(source, program_of(source.kind))
}

fn program_of(kind: Kind) -> &'static str {
    if kind == Kind::GitLab { "glab" } else { "gh" }
}

fn list_with(source: &Source, program: &str) -> Result<Vec<Repo>, IntError> {
    let mut all = Vec::new();
    for page in 1..=PAGES {
        let (endpoint, login) = match source.kind {
            Kind::GitLab => (
                format!("projects?membership=true&archived=false&order_by=last_activity_at&per_page=100&page={page}"),
                format!("glab auth login --hostname {}", source.host),
            ),
            _ => (format!("user/repos?per_page=100&sort=pushed&affiliation=owner,collaborator,organization_member&page={page}"), format!("gh auth login --hostname {}", source.host)),
        };
        let tool = program_of(source.kind);
        let out = crate::procs::command(program)
            .args(["api", "--hostname", &source.host, &endpoint])
            .env("GH_PROMPT_DISABLED", "1")
            .env("GLAB_NO_PROMPT", "1")
            .env("NO_PROMPT", "1")
            .current_dir(std::env::temp_dir())
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { IntError::ToolMissing(tool) } else { IntError::Network(format!("{tool}: {e}")) })?;
        if !out.status.success() {
            return Err(IntError::from_cli(tool, &login, &format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout))));
        }
        let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| IntError::Parse(e.to_string()))?;
        let got = parse(source.kind, &v).ok_or_else(|| IntError::Parse("not a list of repositories".into()))?;
        let full = got.len() >= 100;
        all.extend(got);
        if !full {
            break;
        }
    }
    Ok(all)
}

/// A page of GitHub's `user/repos` or GitLab's `projects`.
fn parse(kind: Kind, v: &Value) -> Option<Vec<Repo>> {
    let text = |r: &Value, field: &str| r[field].as_str().unwrap_or_default().trim().to_string();
    Some(
        v.as_array()?
            .iter()
            .filter_map(|r| {
                let repo = match kind {
                    Kind::GitLab => Repo {
                        path: text(r, "path_with_namespace"),
                        description: text(r, "description"),
                        private: r["visibility"].as_str().is_some_and(|v| v != "public"),
                        fork: r["forked_from_project"].is_object(),
                        archived: r["archived"].as_bool().unwrap_or(false),
                    },
                    _ => Repo {
                        path: text(r, "full_name"),
                        description: text(r, "description"),
                        private: r["private"].as_bool().unwrap_or(false),
                        fork: r["fork"].as_bool().unwrap_or(false),
                        archived: r["archived"].as_bool().unwrap_or(false),
                    },
                };
                (!repo.path.is_empty()).then_some(repo)
            })
            .collect(),
    )
}

/// What to clone: a repository of a source by its path, or an address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Hosted { source: Source, path: String },
    Url(String),
}

impl Origin {
    /// Read from what was typed: an address as it is (`https://…`,
    /// `git@host:o/r.git`, `ssh://…`, a path on disk), else a path of
    /// `source` (`owner/repo`). None for nothing like either.
    pub fn read(typed: &str, source: Option<&Source>) -> Option<Self> {
        let typed = typed.trim();
        // Never an option of git's or the CLI's.
        if typed.is_empty() || typed.contains(char::is_whitespace) || typed.starts_with('-') {
            return None;
        }
        if typed.contains("://") || typed.starts_with('/') || typed.starts_with("~/") || typed.starts_with("file:") || !super::remote_host(typed).is_empty() {
            return Some(Self::Url(typed.to_string()));
        }
        let path = typed.trim_matches('/').trim_end_matches(".git");
        let parts: Vec<&str> = path.split('/').collect();
        let fine = parts.len() >= 2 && parts.iter().all(|p| !p.is_empty() && *p != "." && *p != ".." && !p.starts_with('-'));
        fine.then_some(())?;
        Some(Self::Hosted { source: source?.clone(), path: path.to_string() })
    }

    /// Its folder's name once cloned: the address's last part, `.git` off.
    pub fn name(&self) -> String {
        let whole = match self {
            Origin::Hosted { path, .. } => path.as_str(),
            Origin::Url(url) => url.as_str(),
        };
        let whole = whole.trim_end_matches('/');
        let whole = whole.strip_suffix(".git").unwrap_or(whole);
        whole.rsplit(['/', '\\', ':']).next().unwrap_or_default().to_string()
    }

    /// As it is told: `owner/repo on GitHub`, or the address.
    pub fn label(&self) -> String {
        match self {
            Origin::Hosted { source, path } => format!("{path} on {}", source.label),
            Origin::Url(url) => url.clone(),
        }
    }
}

/// What a clone has said of its progress so far: its last line.
pub type Progress = Arc<Mutex<String>>;

/// Clones `origin` into `into` (which must not be there, or be empty).
/// A hosted one through its CLI, as you signed in (its protocol, its
/// credentials; a fork's upstream added by gh); an address by git. What
/// ssh asks goes to the window (`askpass`), with git's own prompts off.
pub fn clone(origin: &Origin, into: &Path, progress: &Progress) -> Result<(), String> {
    let (Origin::Hosted { path: what, .. } | Origin::Url(what)) = origin;
    if what.starts_with('-') || into.to_string_lossy().starts_with('-') {
        return Err(format!("{what} is not a repository's path or address"));
    }
    let mut command = match origin {
        Origin::Hosted { source, path } => {
            let mut c = crate::procs::command(program_of(source.kind));
            c.args(["repo", "clone", path]).arg(into).args(["--", "--progress"]);
            match source.kind {
                Kind::GitLab => c.env("GITLAB_HOST", &source.host),
                _ => c.env("GH_HOST", &source.host),
            };
            c
        }
        Origin::Url(url) => {
            let url = if url.starts_with("~/") { crate::git::home_expanded(url).display().to_string() } else { url.clone() };
            let mut c = crate::procs::command("git");
            c.args(["clone", "--progress", "--", &url]).arg(into);
            c
        }
    };
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GLAB_NO_PROMPT", "1")
        .env("NO_PROMPT", "1")
        .current_dir(std::env::temp_dir())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    if let (Some(socket), Ok(exe)) = (crate::askpass::socket(), ideae_core::paths::exe()) {
        command.env("SSH_ASKPASS", exe).env("SSH_ASKPASS_REQUIRE", "force").env(crate::askpass::SOCK_ENV, socket).env(crate::askpass::MODE_ENV, "1");
    }
    let tool = match origin {
        Origin::Hosted { source, .. } => program_of(source.kind),
        Origin::Url(_) => "git",
    };
    let mut child = command.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { format!("{tool} is not installed") } else { format!("{tool}: {e}") })?;
    // The CLI's own words on stdout; git's progress on stderr, a line ended by \r as often as by \n.
    let said = Arc::new(Mutex::new(String::new()));
    let readers: Vec<_> = [child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>)]
        .into_iter()
        .flatten()
        .map(|mut stream| {
            let (said, progress) = (said.clone(), progress.clone());
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let mut line = Vec::new();
                while let Ok(n) = stream.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    for &b in &buf[..n] {
                        if b == b'\r' || b == b'\n' {
                            let text = String::from_utf8_lossy(&line).trim().to_string();
                            line.clear();
                            if !text.is_empty() {
                                *progress.lock().unwrap_or_else(|e| e.into_inner()) = text.clone();
                                let mut said = said.lock().unwrap_or_else(|e| e.into_inner());
                                // Bounded: the last lines are what tell why.
                                if said.len() > 16 * 1024 {
                                    said.clear();
                                }
                                said.push_str(&text);
                                said.push('\n');
                            }
                        } else {
                            line.push(b);
                        }
                    }
                }
            })
        })
        .collect();
    let status = child.wait().map_err(|e| format!("{tool}: {e}"))?;
    for reader in readers {
        let _ = reader.join();
    }
    if status.success() {
        return Ok(());
    }
    let said = said.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Err(why_not_cloned(tool, &said))
}

/// The lines that say why, not the progress before them.
fn why_not_cloned(tool: &str, said: &str) -> String {
    let lines: Vec<&str> = said.lines().filter(|l| !is_progress(l)).collect();
    let told = lines.iter().rev().take(4).rev().copied().collect::<Vec<_>>().join("\n");
    if told.is_empty() { format!("{tool} failed") } else { told }
}

fn is_progress(line: &str) -> bool {
    ["Cloning into", "remote: Enumerating", "remote: Counting", "remote: Compressing", "remote: Total", "Receiving objects", "Resolving deltas", "Updating files", "Unpacking objects"].iter().any(|p| line.starts_with(p))
}

/// Where `origin` goes in `folder`: its name there. An error when that is
/// taken by a file or a folder with something in it.
pub fn target(folder: &Path, origin: &Origin) -> Result<PathBuf, String> {
    let name = origin.name();
    if name.is_empty() || name == "." || name == ".." {
        return Err("No name to give its folder".into());
    }
    let into = folder.join(&name);
    match std::fs::read_dir(&into).map(|mut entries| entries.next().is_none()) {
        Ok(false) => Err(format!("{} is already there and not empty", into.display())),
        Ok(true) => Ok(into),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(into),
        Err(_) => Err(format!("{} is already there", into.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn github() -> Source {
        Source::of(Kind::GitHub, "github.com", "GitHub".into())
    }

    #[test]
    fn sources_are_the_integrations_then_the_public_hosts() {
        let corp = Integration { id: "corp".into(), kind: Kind::GitLab, name: "Corp GitLab".into(), base: "https://git.corp.example.com".into(), keys: vec![], from: crate::layers::Layer::Global, account: String::new(), connected: false, agent_read: false };
        let jira = Integration { kind: Kind::Jira, base: "https://x.atlassian.net".into(), ..corp.clone() };
        let gh = Integration { kind: Kind::GitHub, name: "My GitHub".into(), base: "https://github.com".into(), ..corp.clone() };
        let hosts: Vec<String> = sources(&[jira, corp, gh]).into_iter().map(|s| format!("{} {}", s.host, s.label)).collect();
        assert_eq!(hosts, ["git.corp.example.com Corp GitLab", "github.com My GitHub", "gitlab.com GitLab"]);
    }

    #[test]
    fn what_is_typed_is_read_as_an_address_or_a_path() {
        let gh = github();
        assert_eq!(Origin::read("acme/web", Some(&gh)), Some(Origin::Hosted { source: gh.clone(), path: "acme/web".into() }));
        assert_eq!(Origin::read(" group/sub/project.git ", Some(&gh)).map(|o| o.name()).as_deref(), Some("project"));
        assert_eq!(Origin::read("acme/web", None), None, "no source to take a path of");
        for (url, name) in [("https://github.com/acme/web.git", "web"), ("git@github.com:acme/web.git", "web"), ("ssh://git@host:2222/a/b", "b"), ("/srv/git/web", "web"), ("~/src/web/", "web"), ("file:///srv/web.git", "web"), ("git@host:web.git", "web")] {
            let o = Origin::read(url, Some(&gh)).unwrap();
            assert!(matches!(o, Origin::Url(_)), "{url}");
            assert_eq!(o.name(), name, "{url}");
        }
        assert_eq!(Origin::Url(r"C:\src\web".into()).name(), "web", "a folder of Windows");
        for nothing in ["", "web", "acme//web", "a b/c", "../x", "--upload-pack=sh:x", "acme/-x"] {
            assert_eq!(Origin::read(nothing, Some(&gh)), None, "{nothing:?}");
        }
    }

    #[test]
    fn pages_of_each_host_are_read() {
        let github = serde_json::json!([
            {"full_name": "acme/web", "description": "The site", "private": true, "fork": false, "archived": false},
            {"full_name": "", "description": "no name"},
            {"full_name": "me/fork", "description": null, "private": false, "fork": true, "archived": true},
        ]);
        assert_eq!(
            parse(Kind::GitHub, &github).unwrap(),
            [
                Repo { path: "acme/web".into(), description: "The site".into(), private: true, fork: false, archived: false },
                Repo { path: "me/fork".into(), description: String::new(), private: false, fork: true, archived: true },
            ]
        );
        let gitlab = serde_json::json!([{"path_with_namespace": "group/sub/app", "description": "", "visibility": "internal", "forked_from_project": {"id": 1}}]);
        assert_eq!(parse(Kind::GitLab, &gitlab).unwrap(), [Repo { path: "group/sub/app".into(), private: true, fork: true, ..Default::default() }]);
        assert_eq!(parse(Kind::GitHub, &serde_json::json!({"message": "Bad credentials"})), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_list_is_asked_page_by_page_through_the_cli() {
        let dir = crate::testing::fresh("repos-list");
        // A stand-in gh: a full page, then one of two; what it was asked written down.
        let page = |n: usize, from: usize| (from..from + n).map(|i| format!("{{\"full_name\":\"o/r{i}\"}}")).collect::<Vec<_>>().join(",");
        std::fs::write(dir.join("p1"), format!("[{}]", page(100, 0))).unwrap();
        std::fs::write(dir.join("p2"), format!("[{}]", page(2, 100))).unwrap();
        let gh = dir.join("gh");
        let script = format!("#!/bin/sh\necho \"$@\" >> {d}/asked\ncase \"$4\" in *page=1) cat {d}/p1;; *page=2) cat {d}/p2;; *) echo '[]';; esac\n", d = dir.display());
        ideae_core::fsx::write_atomic_as(&gh, script.as_bytes(), ideae_core::fsx::Mode::Exec).unwrap();
        let repos = list_with(&github(), gh.to_str().unwrap()).unwrap();
        assert_eq!(repos.len(), 102);
        assert_eq!(repos[101].path, "o/r101");
        let asked = std::fs::read_to_string(dir.join("asked")).unwrap();
        assert_eq!(asked.lines().count(), 2, "no third page after one not full: {asked}");
        assert!(asked.starts_with("api --hostname github.com user/repos?"), "{asked}");

        ideae_core::fsx::write_atomic_as(&gh, b"#!/bin/sh\necho 'To get started with GitHub CLI, please run:  gh auth login' >&2\nexit 4\n", ideae_core::fsx::Mode::Exec).unwrap();
        assert!(matches!(list_with(&github(), gh.to_str().unwrap()), Err(IntError::NotSignedIn { .. })));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_repository_is_cloned_into_its_folder() {
        let dir = crate::testing::fresh("repos-clone");
        crate::testing::new_repo(&dir, "echo hi > a; git add a; git commit -qm one");
        let origin = Origin::read(&dir.join("repo").display().to_string(), None).unwrap();
        let into = target(&dir.join("cloned"), &origin).unwrap();
        assert_eq!(into, dir.join("cloned/repo"));
        let progress = Progress::default();
        clone(&origin, &into, &progress).unwrap();
        assert_eq!(std::fs::read_to_string(into.join("a")).unwrap(), "hi\n");
        assert!(!progress.lock().unwrap().is_empty(), "git told its progress");
        assert!(target(&dir.join("cloned"), &origin).unwrap_err().contains("not empty"), "a second time: the folder is taken");

        let missing = Origin::Url(dir.join("nothing").display().to_string());
        let why = clone(&missing, &dir.join("other"), &Progress::default()).unwrap_err();
        assert!(why.contains("does not exist") || why.contains("not appear to be a git repository"), "{why}");
        assert!(!dir.join("other").exists(), "git leaves nothing of a failed clone");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
