use super::*;

// ---------------------------------------------------------------- the side

/// The panels of the side, in the order of their keys.
pub(super) const PANES: [RightPane; 8] = [RightPane::Changes, RightPane::Files, RightPane::Structure, RightPane::Run, RightPane::Database, RightPane::Http, RightPane::Tabs, RightPane::Plan];

/// How wide the strip of their marks is, at the window's edge.
const STRIP: f32 = 38.;

/// Which panels are of the lower half of the side (a bit each, by their
/// place in `PANES`), and how high that half is: the same in every task.
#[derive(Clone, Copy)]
pub struct SideLayout {
    pub below: u8,
    pub split: Option<Pixels>,
}
impl Global for SideLayout {}

impl SideLayout {
    /// `below` with the Tabs panel's bit as given.
    pub fn with_tabs(below: u8, tabs_below: bool) -> u8 {
        let bit = 1 << RightPane::Tabs as u8;
        if tabs_below { below | bit } else { below & !bit }
    }

    pub fn tabs_below(&self) -> bool {
        self.below & 1 << RightPane::Tabs as u8 != 0
    }
}

/// The app's own drawings, over the kit's: the marks of the side's strip, and the gutter's of a declaration's kin.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        macro_rules! ours {
            ($($name:literal),* $(,)?) => {
                match path {
                    $(concat!("side-icons/", $name, ".svg") => include_bytes!(concat!("../../assets/side-icons/", $name, ".svg")).as_slice(),)*
                    _ => return gpui_kit::assets::Assets.load(path),
                }
            };
        }
        let ours: &[u8] = ours!(
            "diff", "folder", "list-tree", "play", "locate-fixed", "chevrons-down-up", "folder-tree", "folder-plus",
            "plus", "globe", "history", "undo-2", "arrow-left", "arrow-right", "rotate-cw", "x",
            "square-dashed-mouse-pointer", "code-xml", "monitor-smartphone", "triangle-alert", "arrow-right-left",
            "lock-open", "variable", "arrow-down-a-z", "house", "square-plus", "archive-restore", "archive",
            "git-branch-minus", "settings", "message-circle-question-mark", "copy", "folder-open", "square-terminal",
            "pencil", "trash", "file-plus", "pin", "pin-off", "columns-2", "rows-2", "pause", "star", "star-off",
            "external-link", "rotate-ccw", "git-compare", "eye", "clock", "bot", "git-fork", "minus", "scissors", "clipboard-paste", "lightbulb", "shield", "send", "bookmark", "wand-sparkles", "database", "table", "layers", "notepad-text", "chevron-down", "chevron-right", "ellipsis", "search", "server", "check", "loader-circle", "file-x", "activity",
            "git-pull-request", "git-pull-request-draft", "git-pull-request-closed", "git-merge", "message-square", "git-branch",
            "maximize-2", "minimize-2", "panel-right-close", "panel-bottom-close", "panel-right", "chevrons-up-down", "check-check",
            "sliders-horizontal", "list-checks", "flask-conical", "languages", "paperclip",
            "hierarchy-o-up", "hierarchy-o-down", "hierarchy-o-both", "hierarchy-i-up", "hierarchy-i-down", "hierarchy-i-both",
            "hierarchy-o-down-light", "hierarchy-o-both-light", "hierarchy-i-down-light", "hierarchy-i-both-light",
        );
        Ok(Some(ours.into()))
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

impl Default for SideLayout {
    /// Changes and Files above, Structure, Run, Tabs and Plan below.
    fn default() -> Self {
        Self { below: 1 << RightPane::Structure as u8 | 1 << RightPane::Run as u8 | 1 << RightPane::Tabs as u8 | 1 << RightPane::Plan as u8, split: None }
    }
}

/// A panel's mark, taken by the pointer to the other half of the strip.
#[derive(Clone)]
struct DraggedMark(RightPane);

impl Render for DraggedMark {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_1p5()
            .px_2()
            .py_1()
            .text_sm()
            .rounded_md()
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().primary)
            .child(self.0.mark(cx.theme().foreground))
            .child(self.0.name())
    }
}

impl RightPane {
    /// The shortcut that shows it (Alt+1 to 5), told by Learn the keys.
    pub(super) fn shortcut(self) -> &'static str {
        match self {
            RightPane::Changes => "changes_panel",
            RightPane::Files => "files_panel",
            RightPane::Structure => "structure_panel",
            RightPane::Run => "run_panel",
            RightPane::Database => "database_panel",
            RightPane::Http => "http_panel",
            RightPane::Tabs => "tabs_panel",
            RightPane::Plan => "plan_panel",
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            RightPane::Changes => "Changes",
            RightPane::Files => "Files",
            RightPane::Structure => "Structure",
            RightPane::Run => "Run",
            RightPane::Database => "Database",
            RightPane::Http => "HTTP",
            RightPane::Tabs => "Tabs",
            RightPane::Plan => "Plan",
        }
    }

    /// Its mark: a drawing of Lucide's (assets/side-icons), in the color given.
    fn mark(self, color: Hsla) -> impl IntoElement {
        let drawing = match self {
            RightPane::Changes => "side-icons/diff.svg",
            RightPane::Files => "side-icons/folder.svg",
            RightPane::Structure => "side-icons/list-tree.svg",
            RightPane::Run => "side-icons/play.svg",
            RightPane::Database => "side-icons/database.svg",
            RightPane::Http => "side-icons/send.svg",
            RightPane::Tabs => "side-icons/layers.svg",
            RightPane::Plan => "side-icons/list-checks.svg",
        };
        svg().path(drawing).size(px(18.)).flex_none().text_color(color)
    }

    fn key(self) -> &'static str {
        match self {
            RightPane::Changes => "changes_panel",
            RightPane::Files => "files_panel",
            RightPane::Structure => "structure_panel",
            RightPane::Run => "run_panel",
            RightPane::Database => "database_panel",
            RightPane::Http => "http_panel",
            RightPane::Tabs => "tabs_panel",
            RightPane::Plan => "plan_panel",
        }
    }
}

impl TaskView {
    pub(super) fn below(pane: RightPane, cx: &App) -> bool {
        cx.try_global::<SideLayout>().copied().unwrap_or_default().below & (1 << pane as u8) != 0
    }

    /// Whether the panel is one of the two the side holds.
    pub(super) fn panel_open(&self, pane: RightPane) -> bool {
        self.side.contains(&Some(pane))
    }

    /// Whether the side's panels are there to be seen: in a narrow window
    /// they are over the task, on asking.
    pub(super) fn side_in_view(&self) -> bool {
        self.side.iter().any(Option::is_some) && (!self.narrow || self.side_over)
    }

    /// Whether the panel is drawn: held by the side, or come over the task
    /// from its mark.
    pub(super) fn panel_shown(&self, pane: RightPane) -> bool {
        self.side_peek == Some(pane) || (self.panel_open(pane) && self.side_in_view())
    }

    /// What a panel needs when it comes into view.
    fn panel_came(&mut self, pane: RightPane, cx: &mut Context<Self>) {
        self.fill_tree(cx);
        if pane == RightPane::Files && crate::state::with_settings(|s| s.tree_follows) {
            self.locate_in_tree(cx);
        }
        if pane == RightPane::Run {
            self.refresh_services(cx);
            self.watch_listening(cx);
        }
    }

    /// Whether the task has the panel: a chat's git is out of sight, its
    /// changes with it.
    pub(super) fn offers(&self, pane: RightPane) -> bool {
        !(self.chat && pane == RightPane::Changes)
    }

    /// A chat's side without what it does not offer: Files in its place.
    pub(crate) fn set_chat(&mut self, chat: bool, cx: &App) {
        self.chat = chat;
        if !chat {
            return;
        }
        let had = self.side.iter().any(Option::is_some);
        self.side = self.side.map(|pane| pane.filter(|pane| self.offers(*pane)));
        if had && !self.side.contains(&Some(RightPane::Files)) {
            self.side[usize::from(Self::below(RightPane::Files, cx))] = Some(RightPane::Files);
        }
        if !self.offers(self.keyed) {
            self.keyed = RightPane::Files;
        }
    }

    /// The panel takes its half of the side, in place of the one there.
    pub(super) fn open_panel(&mut self, pane: RightPane, cx: &mut Context<Self>) {
        if !self.offers(pane) {
            return;
        }
        let half = usize::from(Self::below(pane, cx));
        self.side[half] = Some(pane);
        self.side[1 - half] = self.side[1 - half].filter(|other| *other != pane);
        (self.side_peek, self.side_peek_wait) = (None, Task::ready(()));
        self.panel_came(pane, cx);
        cx.notify();
    }

    pub(super) fn close_panel(&mut self, pane: RightPane, cx: &mut Context<Self>) {
        for half in &mut self.side {
            *half = half.filter(|open| *open != pane);
        }
        // The tabs come back to the half another panel leaves.
        if pane != RightPane::Tabs {
            self.tabs_to_side(cx);
        }
        if self.side == [None, None] {
            self.side_over = false;
        }
        cx.notify();
    }

    /// A click on a panel's mark: there, it goes; not there, it comes.
    fn toggle_panel(&mut self, pane: RightPane, cx: &mut Context<Self>) {
        if self.panel_open(pane) && self.side_in_view() {
            self.close_panel(pane, cx);
        } else {
            self.side_over = true;
            self.open_panel(pane, cx);
        }
    }

    /// A panel is of the upper half or the lower in every task: one that
    /// was moved while this task was out of view goes where it belongs.
    pub(super) fn settle_side(&mut self, cx: &App) {
        for half in 0..2 {
            let Some(pane) = self.side[half].filter(|pane| usize::from(Self::below(*pane, cx)) != half) else { continue };
            self.side[half] = None;
            if self.side[1 - half].is_none() {
                self.side[1 - half] = Some(pane);
            }
        }
    }

    pub(super) fn move_panel(&mut self, pane: RightPane, below: bool, cx: &mut Context<Self>) {
        let mut layout = cx.try_global::<SideLayout>().copied().unwrap_or_default();
        layout.below = if below { layout.below | 1 << pane as u8 } else { layout.below & !(1 << pane as u8) };
        cx.set_global(layout);
        // Moved, it is shown where it went.
        self.side_over = true;
        self.open_panel(pane, cx);
        cx.refresh_windows();
    }

    /// The pointer came to a panel's mark, or left it and the panel: after
    /// a while the panel is over the task, or gone from there.
    pub(super) fn peek_panel(&mut self, want: Option<RightPane>, window: &mut Window, cx: &mut Context<Self>) {
        // Over the task only while the side holds nothing in view: a panel
        // put there by a click is not taken over by one the pointer passed.
        let want = want.filter(|_| !self.side_in_view());
        let rest = crate::state::with_settings(|s| s.rail_open_ms);
        // Set never to open: the marks are for clicking.
        if want == self.side_peek || (want.is_some() && rest == 0) {
            self.side_peek_wait = Task::ready(());
            return;
        }
        let wait = std::time::Duration::from_millis(if want.is_some() { u64::from(rest) } else { 300 });
        self.side_peek_wait = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // A row's menu is over the task, not over the panel: the pointer on it has not left.
            if want.is_none() {
                crate::sidebar::menu_waited_out(cx).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                // Not taken from under the keyboard: a commit message is being written there.
                if want.is_none() && this.peek_focus.contains_focused(window, cx) {
                    return;
                }
                this.side_peek = want;
                if let Some(pane) = want {
                    this.panel_came(pane, cx);
                }
                cx.notify();
            });
        });
    }

    /// The strip at the window's edge: a mark for each panel, those of the
    /// upper half above and those of the lower below. A click shows or
    /// hides a panel, the pointer resting on a mark brings it over the task.
    pub(super) fn render_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        // Each half takes a mark dropped on it: dragged there, a panel is of that half.
        let half = |below: bool, cx: &mut Context<Self>| {
            let over = cx.theme().accent;
            v_flex()
                .id(if below { "side-strip-below" } else { "side-strip-above" })
                .w_full()
                .flex_1()
                .min_h_0()
                .py_1()
                .gap_1()
                .items_center()
                .when(below, |half| half.justify_end())
                .drag_over::<DraggedMark>(move |half, mark, _, cx| if TaskView::below(mark.0, cx) != below { half.bg(over) } else { half })
                .on_drop(cx.listener(move |this, mark: &DraggedMark, _, cx| {
                    if Self::below(mark.0, cx) != below {
                        this.move_panel(mark.0, below, cx);
                    }
                }))
        };
        let mut halves = [half(false, cx), half(true, cx)];
        let tabs_mark = crate::state::with_settings(|s| s.tabs_in_side);
        for pane in PANES.into_iter().filter(|pane| (*pane != RightPane::Tabs || tabs_mark) && self.offers(*pane)) {
            let shown = self.panel_shown(pane);
            let below = Self::below(pane, cx);
            // What can be told without the panel: how many files changed (green when some are staged), how many services run.
            let told = match pane {
                RightPane::Changes if !self.diffs.files.is_empty() => Some((self.diffs.files.len().to_string(), if self.staged_paths().is_empty() { muted } else { crate::theme::signals(cx).good })),
                RightPane::Run => Some(self.running_services(cx).len()).filter(|running| *running > 0).map(|running| (running.to_string(), crate::theme::signals(cx).good)),
                // Steps done of the plan, or the reviewer at work.
                RightPane::Plan if self.reviewing() => Some(("…".to_string(), crate::theme::signals(cx).accent)),
                RightPane::Plan => Some(self.steps.done.len()).filter(|done| *done > 0).map(|done| (done.to_string(), muted)),
                _ => None,
            };
            let tip = SharedString::from(format!("{}  {}", pane.name(), crate::keymap::label(pane.key())));
            let task = cx.weak_entity();
            let mark = div()
                .id(("side-mark", pane as usize))
                .test_support()
                .w(px(30.))
                .py_1p5()
                .gap_0p5()
                .rounded_md()
                .flex()
                .flex_col()
                .items_center()
                .cursor_pointer()
                .when(shown, |mark| mark.bg(cx.theme().accent))
                .hover(|mark| mark.bg(cx.theme().accent))
                .child(pane.mark(if shown { cx.theme().foreground } else { muted }))
                // Over the drawing's corner, so a mark is as tall with a count as without.
                .when_some(told, |mark, (told, color)| {
                    mark.relative().child(
                        div()
                            .absolute()
                            .right(px(1.))
                            .bottom(px(1.))
                            .min_w(px(12.))
                            .px(px(2.))
                            .rounded(px(6.))
                            .bg(color)
                            .text_color(cx.theme().background)
                            .text_size(px(9.))
                            .line_height(px(12.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .flex()
                            .justify_center()
                            .child(told),
                    )
                })
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .on_hover(cx.listener(move |this, hovered: &bool, window, cx| this.peek_panel(hovered.then_some(pane), window, cx)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle_panel(pane, cx);
                    crate::learn::used(pane.shortcut(), window, cx);
                }))
                .on_drag(DraggedMark(pane), |mark, _, _, cx| cx.new(|_| mark.clone()))
                .context_menu(move |menu, _, _| {
                    let task = task.clone();
                    let to = if below { "Move to the upper half" } else { "Move to the lower half" };
                    // The same as dragging the mark there.
                    menu.item(gpui_kit::component::menu::PopupMenuItem::new(to).on_click(move |_, _, cx| {
                        let _ = task.update(cx, |task, cx| task.move_panel(pane, !below, cx));
                    }))
                });
            let at = usize::from(below);
            halves[at] = std::mem::replace(&mut halves[at], div().id("moved").flex().flex_col()).child(mark);
        }
        let [above, below] = halves;
        v_flex()
            .id("side-strip")
            .w(px(STRIP))
            .h_full()
            .flex_none()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(above)
            .child(below)
    }

    /// What a panel's title has to act on it: the buttons before its ×.
    fn panel_tools(&self, pane: RightPane, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let drawn = move |id: &'static str, drawing: &'static str, tip: &'static str| Button::new(id).xsmall().ghost().child(svg().path(drawing).size(px(14.)).text_color(muted)).tooltip(tip);
        // A switch kept in the settings: the same in every task, and after a restart.
        let (lit, dim) = (cx.theme().foreground, cx.theme().muted_foreground);
        let kept = |id: &'static str, drawing: &'static str, tip: &'static str, on: bool, set: fn(&mut crate::state::Settings, bool), cx: &mut Context<Self>| {
            Button::new(id)
                .xsmall()
                .ghost()
                .child(svg().path(drawing).size(px(14.)).text_color(if on { lit } else { dim }))
                .selected(on)
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut settings = crate::state::settings();
                    set(&mut settings, !on);
                    crate::state::set_settings(settings);
                    if id == "tree-follow" && !on {
                        this.locate_in_tree(cx);
                    }
                    cx.refresh_windows();
                }))
                .into_any_element()
        };
        let settings = crate::state::with_settings(|s| (s.changes_flat, s.tree_follows, s.structure_public, s.structure_no_fields, s.structure_sorted, (s.changes_tests_apart, s.changes_translations_apart), s.changes_staged_lists));
        match pane {
            // With files in one state only, the one button for all of them is here, not on a line of its own.
            RightPane::Changes => {
                let staged = self.diffs.files.iter().filter(|f| self.state_of(&f.path).staged).count();
                let unstaged = self.diffs.files.iter().filter(|f| self.state_of(&f.path).unstaged).count();
                let all = |stage: bool, cx: &mut Context<Self>| {
                    Button::new(if stage { "stage-all" } else { "unstage-all" })
                        .xsmall()
                        .ghost()
                        .label(if stage { "Stage all" } else { "Unstage all" })
                        .on_click(cx.listener(move |this, _, window, cx| this.stage_all(stage, window, cx)))
                        .into_any_element()
                };
                // The ⋯ of the list, as the sidebar has: how it is shown. There with no changes too,
                // so it is set before they come.
                let as_tree = !settings.0;
                let ((tests_apart, translations_apart), staged_lists) = (settings.5, settings.6);
                let task = cx.weak_entity();
                let view = Button::new("changes-view")
                    .xsmall()
                    .ghost()
                    .child(svg().path("side-icons/ellipsis.svg").size(px(14.)).text_color(muted))
                    .tooltip("How the changed files are listed")
                    .dropdown_menu(move |menu, _, _| {
                        // A switch: its box is there off too, not only its check mark when on.
                        let switch = |apart: bool, label: &'static str, set: fn(&mut crate::state::Settings, bool)| {
                            let task = task.clone();
                            gpui_kit::component::menu::PopupMenuItem::element(move |_, cx| {
                            let theme = cx.theme();
                            let (fg, border, primary) = (theme.foreground, theme.border, theme.primary);
                            h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .size(px(14.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(3.))
                                        .border_1()
                                        .border_color(if apart { primary } else { border })
                                        .when(apart, |b| b.bg(primary).child(svg().path("side-icons/check.svg").size(px(11.)).text_color(theme.primary_foreground))),
                                )
                                .child(div().text_color(fg).child(label))
                            })
                            .on_click(move |_, _, cx| {
                                let mut settings = crate::state::settings();
                                set(&mut settings, !apart);
                                crate::state::set_settings(settings);
                                let _ = task.update(cx, |this, cx| this.reorder_diffs(cx));
                                cx.refresh_windows();
                            })
                        };
                        menu.item(switch(as_tree, "As a tree of folders, here and beside a diff", |s, on| s.changes_flat = !on))
                            .item(switch(staged_lists, "Staged and not staged as two lists", |s, on| s.changes_staged_lists = on))
                            .item(switch(tests_apart, "Tests apart, at the end", |s, on| s.changes_tests_apart = on))
                            .item(switch(translations_apart, "Translations apart, at the end", |s, on| s.changes_translations_apart = on))
                    })
                    .into_any_element();
                if !self.two_lists() {
                    return vec![view];
                }
                match (staged, unstaged) {
                    (0, 1..) => vec![view, all(true, cx)],
                    (1.., 0) => vec![view, all(false, cx)],
                    _ => vec![view],
                }
            }
            RightPane::Files => vec![
                kept("tree-follow", "side-icons/arrow-right-left.svg", "Follow the file in the editor", settings.1, |s, on| s.tree_follows = on, cx),
                drawn("tree-locate", "side-icons/locate-fixed.svg", "Show the file in the editor")
                    .on_click(cx.listener(|this, _, _, cx| this.locate_in_tree(cx)))
                    .into_any_element(),
                drawn("tree-collapse", "side-icons/chevrons-down-up.svg", "Close every folder")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.files_tree.expanded.clear();
                        this.files_tree.tree_stale = true;
                        this.fill_tree(cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            ],
            // Its switches are of a file's outline.
            RightPane::Structure if self.agent_in_view().is_some() => Vec::new(),
            RightPane::Structure => vec![
                kept("structure-public", "side-icons/lock-open.svg", "Only what is public", settings.2, |s, on| s.structure_public = on, cx),
                kept("structure-fields", "side-icons/variable.svg", "Fields, constants and variables too", !settings.3, |s, on| s.structure_no_fields = !on, cx),
                kept("structure-sorted", "side-icons/arrow-down-a-z.svg", "By name, not as in the file", settings.4, |s, on| s.structure_sorted = on, cx),
            ],
            RightPane::Run => Vec::new(),
            RightPane::Database => self.db_panel_tools(cx),
            RightPane::Http => self.http_panel_tools(cx),
            RightPane::Tabs => Vec::new(),
            RightPane::Plan => self.plan_panel_tools(cx),
        }
    }

    /// The Files panel opens the folders down to the file in the editor,
    /// and has it chosen and in view.
    pub(super) fn locate_in_tree(&mut self, cx: &mut Context<Self>) {
        let Some((_, file)) = self.structure_target() else { return };
        let path = file.read(cx).path.clone();
        self.locate_path(&path, cx);
    }

    /// Show in Files: the panel comes, with the file or folder chosen in it.
    pub(super) fn show_in_files(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        self.side_over = true;
        self.open_panel(RightPane::Files, cx);
        self.locate_path(path, cx);
    }

    fn locate_path(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let Ok(relative) = path.strip_prefix(&self.root).map(|path| path.to_string_lossy().replace('\\', "/")) else { return };
        for (slash, _) in relative.match_indices('/') {
            self.files_tree.expanded.insert(format!("{}/", &relative[..slash]).into());
        }
        self.files_tree.tree_stale = true;
        self.fill_tree(cx);
        let found = gpui_kit::component::tree::TreeItem::new(relative.clone(), relative);
        self.tree.update(cx, |tree, cx| {
            // Chosen already, it was opened from here: the tree stays as it is under the pointer.
            if tree.selected_item().is_some_and(|chosen| chosen.id == found.id) {
                return;
            }
            tree.set_selected_item(Some(&found), cx);
            if let Some(ix) = tree.selected_index() {
                tree.scroll_to_item(ix, ScrollStrategy::Center);
            }
        });
        cx.notify();
    }

    /// One panel: its name, what acts on it, and what it shows.
    fn render_panel(&self, pane: RightPane, cx: &mut Context<Self>) -> AnyElement {
        let name = match pane {
            // What it shows over an agent's tab, where no file has an outline.
            RightPane::Structure if self.agent_in_view().is_some() => if self.chat_in_view().is_some() { "STRUCTURE · PROMPTS" } else { "STRUCTURE · PLAN" }.to_string(),
            RightPane::Changes if !self.diffs.files.is_empty() => {
                let viewed = (0..self.diffs.files.len()).filter(|&ix| self.is_viewed(ix)).count();
                if viewed > 0 { format!("CHANGES ({}) · {viewed} viewed", self.diffs.files.len()) } else { format!("CHANGES ({})", self.diffs.files.len()) }
            }
            _ => pane.name().to_uppercase(),
        };
        // Over the boxes of its files, in their column.
        let all = (pane == RightPane::Changes && !self.two_lists()).then(|| self.render_tick_all(cx)).flatten();
        let title = h_flex()
            .flex_none()
            .h(px(26.))
            .map(|title| if all.is_some() { title } else { title.pl_3() })
            .pr_1()
            .gap_1()
            // The ground of the tab bar: a panel's title is told from what the panel above ends with.
            .bg(cx.theme().tab_bar)
            .border_b_1()
            .border_color(cx.theme().border)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .children(all)
            .child(div().flex_1().min_w_0().truncate().child(name))
            // No × of its own: its mark in the strip hides it, and one over the task goes as the pointer leaves.
            .children(self.panel_tools(pane, cx));
        let panel = v_flex()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            // The arrows go to the panel last clicked in.
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                if this.keyed != pane {
                    this.keyed = pane;
                    cx.notify();
                }
            }))
            .child(title);
        match pane {
            RightPane::Run => panel.child(with_scrollbar(self.render_run_panel(cx), &self.run_scroll)),
            RightPane::Database => panel.child(self.render_db_panel(cx)),
            RightPane::Http => panel.child(with_scrollbar(self.render_http_panel(cx), &self.http_scroll)),
            RightPane::Tabs => panel.child(with_scrollbar(self.render_tab_list(cx), &self.tabs_scroll)),
            RightPane::Plan => panel.child(with_scrollbar(self.render_plan_panel(&self.plan_scroll, cx), &self.plan_scroll)),
            RightPane::Files => panel.child(self.render_tree(cx)),
            RightPane::Structure => panel.child(self.render_structure(cx)),
            // A chat's files are no work to commit: it has no project.
            RightPane::Changes => panel.child(self.render_change_lists(cx)).when(!self.chat, |panel| panel.child(self.render_commit_box(cx))),
        }
        .into_any_element()
    }

    /// The panels the side holds: one, or one above another with a border
    /// to drag between them.
    pub(super) fn render_side(&self, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        let halves: AnyElement = match self.side {
            [Some(above), Some(below)] => gpui_kit::component::resizable::v_resizable("side-halves")
                .on_resize(|state, _, cx| {
                    if let Some(height) = state.read(cx).sizes().get(1).copied() {
                        let mut layout = cx.try_global::<SideLayout>().copied().unwrap_or_default();
                        layout.split = Some(height);
                        cx.set_global(layout);
                    }
                })
                .child(resizable_panel().child(self.render_panel(above, cx)))
                .child(
                    resizable_panel()
                        .size(cx.try_global::<SideLayout>().and_then(|layout| layout.split).unwrap_or(px(260.)))
                        .size_range(px(80.)..px(4000.))
                        // A line as wide as the one between the sidebar and the tabs: where one panel ends and the other begins.
                        .child(div().size_full().border_t_2().border_color(border).child(self.render_panel(below, cx))),
                )
                .into_any_element(),
            [Some(pane), None] | [None, Some(pane)] => self.render_panel(pane, cx),
            [None, None] => div().into_any_element(),
        };
        v_flex()
            .id("changed-files")
            .track_focus(&self.side_focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| this.side_key(e, window, cx)))
            .size_full()
            // Air: no line between the task and its side: they are apart by their grounds and the room between.
            .when(!crate::style::look().plates, |side| side.border_l_2().border_color(border))
            .child(halves)
            .into_any_element()
    }

    /// A panel come over the task from its mark: there while the pointer
    /// is on it or the keyboard in it.
    pub(super) fn render_peek(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pane = self.side_peek?;
        let width = cx.try_global::<SidePanelWidth>().map_or(px(300.), |width| width.0);
        Some(
            div()
                .id("side-peek")
                .test_support()
                .track_focus(&self.peek_focus)
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| this.side_key(e, window, cx)))
                .absolute()
                .top_0()
                .right_0()
                .h_full()
                .w(width)
                .bg(cx.theme().background)
                .border_l_1()
                .border_color(cx.theme().border)
                .shadow_lg()
                .occlude()
                .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                    let want = this.side_peek.filter(|_| *hovered);
                    this.peek_panel(want, window, cx)
                }))
                .child(self.render_panel(pane, cx))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::AssetSource as _;

    #[test]
    fn the_menus_marks_are_there() {
        for name in ["house", "square-plus", "archive-restore", "archive", "git-branch-minus", "settings", "message-circle-question-mark"] {
            let path = format!("side-icons/{name}.svg");
            assert!(super::Assets.load(&path).ok().flatten().is_some(), "{path}");
        }
    }

    #[test]
    fn every_side_icon_is_served() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/side-icons");
        for entry in std::fs::read_dir(&dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            if !name.ends_with(".svg") {
                continue;
            }
            let served = super::Assets.load(&format!("side-icons/{name}")).ok().flatten();
            assert_eq!(served.as_deref(), Some(std::fs::read(dir.join(&name)).unwrap().as_slice()), "{name} is not in Assets' list");
        }
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::{PANES, ShowSidePanel};

    /// What Learn the keys tells of a panel's mark is the key that shows it.
    #[test]
    fn a_panel_s_shortcut_shows_that_panel() {
        for (ix, pane) in PANES.iter().enumerate() {
            let shortcut = crate::keymap::find(pane.shortcut()).expect("a shortcut in keymap.rs");
            assert!(shortcut.action().partial_eq(&ShowSidePanel(ix)), "{} for {}", shortcut.id, pane.name());
        }
    }
}

/// What scrolls, with its bar over its right edge, as the other panels have it.
fn with_scrollbar(content: AnyElement, scroll: &ScrollHandle) -> AnyElement {
    div().relative().flex_1().min_h_0().child(content).child(gpui_kit::component::scroll::Scrollbar::vertical(scroll)).into_any_element()
}
