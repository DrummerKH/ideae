//! The ideae of a server: `ideae-server` of this window's build, put on a
//! machine reached by ssh the first time it is needed, under its own hash,
//! and run from there. The binary comes from this machine (a release's,
//! downloaded once; or one built from the checkout), so a server needs no
//! network of its own.

use std::path::PathBuf;

use super::remote::{Remote, run};

/// A server's system, as releases name their builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub os: &'static str,
    pub arch: &'static str,
}

impl Target {
    /// From `uname -sm`.
    fn parse(uname: &str) -> Result<Target, String> {
        let mut words = uname.split_whitespace();
        let os = match words.next() {
            Some("Linux") => "linux",
            Some("Darwin") => "macos",
            other => return Err(format!("no ideae-server for {} yet", other.unwrap_or("this system"))),
        };
        let arch = match words.next() {
            Some("x86_64" | "amd64") => "x86_64",
            Some("aarch64" | "arm64") => "aarch64",
            other => return Err(format!("no ideae-server for {os} on {} yet", other.unwrap_or("this machine"))),
        };
        Ok(Target { os, arch })
    }

    /// `x86_64-linux`, as a release's file ends. The other way round from
    /// the app's own files (`-linux-x86_64`): an updater that takes a file
    /// by its end must never take a server's.
    pub fn name(self) -> String {
        format!("{}-{}", self.arch, self.os)
    }

    /// The target it is built for.
    fn triple(self) -> String {
        match self.os {
            "linux" => format!("{}-unknown-linux-musl", self.arch),
            _ => format!("{}-apple-darwin", self.arch),
        }
    }
}

/// Makes sure `ideae-server` of this build is on `remote`'s host, and
/// the settings its agents report through ([`crate::agents::Hooks`]:
/// Claude Code's hooks, OpenCode's plugin, Codex's notify, all running it
/// there); returns `remote` set to run it, and those hooks. Off the UI
/// thread: it runs ssh, and may download a release.
pub fn ensure(mut remote: Remote) -> Result<(Remote, crate::agents::Hooks), String> {
    super::remote::clear_first_host(&remote);
    // The last lines: a login shell may greet before them.
    let probe = run(&remote, "uname -sm; printf '%s\\n' \"$HOME\"", None)?;
    let mut last = probe.lines().rev();
    let (home, uname) = (last.next().unwrap_or_default().to_string(), last.next().unwrap_or_default().to_string());
    if !home.starts_with('/') {
        return Err(format!("{}: no home folder there", remote.name()));
    }
    let target = Target::parse(&uname)?;
    let binary = local_binary(target)?;
    let bytes = std::fs::read(&binary).map_err(|e| format!("{}: {e}", binary.display()))?;
    use sha2::Digest as _;
    let hash: String = sha2::Sha256::digest(&bytes).iter().take(8).map(|b| format!("{b:02x}")).collect();
    let app = crate::state::APP_ID;
    let dir = PathBuf::from(&home).join(".local/share").join(app).join("server");
    let exe = dir.join(format!("ideae-server-{hash}"));
    let q = |path: &std::path::Path| ideae_core::shell::posix(&path.display().to_string());
    // Sent only when it is not there yet; then into a file of its own,
    // renamed into place, so a second window never runs half of one.
    let put = |path: &std::path::Path, executable: bool| {
        let (path, dir) = (q(path), q(&dir));
        let mode = if executable { "755" } else { "644" };
        format!("mkdir -p {dir} && cat > {path}.$$ && chmod {mode} {path}.$$ && mv -f {path}.$$ {path}")
    };
    run(&remote, &format!("test -x {} && exit 0; {}", q(&exe), put(&exe, true)), Some(&bytes))?;
    // The hooks' files, written each time: small, and they follow this window's build.
    let settings = dir.join(format!("hooks-{hash}.json"));
    let plugin = settings.with_extension("opencode");
    let json = serde_json::to_vec_pretty(&crate::agent::hooks_settings(&exe)).map_err(|e| e.to_string())?;
    run(&remote, &put(&settings, false), Some(&json))?;
    let index = plugin.join(crate::agents::opencode::INDEX);
    // Only a new one: OpenCode 2.x watches the folder, and an agent at work would load it again.
    let new = format!("mkdir -p {} && cat > {i}.$$ && if cmp -s {i}.$$ {i}; then rm -f {i}.$$; else mv -f {i}.$$ {i}; fi", q(&plugin), i = q(&index));
    // What it wrote there of sessions not gone on with for two weeks goes, as here (clean_children); no reader but the user.
    let told = q(&dir.join("opencode-children"));
    let new = format!("{new}; if [ -d {told} ]; then chmod 700 {told}; find {told} -type f -name 'opencode-*.jsonl' -mtime +13 -exec rm -f {{}} +; fi");
    run(&remote, &new, Some(crate::agents::opencode::plugin_source(&exe, &plugin).as_bytes()))?;
    // Claude Code's MCP servers: ideae's there, which asks the window through its socket reached there.
    let mcp = settings.with_extension("mcp.json");
    let config = serde_json::json!({ "mcpServers": { "ideae": { "command": exe, "args": ["--mcp"] } } });
    run(&remote, &put(&mcp, false), Some(config.to_string().as_bytes()))?;
    // That user's own daemon there, the one an ideae of that machine runs for
    // its own window too (of the same app: ideae, or ideae-dev for a debug
    // build): their windows share its agents and its store.
    remote.ideae = format!("IDEAE_APP={app} {}", q(&exe));
    (remote.exe, remote.home) = (Some(exe.clone()), Some(PathBuf::from(&home)));
    let hooks = crate::agents::Hooks { claude_settings: Some(settings), exe: Some(exe), opencode_plugin: Some(plugin), claude_mcp: Some(mcp), claude_mcp_http: None };
    Ok((remote, hooks))
}

/// This build's `ideae-server` for `target`: from `IDEAE_SERVER_DIR`
/// (`ideae-server-x86_64-linux` and so on), else built from the checkout
/// (`scripts/server.sh`), else this release's, downloaded once.
fn local_binary(target: Target) -> Result<PathBuf, String> {
    let name = format!("ideae-server-{}", target.name());
    if let Some(dir) = std::env::var_os("IDEAE_SERVER_DIR") {
        let path = PathBuf::from(dir).join(&name);
        return if path.is_file() { Ok(path) } else { Err(format!("no {}", path.display())) };
    }
    let built = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/server").join(target.triple()).join("release/ideae-server");
    if built.is_file() {
        return Ok(built);
    }
    if let Some(release) = crate::update::server_release(target) {
        return Ok(release?);
    }
    Err(format!("no {name} for this build: scripts/server.sh builds it"))
}

#[cfg(test)]
mod tests;
