//! One line of the Database panel, drawn: only those in view are.

use super::*;

const LINE: f32 = 24.;

/// What a line is drawn with, besides what it says. `mark`: selected, and whether the keyboard is there.
struct Look<'a> {
    line: &'a Line,
    icon: &'static str,
    color: Hsla,
    name: String,
    detail: Option<String>,
    mark: Option<bool>,
    view: &'a WeakEntity<TaskView>,
}

fn row(look: Look, cx: &App) -> Stateful<Div> {
    let muted = cx.theme().muted_foreground;
    let id = look.line.id().unwrap_or_default();
    // A line that does one thing does it at a click.
    let at_once = matches!(look.line, Line::More { .. } | Line::Others { .. });
    let (select, toggle) = ((look.view.clone(), look.line.clone()), (look.view.clone(), look.line.clone()));
    let arrow = match look.line.is_open() {
        Some(true) => "▾",
        Some(false) => "▸",
        None => "",
    };
    h_flex()
        .id(SharedString::from(id.clone()))
        .group("db-row")
        .w_full()
        .h(px(LINE))
        .pl(px(2. + look.line.depth() as f32 * 14.))
        .pr_2()
        .cursor_pointer()
        .hover(|row| row.bg(cx.theme().accent))
        .when_some(look.mark, |row, keyboard| row.bg(cx.theme().accent).when(keyboard, |row| row.border_l_2().border_color(cx.theme().primary)))
        .on_click(move |e, window, cx| {
            let (view, line) = &select;
            let _ = view.update(cx, |t, cx| {
                t.db_select(line, window, cx);
                if e.click_count() == if at_once { 1 } else { 2 } {
                    t.db_enter(line, window, cx);
                }
            });
        })
        .child(
            div()
                .id(SharedString::from(format!("{id}-arrow")))
                .test_support()
                .flex_none()
                .w(px(20.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(muted)
                .child(arrow)
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let (view, line) = &toggle;
                    let _ = view.update(cx, |t, cx| t.db_toggle(line, cx));
                }),
        )
        .child(svg().path(look.icon).size(px(14.)).flex_none().text_color(look.color))
        .child(div().flex_none().max_w_full().truncate().pl_1p5().child(look.name))
        .when_some(look.detail, |row, detail| row.child(div().min_w_0().truncate().pl_1p5().text_xs().text_color(muted).child(detail)))
}

/// A console on the line, by a mark that comes under the pointer.
fn console(row: Stateful<Div>, id: String, database: Option<String>, view: &WeakEntity<TaskView>, cx: &App) -> Stateful<Div> {
    let view = view.clone();
    let name = SharedString::from(format!("db-console-{id}-{}", database.as_deref().unwrap_or_default()));
    row.child(div().flex_1()).child(
        div().flex_none().invisible().group_hover("db-row", |mark| mark.visible()).child(
            Button::new(name).xsmall().ghost().child(svg().path("side-icons/square-terminal.svg").size(px(14.)).text_color(cx.theme().muted_foreground)).tooltip("New console").on_click(move |_, window, cx| {
                cx.stop_propagation();
                let _ = view.update(cx, |t, cx| t.db_console(id.clone(), database.clone(), None, window, cx));
            }),
        ),
    )
}

pub(super) fn line(line: &Line, ix: usize, mark: Option<bool>, view: &WeakEntity<TaskView>, cx: &mut App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let look = |icon: &'static str, color: Hsla, name: String, detail: Option<String>| Look { line, icon, color, name, detail, mark, view };
    let plain = |depth: usize| h_flex().h(px(LINE)).pl(px(22. + depth as f32 * 14.)).pr_2().gap_1p5();
    match line {
        Line::Group { production: false } => div().h(px(LINE)).px_3().pt_2().text_xs().text_color(muted).child("DEVELOPMENT").into_any_element(),
        Line::Group { production: true } => {
            div().id("db-group-production").test_support().h(px(LINE)).px_3().pt_2().text_xs().text_color(crate::theme::signals(cx).bad).child("PRODUCTION").into_any_element()
        }
        Line::Others { count, .. } => row(look("side-icons/server.svg", muted, crate::db::seen::more(*count), None), cx).test_support().into_any_element(),
        Line::Connection { id, name, detail, color, production, .. } => {
            let color = config::hue(*color).unwrap_or(if *production { crate::theme::signals(cx).bad } else { crate::theme::signals(cx).accent });
            let (menu_id, menu_view, production) = (id.clone(), view.clone(), *production);
            let writable = production.then(|| guard::unlocked_until(id)).flatten().map(|until| format!("writable {until}"));
            let row = row(look("side-icons/server.svg", color, name.clone(), Some(writable.unwrap_or_else(|| detail.clone()))), cx);
            console(row, id.clone(), None, view, cx)
                .test_support()
                .context_menu(move |menu, _, _| {
                    let (view, id) = (menu_view.clone(), menu_id.clone());
                    let (refresh, again, edit, copy, remove, lock) = (view.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
                    menu.item(PopupMenuItem::new("New console").on_click(move |_, window, cx| {
                        let _ = view.update(cx, |t, cx| t.db_console(id.clone(), None, None, window, cx));
                    }))
                    .item(PopupMenuItem::new("Refresh").on_click(move |_, _, cx| {
                        let _ = refresh.update(cx, |t, cx| t.db_refresh(Some(again.clone()), cx));
                    }))
                    .separator()
                    .item(PopupMenuItem::new("Edit connection…").on_click(move |_, window, cx| TaskView::db_edit(Some(edit.clone()), window, cx)))
                    .item(PopupMenuItem::new("Duplicate connection…").on_click(move |_, window, cx| crate::task::sql_dialog::duplicate_dialog(&copy, None, window, cx)))
                    .item(PopupMenuItem::new("Remove connection…").on_click(move |_, window, cx| crate::task::sql_dialog::remove_connection(&remove, window, cx)))
                    .when(production, |menu| {
                        let label = if guard::is_open(&lock) { "Make read-only now" } else { "Allow changes…" };
                        menu.separator().item(PopupMenuItem::new(label).on_click(move |_, window, cx| crate::task::sql_guard::toggle_lock(&lock, window, cx)))
                    })
                })
                .into_any_element()
        }
        Line::System { count, empty, .. } => {
            let (icon, name) = if *empty { ("side-icons/database.svg", "Empty") } else { ("side-icons/settings.svg", "System") };
            row(look(icon, muted, name.into(), Some(count.to_string())), cx).test_support().into_any_element()
        }
        Line::Folder { key, label, count, partly, .. } => {
            let pattern = format!("{}*", key.2);
            row(look("side-icons/folder.svg", muted, label.clone(), Some(format!("{}{}", keys::grouped(*count as u64), if *partly { "+" } else { "" }))), cx)
                .test_support()
                .context_menu(move |menu, _, _| menu.item(crate::copying::item("Copy pattern", pattern.clone())))
                .into_any_element()
        }
        Line::More { read, total, reading, .. } => {
            let read = keys::grouped(*read as u64);
            let about = match total {
                Some(total) => format!("{read} of {} read", keys::grouped(*total)),
                None => format!("{read} so far"),
            };
            row(look("side-icons/ellipsis.svg", muted, if *reading { "Reading…".into() } else { "More keys".into() }, Some(about)), cx).test_support().into_any_element()
        }
        Line::Key { key, label, kind, .. } => {
            let (menu_view, menu_key, menu_kind) = (view.clone(), key.clone(), kind.clone());
            row(look("side-icons/variable.svg", muted, label.clone(), Some(kind.clone())), cx)
                .test_support()
                .context_menu(move |menu, _, _| {
                    let (open, console, (id, database, name)) = (menu_view.clone(), menu_view.clone(), menu_key.clone());
                    let (key, text) = (menu_key.clone(), crate::task::sql_schema::whole_table(config::Driver::Redis, &name, &menu_kind));
                    menu.item(PopupMenuItem::new("Open").on_click(move |_, window, cx| {
                        let _ = open.update(cx, |t, cx| t.db_table(key.clone(), None, window, cx));
                    }))
                    .item(PopupMenuItem::new("Open in a console").on_click(move |_, window, cx| {
                        let _ = console.update(cx, |t, cx| t.db_console(id.clone(), Some(database.clone()), Some(text.clone()), window, cx));
                    }))
                    .separator()
                    .item(crate::copying::item("Copy name", name))
                })
                .into_any_element()
        }
        Line::Database { id, name, keys, .. } => {
            let (menu_key, menu_view) = ((id.clone(), name.clone()), view.clone());
            let row = row(look("side-icons/database.svg", muted, name.clone(), keys.map(|n| format!("{} {}", keys::grouped(n), if n == 1 { "key" } else { "keys" }))), cx);
            console(row, id.clone(), Some(name.clone()), view, cx)
                .test_support()
                .context_menu(move |menu, _, _| {
                    let (view, (id, database)) = (menu_view.clone(), menu_key.clone());
                    let name = database.clone();
                    menu.item(PopupMenuItem::new("New console").on_click(move |_, window, cx| {
                        let _ = view.update(cx, |t, cx| t.db_console(id.clone(), Some(database.clone()), None, window, cx));
                    }))
                    .item(crate::copying::item("Copy name", name))
                })
                .into_any_element()
        }
        Line::Table { key, view: is_view, columns, driver, .. } => {
            let name = &key.2;
            let detail = format!("{columns}{}", if *is_view { " · view" } else { "" });
            let select = format!("SELECT * FROM {} LIMIT 100;\n", driver.quoted(name));
            let (menu_view, menu_key, importable) = (view.clone(), key.clone(), !*is_view);
            row(look(if *is_view { "side-icons/eye.svg" } else { "side-icons/table.svg" }, muted, name.clone(), Some(detail)), cx)
                .test_support()
                .context_menu(move |menu, _, _| {
                    let (key, select) = (menu_key.clone(), select.clone());
                    let (console, ddl, import, view) = (menu_view.clone(), menu_view.clone(), menu_view.clone(), menu_view.clone());
                    let (console_key, ddl_key, import_key, name) = (key.clone(), key.clone(), key.clone(), key.2.clone());
                    menu.item(PopupMenuItem::new("Open").on_click(move |_, window, cx| {
                        let _ = view.update(cx, |t, cx| t.db_table(key.clone(), None, window, cx));
                    }))
                    .item(PopupMenuItem::new("Open in a console").on_click(move |_, window, cx| {
                        let (id, database, _) = console_key.clone();
                        let _ = console.update(cx, |t, cx| t.db_console(id, Some(database), Some(select.clone()), window, cx));
                    }))
                    .item(PopupMenuItem::new("Show DDL…").on_click(move |_, window, cx| {
                        let _ = ddl.update(cx, |t, cx| t.db_definition(ddl_key.clone(), window, cx));
                    }))
                    .when(importable, |menu| {
                        menu.item(PopupMenuItem::new("Import CSV…").on_click(move |_, window, cx| {
                            let _ = import.update(cx, |t, cx| t.db_import(import_key.clone(), window, cx));
                        }))
                    })
                    .separator()
                    .item(crate::copying::item("Copy name", name))
                })
                .into_any_element()
        }
        Line::Column { name, kind, key, nullable } => {
            let key = match key.as_str() {
                "PRI" => " · primary key",
                "UNI" => " · unique",
                _ => "",
            };
            let copied = name.clone();
            plain(line.depth())
                .id(("db-column", ix))
                .child(svg().path("side-icons/minus.svg").size(px(14.)).flex_none().text_color(muted))
                .child(div().flex_none().max_w_full().truncate().child(name.clone()))
                .child(div().min_w_0().truncate().text_xs().text_color(muted).child(format!("{kind}{}{key}", if *nullable { "" } else { " not null" })))
                .context_menu(move |menu, _, _| menu.item(crate::copying::item("Copy name", copied.clone())))
                .into_any_element()
        }
        Line::Detail { depth, label, about } => plain(*depth)
            .text_color(muted)
            .child(div().flex_none().max_w_full().truncate().child(label.clone()))
            .child(div().min_w_0().truncate().text_xs().child(about.clone()))
            .into_any_element(),
        Line::Note { depth, text, failed } => {
            let color = if *failed { crate::theme::signals(cx).bad } else { muted };
            let whole = SharedString::from(text.clone());
            plain(*depth)
                .id(("db-note", ix))
                .text_xs()
                .text_color(color)
                .child(div().min_w_0().truncate().child(text.clone()))
                // An error is cut to its line: the whole of it on the pointer.
                .when(*failed, |note| note.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(whole.clone()).build(window, cx)))
                .into_any_element()
        }
    }
}
