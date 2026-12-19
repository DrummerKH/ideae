//! The servers ideae installed (`lsp_install`), kept up to date: the
//! version of each is noted when it is installed; at a server's start, once
//! a day, the latest is asked for, and a newer one is installed beside it
//! and put in its place when no copy of it runs (a JVM's server reads its
//! jars as it goes). The start after says so in its log. A server that ends
//! before it answers (a build that expired) is updated at once. Settings
//! can have it asked first (the server's menu offers it) or not at all.
//! Servers on PATH are the user's: never touched.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result, anyhow, bail};

use crate::lsp_install::{home, root};

const VERSION_FILE: &str = ".ideae-version";
const EVERY: Duration = Duration::from_secs(24 * 3600);

/// Newer versions found and not installed, as the user wants to be asked.
static AVAILABLE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
/// By the server's directory, which several programs may share.
static CHECKING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
/// Updated after a failed start already in this run: once is enough.
static AFTER_FAILURE: Mutex<Option<HashSet<String>>> = Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Policy {
    Auto,
    Ask,
    Never,
}

pub fn policy() -> Policy {
    crate::state::with_settings(|s| match (s.lsp_update, s.lsp_update_ask) {
        (false, _) => Policy::Never,
        (true, true) => Policy::Ask,
        (true, false) => Policy::Auto,
    })
}

/// zls works with the Zig release of its own version: a newer one is not
/// better for a project on the Zig it has.
fn updatable(program: &str) -> bool {
    crate::lsp_install::recipe(program).is_some() && program != "zls"
}

/// The version of the copy installed, when ideae noted it.
pub fn version(program: &str) -> Option<String> {
    read_version(&root().join(home(program)))
}

fn read_version(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join(VERSION_FILE)).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

pub(crate) fn note_version(dir: &Path, version: &str) {
    let _ = std::fs::write(dir.join(VERSION_FILE), version);
}

fn next_dir(program: &str) -> PathBuf {
    next_in(&root(), program)
}

fn next_in(root: &Path, program: &str) -> PathBuf {
    root.join(format!(".{}.next", home(program)))
}

fn checked_file(program: &str) -> PathBuf {
    root().join(format!(".{}.checked", home(program)))
}

/// A running copy of an installed server, by a shared lock on a file
/// beside its directory: while any process holds one (another window,
/// the dev build), the directory is not replaced. Let go of when the server
/// ends, or with the process.
pub struct InUse(#[allow(dead_code)] std::fs::File);

fn lock_file(program: &str) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(root());
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(root().join(format!(".{}.lock", home(program)))).ok()
}

/// The newer copy waiting put in place, when no copy runs anywhere.
fn switch_if_free(program: &str) -> Option<String> {
    let file = lock_file(program)?;
    file.try_lock().ok()?;
    switch(program)
}

/// Before `executable` starts, off the UI thread: a newer copy waiting is
/// put in place when no copy runs (what to log of it is returned), and
/// this one is held as running. Once a day the latest version is asked
/// for, on a thread of its own.
pub fn starting(program: &str, executable: &Path) -> (Option<InUse>, Option<String>) {
    let dir = root().join(home(program));
    if !executable.starts_with(&dir) {
        return (None, None);
    }
    let Some(file) = lock_file(program) else { return (None, None) };
    let said = if file.try_lock().is_ok() {
        let said = switch(program);
        // Windows keeps an exclusive lock under a shared one of the same handle.
        let _ = file.unlock();
        said
    } else {
        None
    };
    // Shared from here: an update waits for every copy to end.
    if file.lock_shared().is_err() {
        return (None, said);
    }
    if updatable(program) && policy() != Policy::Never && due(program) {
        let program = program.to_string();
        let _ = std::thread::Builder::new().name("lsp-update".into()).spawn(move || {
            if let Err(e) = check(&program, false) {
                eprintln!("{program}: no update: {e:#}");
            }
        });
    }
    (Some(InUse(file)), said)
}

fn due(program: &str) -> bool {
    let at = std::fs::metadata(checked_file(program)).and_then(|m| m.modified()).ok();
    at.is_none_or(|at| SystemTime::now().duration_since(at).is_ok_and(|age| age >= EVERY))
}

/// The newer copy put in place of the one installed. Called with the
/// server's lock held alone.
fn switch(program: &str) -> Option<String> {
    switch_in(&root(), program)
}

fn switch_in(root: &Path, program: &str) -> Option<String> {
    let next = next_in(root, program);
    let new = read_version(&next)?;
    let dir = root.join(home(program));
    let old = read_version(&dir).unwrap_or_else(|| "a version of before".into());
    let gone = root.join(format!(".{}.old", home(program)));
    let _ = std::fs::remove_dir_all(&gone);
    if dir.exists() && std::fs::rename(&dir, &gone).is_err() {
        return None;
    }
    if let Err(e) = std::fs::rename(&next, &dir) {
        let _ = std::fs::rename(&gone, &dir);
        return Some(format!("ideae: could not put {new} in place: {e}"));
    }
    let _ = std::fs::remove_dir_all(&gone);
    AVAILABLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(HashMap::new).remove(program);
    Some(format!("ideae: updated {program} from {old} to {new}"))
}

/// A newer version found, when the user wants to be asked first.
pub fn available(program: &str) -> Option<String> {
    AVAILABLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()?.get(program).cloned()
}

/// Asks for the latest version and installs it beside the one there, put
/// in its place at once if no copy runs, else at the next start. `asked`:
/// by the user, or for a server that did not start: whatever the policy.
/// One look at a time for a server: another waits for the one under way.
pub fn check(program: &str, asked: bool) -> Result<()> {
    let key = home(program).to_string();
    loop {
        if CHECKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(HashSet::new).insert(key.clone()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let result = check_inner(program, asked);
    CHECKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(HashSet::new).remove(&key);
    result
}

fn check_inner(program: &str, asked: bool) -> Result<()> {
    let _ = std::fs::create_dir_all(root());
    let _ = std::fs::write(checked_file(program), b"");
    let latest = latest_version(program)?;
    let waiting = read_version(&next_dir(program)).as_deref() == Some(latest.as_str());
    if version(program).as_deref() != Some(latest.as_str()) && !waiting {
        if !asked && policy() == Policy::Ask {
            AVAILABLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(HashMap::new).insert(program.to_string(), latest);
            return Ok(());
        }
        crate::lsp_install::install_beside(program, &next_dir(program), &latest)?;
    }
    switch_if_free(program);
    Ok(())
}

/// A server ideae installed ended before it answered: updated once a run,
/// unless the user turned updates off. True when another version is in
/// place now than when it failed.
pub fn after_failure(program: &str) -> Result<bool> {
    if !may_update_after_failure(program) {
        return Ok(false);
    }
    AFTER_FAILURE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(HashSet::new).insert(home(program).to_string());
    let before = version(program);
    check(program, true)?;
    Ok(version(program) != before)
}

/// Whether a failed start may be updated now: not yet tried in this run.
pub fn may_update_after_failure(program: &str) -> bool {
    updatable(program)
        && policy() != Policy::Never
        && !AFTER_FAILURE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().is_some_and(|tried| tried.contains(home(program)))
}

/// The latest version of what the recipe installs, as cheaply as its
/// source tells it.
pub fn latest_version(program: &str) -> Result<String> {
    use crate::lsp_install::{fetch, latest_tag};
    if let Some(packages) = crate::lsp_install::npm_packages(program) {
        let package = packages[0];
        return said(crate::procs::command("npm").args(["view", package, "version"]));
    }
    let version = match program {
        "gopls" => said(crate::procs::command("go").args(["list", "-m", "-f", "{{.Version}}", "golang.org/x/tools/gopls@latest"]))?,
        "rust-analyzer" => latest_tag("rust-lang/rust-analyzer")?,
        "kotlin-lsp" => {
            let release: serde_json::Value = serde_json::from_slice(&fetch("https://api.github.com/repos/Kotlin/kotlin-lsp/releases/latest")?)?;
            let tag = release["tag_name"].as_str().unwrap_or_default();
            crate::lsp_install::kotlin_version(tag).ok_or_else(|| anyhow!("unexpected release tag {tag}"))?.to_string()
        }
        "phpactor" => latest_tag("phpactor/phpactor")?,
        "clangd" => latest_tag("clangd/clangd")?,
        "jdtls" => String::from_utf8(fetch("https://download.eclipse.org/jdtls/snapshots/latest.txt")?)?.trim().to_string(),
        "csharp-ls" => {
            let index: serde_json::Value = serde_json::from_slice(&fetch("https://api.nuget.org/v3-flatcontainer/csharp-ls/index.json")?)?;
            let versions = index["versions"].as_array().ok_or_else(|| anyhow!("no versions of csharp-ls"))?;
            versions.iter().filter_map(|v| v.as_str()).rfind(|v| !v.contains('-')).ok_or_else(|| anyhow!("no release of csharp-ls"))?.to_string()
        }
        "lua-language-server" => latest_tag("LuaLS/lua-language-server")?,
        "zls" => latest_tag("zigtools/zls")?,
        "taplo" => latest_tag("tamasfe/taplo")?,
        "marksman" => latest_tag("artempyanykh/marksman")?,
        "terraform-ls" => {
            let check: serde_json::Value = serde_json::from_slice(&fetch("https://checkpoint-api.hashicorp.com/v1/check/terraform-ls")?)?;
            check["current_version"].as_str().unwrap_or_default().to_string()
        }
        _ => bail!("ideae does not install {program}"),
    };
    if version.is_empty() || version.contains(char::is_whitespace) {
        bail!("unexpected version {version:?} of {program}");
    }
    Ok(version)
}

fn said(command: &mut std::process::Command) -> Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let out = command.stdin(Stdio::null()).stderr(Stdio::null()).output().with_context(|| format!("starting {program}"))?;
    if !out.status.success() {
        bail!("{program} failed");
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asks each source: by hand, it needs the network.
    #[test]
    #[ignore]
    fn the_latest_versions_are_read() {
        for program in ["kotlin-lsp", "rust-analyzer", "clangd", "jdtls", "csharp-ls", "terraform-ls", "typescript-language-server", "gopls"] {
            let version = latest_version(program);
            eprintln!("{program}: {version:?}");
            assert!(version.is_ok(), "{program}");
        }
    }

    #[test]
    fn a_newer_copy_takes_the_place_of_the_one_installed() {
        let root = std::env::temp_dir().join(format!("lsp-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, next) = (root.join("gopls"), next_in(&root, "gopls"));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin/gopls"), "old").unwrap();
        note_version(&dir, "v0.1.0");
        assert_eq!(switch_in(&root, "gopls"), None, "nothing waits");
        std::fs::create_dir_all(next.join("bin")).unwrap();
        std::fs::write(next.join("bin/gopls"), "new").unwrap();
        note_version(&next, "v0.2.0");
        assert_eq!(switch_in(&root, "gopls").as_deref(), Some("ideae: updated gopls from v0.1.0 to v0.2.0"));
        assert_eq!(std::fs::read_to_string(dir.join("bin/gopls")).unwrap(), "new");
        assert_eq!(read_version(&dir).as_deref(), Some("v0.2.0"));
        assert!(!next.exists() && !root.join(".gopls.old").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod lock_tests {
    #[test]
    fn a_copy_running_anywhere_holds_back_the_switch() {
        let path = std::env::temp_dir().join(format!("lsp-lock-{}", std::process::id()));
        let open = || std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).unwrap();
        let running = open();
        running.lock_shared().unwrap();
        assert!(open().try_lock().is_err(), "a copy runs");
        drop(running);
        // A process another test starts holds our file for a moment, between its fork and its exec, and the lock
        // with it; so may one forked while a try below holds it, so the try that took it is the answer.
        let freed = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let taken = loop {
            if open().try_lock().is_ok() {
                break true;
            }
            if std::time::Instant::now() >= freed {
                break false;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(taken, "none runs");
        let _ = std::fs::remove_file(&path);
    }
}
