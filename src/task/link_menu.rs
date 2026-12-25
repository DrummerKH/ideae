//! A right click on a link of a terminal, a chat or a page of Markdown: a menu
//! of where to open it, here or outside.

use super::*;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

/// What a link that was right-clicked leads to.
pub(super) enum Linked {
    /// `path[:line]`, as printed, from the folder a terminal is in.
    Path { target: String, cwd: Option<PathBuf> },
    Url(String),
}

/// The menu of a link while it is open: where, and what had the keyboard before.
pub(super) struct LinkMenu {
    menu: Entity<PopupMenu>,
    at: Point<Pixels>,
    _closed: gpui_kit::Subscription,
}

impl TaskView {
    /// A link of a terminal's output: a `file://` one is a file of here.
    pub(super) fn terminal_link_menu(&mut self, url: &str, cwd: Option<PathBuf>, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let linked = match url.strip_prefix(gpui_cn::terminal::PATH_SCHEME) {
            Some(target) => Linked::Path { target: target.to_string(), cwd },
            None => match crate::deep_link::file_url_target(url).filter(|_| url.starts_with("file://")) {
                Some((path, line)) => Linked::Path { target: format!("{}{}", path.display(), line.map(|n| format!(":{n}")).unwrap_or_default()), cwd: None },
                None => Linked::Url(url.to_string()),
            },
        };
        self.link_menu(linked, at, window, cx);
    }

    pub(super) fn link_menu(&mut self, linked: Linked, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        match linked {
            Linked::Url(url) => {
                let view = cx.weak_entity();
                let remote = crate::hosts::is_remote(&self.root);
                self.open_link_menu(at, window, cx, move |menu| url_items(menu, view, url, remote));
            }
            Linked::Path { target, cwd } => {
                let target = self.named_target(&target);
                let line = split_line(&target).1;
                let found = self.find_path(&target, cwd, cx);
                cx.spawn_in(window, async move |this, cx| {
                    let found = found.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if !this.visible {
                            return;
                        }
                        let view = cx.weak_entity();
                        this.open_link_menu(at, window, cx, move |menu| path_items(menu, view, &target, found, line));
                    });
                })
                .detach();
            }
        }
    }

    fn open_link_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>, items: impl FnOnce(PopupMenu) -> PopupMenu + 'static) {
        // Over a menu still open, what had the keyboard is what had it before that one.
        let before = match self.link_menu.take() {
            Some(_) => self.link_menu_before.take(),
            None => window.focused(cx),
        };
        self.link_menu_before = before;
        let menu = PopupMenu::build(window, cx, move |menu, _, _| items(menu));
        let closed = cx.subscribe_in(&menu, window, |this, menu, _: &DismissEvent, window, cx| {
            // One opened since is not this one's to close.
            if this.link_menu.as_ref().is_none_or(|open| open.menu != *menu) {
                return;
            }
            let held = menu.focus_handle(cx).contains_focused(window, cx);
            this.link_menu = None;
            // Only what still has the keyboard gives it back: Open has moved it to the file.
            if let Some(before) = this.link_menu_before.take().filter(|_| held) {
                before.focus(window, cx);
            }
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.link_menu = Some(LinkMenu { menu, at, _closed: closed });
        cx.notify();
    }

    pub(super) fn render_link_menu(&self) -> Option<AnyElement> {
        let open = self.link_menu.as_ref()?;
        Some(deferred(anchored().position(open.at).snap_to_window_with_margin(px(8.)).child(open.menu.clone())).with_priority(1).into_any_element())
    }
}

fn path_items(menu: PopupMenu, view: WeakEntity<TaskView>, target: &str, found: Option<(PathBuf, bool)>, line: u32) -> PopupMenu {
    let icon = crate::sidebar::menu_icon;
    // Nothing there by that name: what is printed is all there is to take.
    let Some((path, folder)) = found else {
        return menu.item(crate::copying::item("Copy path", split_line(target).0).icon(icon("copy")));
    };
    if folder {
        return menu.item(file_tree::reveal_item(path.clone(), true)).item(crate::copying::item("Copy path", path.to_string_lossy()).icon(icon("copy")));
    }
    let opened = path.clone();
    let menu = menu.item(PopupMenuItem::new("Open").on_click(move |_, window, cx| {
        let _ = view.update(cx, |t, cx| t.open_file(opened.clone(), line.saturating_sub(1), window, cx));
    }));
    if crate::hosts::is_remote(&path) {
        let there = crate::hosts::there(&path);
        return menu.item(crate::copying::item("Copy path", there.to_string_lossy()).icon(icon("copy")));
    }
    file_tree::outside_items(menu, path, line)
}

fn url_items(menu: PopupMenu, view: WeakEntity<TaskView>, url: String, remote: bool) -> PopupMenu {
    let icon = crate::sidebar::menu_icon;
    let web = url.starts_with("https://") || url.starts_with("http://");
    let local = crate::browser::is_local(&url);
    let (inside, outside) = (url.clone(), url.clone());
    menu.when(local || (web && crate::browser::user_browser_here()), |menu| {
        menu.item(PopupMenuItem::new("Open in a tab").icon(icon("globe")).on_click(move |_, window, cx| {
            let _ = view.update(cx, |t, cx| match local {
                true => t.show_url(&inside, window, cx),
                false => t.show_page(&inside, true, window, cx),
            });
        }))
    })
    // An address of a remote task's own machine is not this one's.
    .when(!(remote && (local || url.starts_with("file:"))), |menu| {
        let label = if web { "Open in the system's browser" } else { "Open in the system app" };
        menu.item(PopupMenuItem::new(label).icon(icon("external-link")).on_click(move |_, _, cx| cx.open_url(&outside)))
    })
    .item(crate::copying::item("Copy address", url).icon(icon("copy")))
}
