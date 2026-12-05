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

#[cfg(test)]
mod tests {
    use crate::state::Kept;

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
