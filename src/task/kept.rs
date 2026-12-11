// ---------------------------------------------------------------- kept

//! Tabs shown in the sidebar under their task, as its questions are: a file
//! or a page, gone to from there while a click on the task goes to its agent.
//! Kept by what they show, not by their tab: one closed opens again.

use super::*;
use crate::state::Kept;

/// How a kept tab is, for the mark after its name in the sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeptState {
    Quiet,
    Running,
    Failed,
    Done,
    /// Its file is no longer there: deleted, or moved.
    Gone,
}

/// Which row of a task the sidebar marks as the one in view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FrontRow {
    Own,
    Question(u32),
    /// Its place in the task's kept tabs.
    Kept(usize),
    /// A subagent's transcript, by [`child_key`] of its id.
    Child(u64),
}

/// A subagent's id as [`FrontRow::Child`] keeps it.
pub fn child_key(id: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

/// One kept tab and another: a file by its path, a page by where it is
/// served (a login or a redirect moves it on the same site).
fn same(a: &Kept, b: &Kept) -> bool {
    match (&a.url, &b.url) {
        (Some(x), Some(y)) => origin(x) == origin(y),
        _ => a.path == b.path && a.url.is_none() && b.url.is_none(),
    }
}

/// An address's scheme, host and port: what comes before its path.
fn origin(url: &str) -> &str {
    let rest = url.find("://").map_or(0, |at| at + 3);
    match url.get(rest..).and_then(|r| r.find(['/', '?', '#'])) {
        Some(end) => url.get(..rest + end).unwrap_or(url),
        None => url,
    }
}

impl TaskView {
    pub fn kept(&self) -> &[Kept] {
        &self.kept
    }

    /// What a tab would be kept as: a file's or a page's; none for the rest.
    pub(super) fn kept_of(&self, tab: &TabItem, cx: &App) -> Option<Kept> {
        match &tab.kind {
            // With `/` on every system: the state is the same, and the name is after the last one.
            TabKind::File(file) => Some(Kept { path: Some(self.rel_path(&file.read(cx).path).replace('\\', "/")), ..Default::default() }),
            TabKind::Binary(view) => Some(Kept { path: Some(self.rel_path(&view.read(cx).path).replace('\\', "/")), ..Default::default() }),
            // The user's own Chrome's pages are theirs, signed in there: not opened again in the task's.
            TabKind::Browser(view) if !view.read(cx).is_user() => {
                let view = view.read(cx);
                Some(Kept { url: Some(view.url()), title: view.whole_title().to_string(), ..Default::default() })
            }
            _ => None,
        }
    }

    pub(super) fn is_kept(&self, kept: &Kept) -> bool {
        self.kept.iter().any(|k| same(k, kept))
    }

    /// Shown in the sidebar, or no longer.
    pub(super) fn toggle_kept(&mut self, kept: Kept, cx: &mut Context<Self>) {
        if self.is_kept(&kept) {
            return self.unkeep(&kept, cx);
        }
        self.kept.push(kept);
        self.check_kept(cx);
        cx.emit(TaskEvent::Kept);
        cx.notify();
    }

    pub fn unkeep(&mut self, kept: &Kept, cx: &mut Context<Self>) {
        self.kept.retain(|k| !same(k, kept));
        if let Some(path) = &kept.path {
            self.kept_gone.remove(path);
        }
        cx.emit(TaskEvent::Kept);
        cx.notify();
    }

    /// Its tab, if open: asked on every frame of the sidebar, so a file's path is compared in place.
    fn kept_tab(&self, kept: &Kept, cx: &App) -> Option<usize> {
        self.tabs.iter().position(|tab| self.shows_kept(tab, kept, cx))
    }

    fn shows_kept(&self, tab: &TabItem, kept: &Kept, cx: &App) -> bool {
        let file = |path: &std::path::Path| kept.path.as_deref().is_some_and(|p| path.strip_prefix(&self.root).is_ok_and(|rel| rel == std::path::Path::new(p)));
        match &tab.kind {
            TabKind::File(f) => file(&f.read(cx).path),
            TabKind::Binary(v) => file(&v.read(cx).path),
            TabKind::Browser(v) => kept.url.is_some() && !v.read(cx).is_user() && self.kept_of(tab, cx).is_some_and(|k| same(&k, kept)),
            _ => false,
        }
    }

    /// The row of the sidebar that stands for the tab in the focused pane:
    /// a question's or a kept tab's has it, any other tab the task's own.
    pub fn front_row(&self, cx: &App) -> FrontRow {
        let Some(tab) = self.focused_ix().and_then(|ix| self.tabs.get(ix)) else { return FrontRow::Own };
        if let Some(Who::Question(n)) = tab.agent {
            return FrontRow::Question(n);
        }
        if let TabKind::Child(view) = &tab.kind {
            return FrontRow::Child(child_key(view.read(cx).id()));
        }
        match self.kept.iter().position(|k| self.shows_kept(tab, k, cx)) {
            Some(at) => FrontRow::Kept(at),
            None => FrontRow::Own,
        }
    }

    /// Its tab in front: the one open, else opened again.
    pub fn show_kept(&mut self, kept: &Kept, window: &mut Window, cx: &mut Context<Self>) {
        // The tabs of before are still being opened: then, or it would open a second.
        if self.restoring.is_some() {
            self.kept_wanted = Some(kept.clone());
            return;
        }
        if let Some(ix) = self.kept_tab(kept, cx) {
            return self.activate(ix, window, cx);
        }
        if let Some(path) = kept.path.clone() {
            // Looked for first, off the UI thread: the check of the task's files may not have come yet.
            let file = self.root.join(&path);
            let look = file.clone();
            cx.spawn_in(window, async move |this, cx| {
                let gone = cx.background_spawn(async move { matches!(crate::hostfs::stat(&look), Err(e) if e.kind() == std::io::ErrorKind::NotFound) }).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    // There again (made anew, or a folder the check does not see): no longer marked.
                    if !gone && this.kept_gone.remove(&path) {
                        cx.notify();
                    }
                    if gone {
                        this.kept_gone.insert(path.clone());
                        let note = format!("{path} is no longer there: deleted or moved. Remove it from the sidebar from its menu.");
                        window.push_notification(Notification::warning(note), cx);
                        return cx.notify();
                    }
                    this.open_file_as(file, 0, 0, OpenAs::Kept, window, cx);
                });
            })
            .detach();
        } else if let Some(url) = &kept.url {
            self.open_browser(url, window, cx);
        }
    }

    /// The one asked for while the tabs of before opened.
    pub(super) fn show_kept_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(kept) = self.kept_wanted.take() {
            self.show_kept(&kept, window, cx);
        }
    }

    pub fn kept_state(&self, kept: &Kept, cx: &App) -> KeptState {
        if kept.path.as_ref().is_some_and(|p| self.kept_gone.contains(p)) {
            return KeptState::Gone;
        }
        let Some(ix) = self.kept_tab(kept, cx) else { return KeptState::Quiet };
        let TabKind::File(file) = &self.tabs[ix].kind else { return KeptState::Quiet };
        let file = file.read(cx);
        let outcome = match &file.sql {
            Some(sql) => sql.outcome,
            None => file.http_outcome(),
        };
        match outcome {
            super::sql::Outcome::None => KeptState::Quiet,
            super::sql::Outcome::Running => KeptState::Running,
            super::sql::Outcome::Failed => KeptState::Failed,
            super::sql::Outcome::Done => KeptState::Done,
        }
    }

    /// Its tab's own icon (a page's), when it is open.
    pub fn kept_icon(&self, kept: &Kept, cx: &App) -> Option<AnyElement> {
        let ix = self.kept_tab(kept, cx)?;
        matches!(self.tabs[ix].kind, TabKind::Browser(_)).then(|| self.tab_icon(&self.tabs[ix], cx)).flatten()
    }

    /// Which kept files are no longer there, read off the UI thread: at the
    /// start, when one is kept, and when the task's files come or go.
    pub(super) fn check_kept(&mut self, cx: &mut Context<Self>) {
        let paths: Vec<String> = self.kept.iter().filter_map(|k| k.path.clone()).collect();
        if paths.is_empty() {
            if !self.kept_gone.is_empty() {
                self.kept_gone.clear();
                cx.notify();
            }
            return;
        }
        let root = self.root.clone();
        self._kept_check = cx.spawn(async move |this, cx| {
            let gone: HashSet<String> = cx
                .background_spawn(async move {
                    paths.into_iter().filter(|p| matches!(crate::hostfs::stat(&root.join(p)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)).collect()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.kept_gone != gone {
                    this.kept_gone = gone;
                    cx.notify();
                }
            });
        });
    }
}

/// A file an agent presented, as the task keeps it: its path in the
/// worktree, one elsewhere copied into `.ideae/out/` first (not one
/// there already, nor one too large). Not for the UI thread.
fn presented(root: &std::path::Path, given: &str) -> Result<(String, Option<String>), String> {
    const MOST: u64 = 64 << 20;
    let given = given.trim();
    if given.is_empty() {
        return Err("an empty path".into());
    }
    let printed = std::path::PathBuf::from(given);
    let file = if printed.is_absolute() { crate::hostfs::rekey(root, printed) } else { root.join(given) };
    let stat = crate::hostfs::stat(&file).map_err(|e| format!("{given}: {e}"))?;
    if stat.dir {
        return Err(format!("{given} is a folder: present its files"));
    }
    if let Ok(rel) = file.strip_prefix(root) {
        if rel.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
            return Ok((rel.to_string_lossy().replace('\\', "/"), None));
        }
    }
    if stat.len > MOST {
        return Err(format!("{given} is larger than {} MB: not copied", MOST >> 20));
    }
    let bytes = crate::hostfs::read(&file).map_err(|e| format!("{given}: {e}"))?;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or_else(|| format!("{given}: no file name"))?;
    let out = root.join(ideae_core::out::OUT);
    if crate::hosts::is_remote(root) {
        crate::hostfs::run(root, "mkdir", &["-p", ideae_core::out::OUT], &[], None).map_err(|e| e.to_string())?;
    } else {
        std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        ideae_core::out::ensure_excluded(root);
    }
    // The same name taken by another file: "report-2.html".
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (name.clone(), String::new()),
    };
    for n in 1..100 {
        let candidate = if n == 1 { name.clone() } else { format!("{stem}-{n}{ext}") };
        let target = out.join(&candidate);
        match crate::hostfs::read(&target) {
            Ok(there) if there != bytes => continue,
            Ok(_) => {}
            Err(_) => crate::hostfs::write(&target, &bytes).map_err(|e| format!("{}: {e}", target.display()))?,
        }
        return Ok((format!("{}/{candidate}", ideae_core::out::OUT), Some(given.to_string())));
    }
    Err(format!("{given}: too many files named {name} in {}", ideae_core::out::OUT))
}

impl TaskView {
    /// Files an agent presents (`present_files`): kept under the task in the
    /// sidebar, the first opened when the user looks at the task.
    pub fn mcp_present(&mut self, paths: Vec<String>, in_view: bool, answer: async_channel::Sender<crate::mcp::Answer>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            let _ = answer.try_send(crate::mcp::Answer::error("No paths given."));
            return;
        }
        let root = self.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            let placed: Vec<Result<(String, Option<String>), String>> = cx.background_spawn(async move { paths.iter().map(|p| presented(&root, p)).collect() }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let mut told = Vec::new();
                let mut first = None;
                for place in &placed {
                    match place {
                        Ok((rel, copied)) => {
                            let kept = Kept { path: Some(rel.clone()), ..Default::default() };
                            match this.kept.iter_mut().find(|k| same(k, &kept)) {
                                // Found before, shown now: a row of its own.
                                Some(k) => k.found = false,
                                None => this.kept.push(kept.clone()),
                            }
                            first.get_or_insert(kept);
                            told.push(match copied {
                                Some(from) => format!("{rel} (copied from {from})"),
                                None => rel.clone(),
                            });
                        }
                        Err(e) => told.push(format!("not shown: {e}")),
                    }
                }
                if let Some(first) = first.clone() {
                    this.check_kept(cx);
                    cx.emit(TaskEvent::Kept);
                    if in_view {
                        this.show_kept(&first, window, cx);
                    }
                    cx.notify();
                }
                let text = format!("{} under the task in ideae's sidebar:\n{}", if first.is_some() { "Shown to the user" } else { "Nothing shown" }, told.join("\n"));
                let _ = answer.try_send(if first.is_some() { crate::mcp::Answer::ok(text) } else { crate::mcp::Answer::error(text) });
            });
        })
        .detach();
    }
}

/// Results found, the latest this many at most: the older leave the list (their files stay).
const FOUND_MOST: usize = 50;

fn cap_found(kept: &mut Vec<Kept>) {
    let mut over = kept.iter().filter(|k| k.found).count().saturating_sub(FOUND_MOST);
    kept.retain(|k| {
        let drop = over > 0 && k.found;
        over -= usize::from(drop);
        !drop
    });
}

/// An approved plan's text as the app writes it (task/steps.rs): `plan-<time>.md` at the folder's top.
fn is_plan_file(rel: &str) -> bool {
    rel.strip_prefix(ideae_core::out::OUT)
        .and_then(|r| r.strip_prefix("/plan-"))
        .and_then(|r| r.strip_suffix(".md"))
        .is_some_and(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
}

/// What of `.ideae/out/` changed since `since` (seconds since the epoch):
/// its files relative to the worktree, the most recent few. Not for the UI
/// thread.
fn new_results(root: &std::path::Path, since: u64) -> Vec<String> {
    const MOST: usize = 20;
    let out = root.join(ideae_core::out::OUT);
    let mut found: Vec<(u64, String)> = Vec::new();
    if crate::hosts::is_remote(root) {
        // By the host's own clock (it may differ from this machine's), and as BSD's find asks too.
        let minutes = (ideae_core::cut::now().saturating_sub(since) / 60 + 1).to_string();
        let Ok(listed) = crate::hostfs::run(root, "find", &[ideae_core::out::OUT, "-maxdepth", "3", "-type", "f", "-mmin", &format!("-{minutes}")], &[], None) else { return Vec::new() };
        found = String::from_utf8_lossy(&listed.stdout).lines().filter(|l| !l.trim().is_empty()).map(|l| (0, l.trim().trim_start_matches("./").to_string())).collect();
    } else {
        let mut dirs = vec![(out, 0)];
        while let Some((dir, depth)) = dirs.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten().take(500) {
                let Ok(meta) = entry.metadata() else { continue };
                if meta.is_dir() {
                    if depth < 2 {
                        dirs.push((entry.path(), depth + 1));
                    }
                    continue;
                }
                let at = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                if at >= since {
                    if let Ok(rel) = entry.path().strip_prefix(root) {
                        found.push((at, rel.to_string_lossy().replace('\\', "/")));
                    }
                }
            }
        }
    }
    // A file being written, an editor's swap: not a result.
    found.retain(|(_, rel)| !rel.rsplit('/').next().unwrap_or_default().starts_with('.'));
    found.sort();
    found.into_iter().rev().take(MOST).rev().map(|(_, rel)| rel).collect()
}

impl TaskView {
    /// At the end of a turn, what the agent put in `.ideae/out/` since the
    /// last is shown under the task, as `present_files` would (it may not
    /// have called it), without opening it.
    pub fn pick_up_results(&mut self, cx: &mut Context<Self>) {
        let (root, since) = (self.root.clone(), self.results_since);
        self.results_since = ideae_core::cut::now();
        cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move { new_results(&root, since) }).await;
            if found.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let mut added = false;
                // The approved plans the app keeps there are the Plan panel's.
                let plans: Vec<&str> = std::iter::once(this.steps.file.as_str()).chain(this.steps.past.iter().map(|p| p.file.as_str())).filter(|f| !f.is_empty()).collect();
                let found: Vec<String> = found.into_iter().filter(|rel| !plans.contains(&rel.as_str()) && !is_plan_file(rel)).collect();
                for rel in found {
                    let kept = Kept { path: Some(rel), found: true, ..Default::default() };
                    if !this.is_kept(&kept) {
                        this.kept.push(kept);
                        added = true;
                    }
                }
                cap_found(&mut this.kept);
                if added {
                    this.check_kept(cx);
                    cx.emit(TaskEvent::Kept);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use crate::state::Kept;

    /// A file of the worktree is shown where it is; one elsewhere is copied
    /// into `.ideae/out/`, a second of the same name beside it.
    /// What changed in `.ideae/out/` since a moment: its files, not the
    /// older ones nor a hidden one being written.
    #[test]
    fn the_results_of_a_turn_are_the_files_it_changed() {
        let root = std::env::temp_dir().join(format!("ideae-results-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let out = root.join(".ideae/out");
        std::fs::create_dir_all(out.join("shots")).unwrap();
        std::fs::write(out.join("old.md"), "before").unwrap();
        let old = std::fs::File::options().write(true).open(out.join("old.md")).unwrap();
        old.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(600)).unwrap();
        std::fs::write(out.join("report.md"), "now").unwrap();
        std::fs::write(out.join("shots/a.png"), "png").unwrap();
        std::fs::write(out.join(".report.md.swp"), "x").unwrap();
        let since = ideae_core::cut::now() - 60;
        let mut found = super::new_results(&root, since);
        found.sort();
        assert_eq!(found, [".ideae/out/report.md", ".ideae/out/shots/a.png"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_presented_file_is_kept_in_the_task_s_folder() {
        let dir = std::env::temp_dir().join(format!("ideae-present-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (root, elsewhere) = (dir.join("t"), dir.join("tmp"));
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::create_dir_all(elsewhere.join("b")).unwrap();
        std::fs::write(root.join("docs/plan.md"), "# plan").unwrap();
        std::fs::write(elsewhere.join("report.html"), "one").unwrap();
        std::fs::write(elsewhere.join("b/report.html"), "two").unwrap();
        assert_eq!(super::presented(&root, "docs/plan.md").unwrap(), ("docs/plan.md".to_string(), None));
        let abs = root.join("docs/plan.md").display().to_string();
        assert_eq!(super::presented(&root, &abs).unwrap().0, "docs/plan.md");
        let one = elsewhere.join("report.html").display().to_string();
        assert_eq!(super::presented(&root, &one).unwrap(), (".ideae/out/report.html".to_string(), Some(one.clone())));
        assert_eq!(super::presented(&root, &one).unwrap().0, ".ideae/out/report.html", "the same file again: the same copy");
        let two = elsewhere.join("b/report.html").display().to_string();
        assert_eq!(super::presented(&root, &two).unwrap().0, ".ideae/out/report-2.html");
        assert_eq!(std::fs::read_to_string(root.join(".ideae/out/report-2.html")).unwrap(), "two");
        assert!(super::presented(&root, "nowhere.md").is_err());
        assert!(super::presented(&root, "docs").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Found results are the latest few; those kept or shown stay whatever their number.
    #[test]
    fn found_results_are_the_latest() {
        let file = |n: usize, found: bool| Kept { path: Some(format!(".ideae/out/{n}.png")), found, ..Default::default() };
        let mut kept: Vec<Kept> = (0..super::FOUND_MOST + 5).map(|n| file(n, n != 2)).collect();
        super::cap_found(&mut kept);
        assert_eq!(kept.iter().filter(|k| k.found).count(), super::FOUND_MOST);
        assert!(kept.contains(&file(2, false)), "one kept by hand stays");
        assert!(!kept.contains(&file(0, true)) && kept.contains(&file(super::FOUND_MOST + 4, true)), "the oldest go");
    }

    /// The app's own approved plans are the Plan panel's: not found as results.
    #[test]
    fn an_approved_plan_is_no_result() {
        assert!(super::is_plan_file(".ideae/out/plan-1765400000.md"));
        assert!(!super::is_plan_file(".ideae/out/plan-of-the-login.md"));
        assert!(!super::is_plan_file(".ideae/out/shots/plan-1765400000.md"));
        assert!(!super::is_plan_file(".ideae/out/plan-.md"));
    }

    #[test]
    fn a_kept_tab_is_named_by_its_file_or_its_page() {
        let file = Kept { path: Some("queries/daily report.sql".into()), ..Default::default() };
        assert_eq!(file.name(), "daily report.sql");
        let page = Kept { url: Some("http://localhost:3000/".into()), title: "Dashboard".into(), ..Default::default() };
        assert_eq!(page.name(), "Dashboard");
        let untitled = Kept { url: Some("http://localhost:3000/".into()), ..Default::default() };
        assert_eq!(untitled.name(), "http://localhost:3000/");
        assert!(super::same(&file, &Kept { path: Some("queries/daily report.sql".into()), title: "other".into(), ..Default::default() }));
        // A page moved on its site is the same one kept: logged in, redirected.
        let moved = Kept { url: Some("http://localhost:3000/dashboard?tab=1".into()), ..Default::default() };
        assert!(super::same(&page, &moved));
        assert!(!super::same(&page, &Kept { url: Some("http://localhost:3001/".into()), ..Default::default() }));
        assert!(!super::same(&file, &page));
        assert_eq!(super::origin("https://example.com"), "https://example.com");
        assert_eq!(super::origin("https://exämple.com:8443/päth"), "https://exämple.com:8443");
    }
}
