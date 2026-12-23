//! What tests set up again and again: a folder of their own, a shell script
//! run in it, a throwaway repository.

use std::path::{Path, PathBuf};

/// A model's API that answers as the test says.
#[path = "../core/src/own/fake.rs"]
#[allow(dead_code)]
pub mod model_api;

/// An empty folder of this run's (the run's own temporary one), named
/// after the test.
pub fn fresh(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ideae-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `script` by bash in `dir`, stopping at the first line that fails,
/// which fails the test.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn sh(dir: &Path, script: &str) {
    assert!(std::process::Command::new("bash").arg("-ec").arg(script).current_dir(dir).status().unwrap().success(), "{script}");
}

/// An executable script for a test, written by `sh`, not by this process: a
/// file this process held open to write would be held by every process
/// another test forks meanwhile (until it execs), and running it then fails
/// as busy (ETXTBSY), now and then.
#[cfg(unix)]
pub fn script(path: &Path, body: impl AsRef<[u8]>) {
    use std::io::Write as _;
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg("cat > \"$1\" && chmod 755 \"$1\"")
        .arg("sh")
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(body.as_ref()).unwrap();
    assert!(child.wait().unwrap().success(), "{}", path.display());
}

/// `repo` in `dir`, on `main`, with a name and an address to commit as
/// (the app commits there too), then `then` run in it.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn new_repo(dir: &Path, then: &str) {
    sh(dir, &format!("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t\n{then}"));
}

/// A test's window opened and waited for: `open` starts it (`gpui_kit::open_window`), which is
/// done on one of the app's next turns. Only those run: what the window starts has not yet.
pub fn open_window<T: 'static>(
    cx: &mut gpui_kit::TestAppContext,
    open: impl FnOnce(&mut gpui_kit::App) -> gpui_kit::Task<anyhow::Result<T>>,
) -> T {
    let mut opening = std::pin::pin!(cx.update(open));
    loop {
        if let Some(opened) = futures::FutureExt::now_or_never(opening.as_mut()) {
            return opened.expect("a test window");
        }
        assert!(cx.executor().tick(), "the window is opened by a task that runs");
    }
}

/// The app itself, built next to the tests: `cargo build` first.
#[cfg(unix)]
pub fn app_binary() -> std::path::PathBuf {
    // Above the tests' own folder, however deep cargo keeps that: `target/debug/deps` once, `target/debug/build/<crate>/<hash>/deps` since.
    let exe = std::env::current_exe().unwrap();
    let bin = exe.ancestors().skip(1).map(|above| above.join("ideae")).find(|bin| bin.is_file());
    bin.unwrap_or_else(|| panic!("no ideae above {}: cargo build first", exe.display()))
}
