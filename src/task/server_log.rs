//! A language server's log in a tab: what it printed and told, read-only,
//! written on as it comes; at its end the view follows it.

use super::*;
use std::sync::Weak;

use crate::lsp_log::ServerLog;

/// How often an open log tab of a task in view looks for new lines: a counter compared.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// The tab holds at most twice the log's own bound, then is written anew from it.
const MOST_SHOWN: usize = 2 * crate::lsp_log::MAX_BYTES;

/// A task's server: its program and the folder it serves.
pub type ServerKey = (&'static str, PathBuf);

pub struct ServerLogView {
    pub key: ServerKey,
    task: WeakEntity<TaskView>,
    client: Weak<crate::lsp::LspClient>,
    log: Arc<ServerLog>,
    seen: u64,
    shown: usize,
    editor: Entity<EditorState>,
    _follow: Task<()>,
}

impl ServerLogView {
    pub fn new(key: ServerKey, task: WeakEntity<TaskView>, log: Arc<ServerLog>, client: Weak<crate::lsp::LspClient>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| EditorState::new(window, cx).language("text").line_number(false).indent_guides(false).soft_wrap(true));
        editor.update(cx, |state, cx| state.set_readonly(true, cx));
        let follow = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(LOOK_EVERY).await;
            if this.update_in(cx, |this, window, cx| this.look(window, cx)).is_err() {
                return;
            }
        });
        let mut view = Self { key, task, client, log, seen: 0, shown: 0, editor, _follow: follow };
        view.take_new(window, cx);
        view
    }

    /// While its task is in view: what came, and a server started in place of the one shown.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.task.upgrade() else { return self.take_new(window, cx) };
        let task = task.read(cx);
        if !task.visible {
            return;
        }
        let shown = self.client.upgrade();
        let newer = task.lsp.entries().into_iter().find(|(key, c)| *key == self.key && !c.is_gone() && !shown.as_ref().is_some_and(|s| Arc::ptr_eq(s, c))).map(|(_, c)| c);
        match newer {
            Some(client) => self.follow(&client, window, cx),
            None => self.take_new(window, cx),
        }
    }

    /// The server started again: its new log, after a line that says so.
    pub fn follow(&mut self, client: &Arc<crate::lsp::LspClient>, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_log(client.log.clone(), Arc::downgrade(client), window, cx);
    }

    fn follow_log(&mut self, log: Arc<ServerLog>, client: Weak<crate::lsp::LspClient>, window: &mut Window, cx: &mut Context<Self>) {
        if Arc::ptr_eq(&self.log, &log) {
            return;
        }
        // The old server's last lines, its end among them, before the new one's.
        self.take_new(window, cx);
        self.client = client;
        self.log = log;
        self.seen = 0;
        self.append("\n──────── started again ────────\n", window, cx);
        self.take_new(window, cx);
    }

    /// Another server of the task: its log alone.
    pub fn show(&mut self, key: ServerKey, client: &Arc<crate::lsp::LspClient>, window: &mut Window, cx: &mut Context<Self>) {
        if self.key == key && Arc::ptr_eq(&self.log, &client.log) {
            return;
        }
        self.key = key;
        self.client = Arc::downgrade(client);
        self.log = client.log.clone();
        self.seen = 0;
        self.shown = 0;
        self.editor.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.take_new(window, cx);
    }

    fn take_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.log.added() == self.seen {
            return;
        }
        let since = self.log.since(self.seen);
        self.seen = since.seen;
        if since.lines.is_empty() {
            return;
        }
        let mut text = since.lines.join("\n");
        text.push('\n');
        if since.cut || self.shown + text.len() > MOST_SHOWN {
            // Written anew from the log, its bound kept; the undo of before goes with it.
            let mut all = self.log.since(0).lines.join("\n");
            all.push('\n');
            self.shown = all.len();
            self.editor.update(cx, |state, cx| {
                state.set_value(all, window, cx);
                let last = state.text().lines_len().saturating_sub(1);
                state.jump_to_position(Position::new(last as u32, 0), 1., window, cx);
            });
            return cx.notify();
        }
        self.append(&text, window, cx);
    }

    fn append(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.shown += text.len();
        self.editor.update(cx, |state, cx| {
            let end = state.text().len();
            // At its end, or never moved from there: it follows what comes.
            let following = state.cursor() == end;
            state.replace_from_outside(end..end, text, window, cx);
            if following {
                let last = state.text().lines_len().saturating_sub(1);
                state.jump_to_position(Position::new(last as u32, 0), 1., window, cx);
            }
        });
        cx.notify();
    }
}

/// Of servers of one program, each named with its folder.
fn label(key: &ServerKey, keys: &[ServerKey], root: &std::path::Path) -> String {
    let (program, folder) = key;
    if keys.iter().filter(|(p, _)| p == program).count() < 2 {
        return program.to_string();
    }
    let shown = folder.strip_prefix(root).unwrap_or(folder).display().to_string();
    format!("{program} @ {}", if shown.is_empty() { "." } else { &shown })
}

impl Render for ServerLogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let task = self.task.clone();
        let name = task.upgrade().map(|t| {
            let t = t.read(cx);
            let keys: Vec<ServerKey> = t.lsp.entries().into_iter().map(|(k, _)| k).collect();
            label(&self.key, &keys, &t.root)
        });
        let servers = Button::new("server-log-pick").xsmall().ghost().label(format!("{} ▾", name.unwrap_or_else(|| self.key.0.to_string()))).dropdown_menu({
            let task = task.clone();
            move |mut menu, _, cx| {
                let Some(task) = task.upgrade() else { return menu };
                for (key, name, state) in task.read(cx).language_servers() {
                    let task = task.downgrade();
                    menu = menu.item(gpui_kit::component::menu::PopupMenuItem::new(format!("{name} — {state}")).on_click(move |_, window, cx| {
                        let _ = task.update(cx, |t, cx| t.show_server_log(Some(key.clone()), window, cx));
                    }));
                }
                menu
            }
        });
        let key = self.key.clone();
        let restart = Button::new("server-log-restart").xsmall().ghost().label("Restart").tooltip(format!("Start {} again: for every task of the project it serves", key.0)).on_click(move |_, _, cx| {
            let _ = task.update(cx, |t, cx| t.restart_language_server(Some(key.clone()), cx));
        });
        v_flex()
            .size_full()
            .child(h_flex().flex_none().gap_1().px_2().py_1().border_b_1().border_color(cx.theme().border).child(servers).child(restart))
            .child(div().flex_1().min_h_0().child(Editor::new(&self.editor).size_full()))
    }
}

impl TaskView {
    /// The task's servers, each with its name and how it is: for the log tab's switch.
    pub(super) fn language_servers(&self) -> Vec<(ServerKey, String, String)> {
        let mut entries = self.lsp.entries();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let keys: Vec<ServerKey> = entries.iter().map(|(k, _)| k.clone()).collect();
        entries
            .into_iter()
            .map(|(key, client)| {
                let state = if client.is_gone() {
                    "ended".to_string()
                } else {
                    client.busy().map_or_else(|| "running".to_string(), |work| format!("{work}…"))
                };
                let name = label(&key, &keys, &self.root);
                (key, name, state)
            })
            .collect()
    }

    fn key_of(&self, client: &Arc<crate::lsp::LspClient>) -> Option<ServerKey> {
        self.lsp.entries().into_iter().find(|(_, c)| Arc::ptr_eq(c, client)).map(|(k, _)| k)
    }

    /// The server of the file in front, or the one the log tab shows, or the task's first.
    fn server_in_hand(&self, cx: &App) -> Option<ServerKey> {
        let front = self.focused_ix().and_then(|ix| match &self.tabs[ix].kind {
            TabKind::File(file) => file.read(cx).lsp_client.as_ref().and_then(|c| self.key_of(c)),
            TabKind::ServerLog(view) => Some(view.read(cx).key.clone()),
            _ => None,
        });
        front.or_else(|| self.lsp.entries().into_iter().map(|(k, _)| k).min())
    }

    fn client_of(&self, key: &ServerKey) -> Option<Arc<crate::lsp::LspClient>> {
        self.lsp.entries().into_iter().find(|(k, _)| k == key).map(|(_, c)| c)
    }

    /// Its log in the task's one log tab, opened or brought to the front.
    pub fn show_server_log(&mut self, key: Option<ServerKey>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, client)) = key.or_else(|| self.server_in_hand(cx)).and_then(|k| Some((k.clone(), self.client_of(&k)?))) else {
            window.push_notification(gpui_kit::component::notification::Notification::info("No language server runs in this task."), cx);
            return;
        };
        if let Some(ix) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::ServerLog(_))) {
            if let TabKind::ServerLog(view) = &self.tabs[ix].kind {
                view.update(cx, |v, cx| v.show(key, &client, window, cx));
            }
            return self.activate(ix, window, cx);
        }
        let task = cx.weak_entity();
        let view = cx.new(|cx| ServerLogView::new(key, task, client.log.clone(), Arc::downgrade(&client), window, cx));
        self.place_tab(TabItem::new("Language servers", TabKind::ServerLog(view)), super::OpenAs::Kept, window, cx);
    }

    /// The log of the server a file has.
    pub fn show_log_of(&mut self, client: &Arc<crate::lsp::LspClient>, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key_of(client);
        self.show_server_log(key, window, cx);
    }

    pub fn restart_client(&mut self, client: &Arc<crate::lsp::LspClient>, cx: &mut Context<Self>) {
        cx.emit(TaskEvent::RestartServer(client.clone()));
    }

    /// Ends the server and starts it again, for every task it serves.
    pub fn restart_language_server(&mut self, key: Option<ServerKey>, cx: &mut Context<Self>) {
        let Some(client) = key.or_else(|| self.server_in_hand(cx)).and_then(|k| self.client_of(&k)) else { return };
        cx.emit(TaskEvent::RestartServer(client));
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Weak};

    use gpui_kit::WeakEntity;

    use super::{LOOK_EVERY, ServerLog, ServerLogView, label};

    #[test]
    fn servers_of_one_program_are_told_apart_by_their_folder() {
        let root = PathBuf::from("/w");
        let keys = vec![("rust-analyzer", root.join("a")), ("rust-analyzer", root.join("b")), ("gopls", root.clone())];
        assert_eq!(label(&keys[1], &keys, &root), "rust-analyzer @ b");
        assert_eq!(label(&keys[2], &keys, &root), "gopls");
    }

    #[gpui_kit::test]
    fn a_log_tab_writes_on_and_starts_over_with_a_new_server(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        let first: Arc<ServerLog> = Arc::default();
        first.add("starting");
        let key = ("kotlin-lsp", PathBuf::from("/w"));
        let window = cx.add_window(|window, cx| ServerLogView::new(key.clone(), WeakEntity::new_invalid(), first.clone(), Weak::new(), window, cx));
        let text = |cx: &mut gpui_kit::TestAppContext| window.update(cx, |v, _, cx| v.editor.read(cx).text().to_string()).unwrap();
        assert!(text(cx).contains("starting"));
        first.add("[error] something — сломалось 🎉");
        cx.executor().advance_clock(LOOK_EVERY);
        cx.run_until_parked();
        assert!(text(cx).contains("сломалось 🎉"));
        let again: Arc<ServerLog> = Arc::default();
        again.add("second");
        window.update(cx, |v, window, cx| v.follow_log(again.clone(), Weak::new(), window, cx)).unwrap();
        let shown = text(cx);
        assert!(shown.contains("started again") && shown.ends_with("second\n") && shown.contains("starting"), "{shown}");
    }
}
