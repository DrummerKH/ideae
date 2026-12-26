//! The line over a `.sql` file or a table: its connection, database, transactions.

use super::*;

impl FileView {
    /// A production connection's mark: locked, or until when it is not; a click turns it.
    pub(super) fn production_badge(&self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.sql.as_ref().and_then(|s| s.connection.clone()).unwrap_or_default();
        let until = crate::db::guard::unlocked_until(&id);
        let red = crate::theme::signals(cx).bad;
        Button::new("sql-production")
            .xsmall()
            .ghost()
            .label(match &until {
                Some(until) => format!("PRODUCTION · writable {until}"),
                None => "PRODUCTION · read-only".into(),
            })
            .text_color(red)
            .tooltip(if until.is_some() { "Changes run without asking. Click to make it read-only now" } else { "What reads runs at once; what changes something asks first. Click to allow changes" })
            .on_click(move |_, window, cx| super::sql_guard::toggle_lock(&id, window, cx))
            .into_any_element()
    }

    /// The line over the text: run, stop, the connection, the database.
    pub(in crate::task) fn render_sql_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sql = self.sql.as_ref()?;
        let this = cx.weak_entity();
        let current = sql.connection.as_deref().and_then(config::find);
        let scratch = self.scratch_button(cx);
        let is_redis = current.as_ref().is_some_and(|c| c.driver == Driver::Redis);
        let connection_label = current.as_ref().map_or_else(|| "Choose a connection".to_string(), |c| c.name.clone());
        let (chosen, database_label) = (sql.connection.clone(), sql.database.clone().unwrap_or_else(|| "No database".into()));
        let connections = {
            let (this, task) = (this.clone(), self.root.clone());
            Button::new("sql-connection").xsmall().ghost().label(format!("{connection_label} ▾")).dropdown_menu(move |mut menu, _, cx| {
                // The one it is on is there wherever it is listed.
                let (list, others): (Vec<_>, Vec<_>) = config::list().into_iter().partition(|c| chosen.as_deref() == Some(&c.id) || crate::db::seen::fits(c, &task));
                let find = |label: String, all: bool| {
                    let (find, task) = (this.clone(), task.clone());
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let find = find.clone();
                        super::sql_dialog::choose_connection_dialog(
                            "Which connection?",
                            task.clone(),
                            all,
                            Rc::new(move |id, window, cx| {
                                let _ = find.update(cx, |f, cx| f.choose_connection(id, window, cx));
                            }),
                            window,
                            cx,
                        );
                    })
                };
                if list.len() > LISTED_AT_ONCE {
                    menu = menu.item(find("Find a connection…".into(), false)).separator();
                }
                menu = menu.max_h(px(520.)).scrollable(true);
                let bad = crate::theme::signals(cx).bad;
                let mut production = false;
                for c in list {
                    if c.production && !std::mem::replace(&mut production, true) {
                        menu = menu.separator().label("PRODUCTION");
                    }
                    let (this, id, name) = (this.clone(), c.id.clone(), SharedString::from(c.name.clone()));
                    let (mark, red) = (config::hue(c.color), c.production.then_some(bad));
                    let item = PopupMenuItem::element(move |_, _| {
                        h_flex()
                            .gap_2()
                            .child(div().size(px(7.)).flex_none().rounded_full().when_some(mark, |dot, color| dot.bg(color)))
                            .child(div().when_some(red, |name, red| name.text_color(red)).child(name.clone()))
                    });
                    menu = menu.item(item.checked(chosen.as_deref() == Some(&c.id)).on_click(move |_, window, cx| {
                        let _ = this.update(cx, |f, cx| f.choose_connection(id.clone(), window, cx));
                    }));
                }
                if !others.is_empty() {
                    menu = menu.separator().item(find(format!("{}…", crate::db::seen::more(others.len())), true));
                }
                let new = this.clone();
                menu = menu.separator().item(PopupMenuItem::new("New connection…").on_click(move |_, window, cx| {
                    let _ = new.update(cx, |f, cx| f.ask_for_connection(window, cx));
                }));
                if let Some(id) = chosen.clone() {
                    let edit = this.clone();
                    menu = menu.item(PopupMenuItem::new("Edit this connection…").on_click(move |_, window, cx| {
                        let (edit, again) = (edit.clone(), id.clone());
                        super::sql_dialog::connection_dialog(
                            Some(id.clone()),
                            Some(Rc::new(move |_: String, window: &mut Window, cx: &mut App| {
                                let _ = edit.update(cx, |f, cx| f.choose_connection(again.clone(), window, cx));
                            })),
                            window,
                            cx,
                        );
                    }));
                    let (copy, of) = (this.clone(), chosen.clone().unwrap_or_default());
                    menu = menu.item(PopupMenuItem::new("Duplicate this connection…").on_click(move |_, window, cx| {
                        let copy = copy.clone();
                        super::sql_dialog::duplicate_dialog(
                            &of,
                            Some(Rc::new(move |id: String, window: &mut Window, cx: &mut App| {
                                let _ = copy.update(cx, |f, cx| f.choose_connection(id, window, cx));
                            })),
                            window,
                            cx,
                        );
                    }));
                }
                menu
            })
        };
        let databases = {
            // The server's own go last, as in the panel.
            let driver = current.as_ref().map(|c| c.driver);
            let is_system = move |name: &str| driver.is_some_and(|d| d.is_system(name));
            let (names, selected) = (sql.databases.clone(), sql.database.clone());
            let this = this.clone();
            Button::new("sql-database").xsmall().ghost().label(format!("{database_label} ▾")).disabled(names.is_empty()).dropdown_menu(move |mut menu, _, _| {
                let (own, system): (Vec<&String>, Vec<&String>) = names.iter().partition(|name| !is_system(name));
                let first_system = system.first().copied().filter(|_| !own.is_empty());
                for name in own.into_iter().chain(system) {
                    if Some(name) == first_system {
                        menu = menu.separator().label("System");
                    }
                    let (this, chosen) = (this.clone(), name.clone());
                    menu = menu.item(PopupMenuItem::new(name.clone()).checked(selected.as_ref() == Some(name)).on_click(move |_, _, cx| {
                        let _ = this.update(cx, |f, cx| f.choose_database(chosen.clone(), cx));
                    }));
                }
                menu
            })
        };
        if sql.table {
            return Some(self.render_table_bar(sql, current.as_ref(), cx));
        }
        let state: Option<(SharedString, Hsla)> = match sql.status {
            Status::Connecting => Some(("connecting…".into(), cx.theme().muted_foreground)),
            Status::Running => Some(("running…".into(), cx.theme().muted_foreground)),
            Status::Ready => sql.version.clone().map(|v| {
                let tunnel = current.as_ref().is_some_and(|c| c.ssh.is_some());
                let here = current.as_ref().is_some_and(|c| c.is_here());
                let how = match (tunnel, sql.encrypted) {
                    (true, true) => "SSH + TLS",
                    (true, false) => "SSH",
                    (false, true) => "TLS",
                    (false, false) if here => "this machine",
                    (false, false) => "not encrypted",
                };
                let color = if tunnel || sql.encrypted || here { crate::theme::signals(cx).good } else { crate::theme::signals(cx).pending };
                (format!("● {} {v} · {how}", current.as_ref().map_or("Server", |c| c.driver.name())).into(), color)
            }),
            Status::Off => None,
        };
        Some(
            h_flex()
                .id("sql-bar")
                .test_support()
                .flex_none()
                .flex_wrap()
                .when_some(current.as_ref().and_then(|c| c.color).and_then(|i| config::COLORS.get(i as usize)), |bar, (_, hue)| bar.bg(hsla(*hue, 0.75, 0.5, 0.16)).border_l_2().border_color(hsla(*hue, 0.75, 0.5, 1.)))
                .gap_1()
                .px_2()
                .py(px(2.))
                .items_center()
                .text_xs()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    Button::new("sql-run")
                        .xsmall()
                        .ghost()
                        .label("▶ Run")
                        .disabled(sql.busy())
                        .tooltip(format!("The selection, else the statement at the cursor ({})", crate::keymap::label("sql_run")))
                        .on_click(crate::learn::clicked("sql_run", cx.listener(|this, _, window, cx| this.run_statement(window, cx)))),
                )
                .child(
                    Button::new("sql-run-file")
                        .xsmall()
                        .ghost()
                        .label("Run all")
                        .disabled(sql.busy())
                        .tooltip(format!("Every statement of the file, after asking ({})", crate::keymap::label("sql_run_file")))
                        .on_click(crate::learn::clicked("sql_run_file", cx.listener(|this, _, window, cx| this.run_file(window, cx)))),
                )
                .when(!is_redis, |bar| bar.child(
                    Button::new("sql-explain")
                        .xsmall()
                        .ghost()
                        .label("Explain")
                        .disabled(sql.busy())
                        .tooltip("EXPLAIN of the statement at the cursor")
                        .on_click(cx.listener(|this, _, window, cx| this.explain_statement(window, cx))),
                ))
                .child(
                    Button::new("sql-stop")
                        .xsmall()
                        .ghost()
                        .label("■")
                        .disabled(!sql.busy())
                        .tooltip(format!("Stop ({})", crate::keymap::label("sql_stop")))
                        .on_click(crate::learn::clicked("sql_stop", cx.listener(|this, _, _, cx| this.stop_statement(cx)))),
                )
                .children(current.as_ref().filter(|c| c.production).map(|_| self.production_badge(cx)))
                .child(connections)
                .child(databases)
                .when(!is_redis, |bar| bar.child(
                    Button::new("sql-tx-mode")
                        .xsmall()
                        .ghost()
                        .label(if sql.manual { "Tx: Manual" } else { "Tx: Auto" })
                        .tooltip(if sql.manual { "Statements wait for Commit. Click for auto-commit" } else { "Each statement is kept at once. Click to keep them only on Commit" })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_manual(cx))),
                ))
                .when(sql.manual, |bar| {
                    bar.child(Button::new("sql-commit").xsmall().ghost().label("Commit").disabled(sql.status != Status::Ready).on_click(cx.listener(|this, _, window, cx| this.end_transaction(true, window, cx))))
                        .child(Button::new("sql-rollback").xsmall().ghost().label("Rollback").disabled(sql.status != Status::Ready).on_click(cx.listener(|this, _, window, cx| this.end_transaction(false, window, cx))))
                })
                .when(sql.uncommitted, |bar| bar.child(div().flex_none().text_color(crate::theme::signals(cx).pending).child("● uncommitted")))
                .child(div().flex_1())
                .child(scratch)
                .when_some(state, |bar, (text, color)| bar.child(div().flex_none().text_color(color).child(text)))
                .into_any_element(),
        )
    }

    /// A table's tab: where it is, Refresh, a console on it.
    pub(super) fn render_table_bar(&self, sql: &SqlFile, connection: Option<&config::Connection>, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let place = format!("{} · {}", connection.map_or("Removed connection", |c| c.name.as_str()), sql.database.as_deref().unwrap_or(""));
        let state = match sql.status {
            Status::Connecting => "connecting…",
            Status::Running => "reading…",
            _ => "",
        };
        h_flex()
            .id("sql-bar")
            .test_support()
            .flex_none()
            .when_some(connection.and_then(|c| config::hue(c.color)), |bar, hue| bar.bg(hue.opacity(0.16)).border_l_2().border_color(hue))
            .gap_1()
            .px_2()
            .py(px(2.))
            .items_center()
            .text_xs()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("sql-table-refresh")
                    .xsmall()
                    .ghost()
                    .label(if sql.results.is_empty() { "▶ Read rows" } else { "⟳ Refresh" })
                    .disabled(sql.busy())
                    .tooltip(format!("Reads this page again ({})", crate::keymap::label("sql_run")))
                    .on_click(cx.listener(|this, _, window, cx| this.read_table(window, cx))),
            )
            .child(Button::new("sql-stop").xsmall().ghost().label("■").disabled(!sql.busy()).tooltip(format!("Stop ({})", crate::keymap::label("sql_stop"))).on_click(cx.listener(|this, _, _, cx| this.stop_statement(cx))))
            .children(connection.filter(|c| c.production).map(|_| self.production_badge(cx)))
            .child(div().min_w_0().truncate().text_color(muted).child(place))
            .child(div().flex_1())
            .child(div().flex_none().text_color(muted).child(state))
            .child(Button::new("sql-table-console").xsmall().ghost().label("Open in a console").tooltip("Its statement in a scratch file, to change and run").on_click(cx.listener(|this, _, window, cx| {
                let Some((id, database)) = this.sql.as_ref().and_then(|s| Some((s.connection.clone()?, s.database.clone()))) else { return };
                let text = format!("{} LIMIT 100;\n", this.editor.read(cx).text());
                let _ = this.task.update(cx, |t, cx| t.db_console(id, database, Some(text), window, cx));
            })))
            .into_any_element()
    }
}

/// The handle between the text and the results.
pub(in crate::task) fn sql_handle(cx: &App) -> impl IntoElement {
    div()
        .id("sql-split-handle")
        .test_support()
        .flex_none()
        .h(px(5.))
        .w_full()
        .cursor_row_resize()
        .border_t_1()
        .border_color(cx.theme().border)
        .hover(|this| this.bg(cx.theme().drag_border.opacity(0.4)))
        .on_drag(SqlSplitDrag, |drag, _, _, cx| cx.new(|_| drag.clone()))
        .on_click(|event, window, _| {
            if event.click_count() == 2 {
                set_text_share(TEXT_SHARE);
                window.refresh();
            }
        })
}
