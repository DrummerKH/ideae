//! What came back: the tabs of the results, their pages, order, filter, search and export, a
//! table's own tab; Output.

use super::*;

impl FileView {
    /// Where a table's tab reads from, as the panel has it: a tab open already may have been elsewhere.
    pub(in crate::task) fn set_table_place(&mut self, id: &str, database: &str, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        if let Some(key) = &sql.key {
            key.update(cx, |key, _| key.set_place(id, database));
        }
        if sql.connection.as_deref() == Some(id) && sql.database.as_deref() == Some(database) {
            return;
        }
        sql.end();
        sql.results.clear();
        sql.shown = Tab::Output;
        sql.connection = Some(id.to_string());
        sql.database = Some(database.to_string());
        *sql.schema.borrow_mut() = None;
    }

    /// A table's tab: its rows, or what is shown of them, read again.
    pub(in crate::task) fn read_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        if let Some(key) = &sql.key {
            return key.update(cx, |key, cx| key.read(window, cx));
        }
        if sql.busy() {
            return;
        }
        if sql.holds(cx) {
            sql.say(LogKind::Failed, "Save or discard the changes first: reading again would lose them", None);
            sql.shown = Tab::Output;
            return cx.notify();
        }
        let shown = match sql.shown {
            Tab::Result(ix) => Some(ix),
            // After a filter the server refused, the rows are there still.
            _ => (!sql.results.is_empty()).then_some(0),
        };
        sql.counted = None;
        if let Some((ix, offset)) = shown.and_then(|ix| Some((ix, sql.results.get(ix)?.origin.as_ref()?.offset))) {
            return self.read_window(ix, None, offset, window, cx);
        }
        let connection = sql.connection.as_deref().and_then(config::find);
        let text = self.editor.read(cx).text().to_string();
        let Some(connection) = connection else {
            sql.say(LogKind::Failed, "The connection of this table is gone: open the table from the Database panel again", None);
            return cx.notify();
        };
        // By its key from the first page on, or the pages would not add up.
        let (database, name) = (sql.database.clone().unwrap_or_default(), text.clone());
        let reading = cx.spawn_in(window, async move |this: WeakEntity<FileView>, cx| {
            let tie_break = cx
                .background_spawn(async move {
                    let (_, schema) = crate::db::schema_cache::read(&connection.id, &database)?;
                    let table = schema.tables.iter().find(|t| name.trim_end().ends_with(&format!(" {}", connection.driver.quoted(&t.name))))?;
                    Some(table.columns.iter().enumerate().filter(|(_, c)| c.key == "PRI").map(|(at, _)| at).collect::<Vec<_>>())
                })
                .await
                .unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                let origin = Origin { base: text, tie_break, page: Some(crate::db::table_tab::PAGE), ..Default::default() };
                let text = origin.statement();
                if let Some(sql) = &mut this.sql {
                    sql.next_origin = Some(origin);
                }
                this.run_text(text, window, cx);
            });
        });
        if let Some(sql) = &mut self.sql {
            sql._pick = reading;
        }
    }

    /// The result shown again, through its filter or from another row.
    pub(super) fn read_window(&mut self, ix: usize, filter: Option<String>, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        if sql.busy() {
            return;
        }
        let Some(result) = sql.results.get(ix) else { return };
        if let Some(from) = sql.elsewhere(result) {
            sql.say(LogKind::Failed, format!("This result is from {from}: it is not read again on the connection the file has now"), None);
            sql.shown = Tab::Output;
            return cx.notify();
        }
        let mut origin = result.origin.clone().unwrap_or(Origin { base: result.sql.clone(), ..Default::default() });
        if let Some(filter) = filter {
            origin.filter = filter;
        }
        origin.offset = offset;
        // The schema may have come after the first page did.
        if origin.tie_break.is_empty() {
            origin.tie_break = key_places(sql.schema.borrow().as_deref(), result.table.read(cx).delegate().columns());
        }
        if origin.pages_may_shift() {
            sql.say(LogKind::Info, "Nothing orders these rows: a page can repeat or miss some. Sort by a column to be sure", None);
        }
        let text = origin.statement();
        sql.next_origin = Some(origin);
        self.run_text(text, window, cx);
    }

    /// A sort of a result cut at the limit: asked of the server, from its first row.
    pub(super) fn sort_on_server(&mut self, table: &WeakEntity<TableState<SqlRows>>, column: usize, sort: ColumnSort, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        if sql.busy() {
            return;
        }
        let Some(result) = sql.results.iter().find(|r| r.table.downgrade() == *table) else { return };
        if let Some(from) = sql.elsewhere(result) {
            sql.say(LogKind::Failed, format!("This result is from {from}: only the file's current connection can sort on the server"), None);
            sql.shown = Tab::Output;
            return cx.notify();
        }
        let Some(mut origin) = result.origin.clone() else { return };
        origin.sort = match sort {
            ColumnSort::Ascending => Some((column, false)),
            ColumnSort::Descending => Some((column, true)),
            ColumnSort::Default => None,
        };
        origin.offset = 0;
        let text = origin.statement();
        sql.next_origin = Some(origin);
        self.run_text(text, window, cx);
    }

    /// The condition's line shows what the result in view was read with.
    pub(super) fn sync_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::InputState;
        let Some(sql) = &mut self.sql else { return };
        let Tab::Result(ix) = sql.shown else { return };
        let Some(origin) = sql.results.get(ix).and_then(|r| r.origin.as_ref()) else { return };
        let filter = origin.filter.clone();
        let input = match &sql.filter_input {
            Some(input) => input.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("status = 'new' AND amount > 10"));
                cx.subscribe_in(&input, window, |this: &mut FileView, input, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        let condition = input.read(cx).value().trim().to_string();
                        this.apply_filter(condition, window, cx);
                    }
                })
                .detach();
                sql.filter_input = Some(input.clone());
                input
            }
        };
        if input.read(cx).value().trim() != filter.trim() {
            input.update(cx, |i, cx| i.set_value(filter, window, cx));
        }
    }

    /// The result in view read again through `condition`, from its first row; an empty one takes the filter off.
    fn apply_filter(&mut self, condition: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &self.sql else { return };
        let Tab::Result(ix) = sql.shown else { return };
        if sql.results.get(ix).is_some_and(|r| r.table.read(cx).delegate().has_changes()) {
            if let Some(sql) = &mut self.sql {
                sql.filter_error = Some("Save or discard the changes first".into());
            }
            return cx.notify();
        }
        self.read_window(ix, Some(condition), 0, window, cx);
    }

    /// The line to type a condition in, opened or closed: over a table's own rows it is always there.
    fn toggle_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_filter(window, cx);
        let Some(sql) = &mut self.sql else { return };
        sql.filter_open = !sql.filter_open;
        if let Some(input) = sql.filter_input.clone().filter(|_| sql.filter_open) {
            input.update(cx, |i, cx| i.focus(window, cx));
        }
        cx.notify();
    }

    /// Counted only when asked: on a large table it takes the server a while.
    fn count_rows(&mut self, statement: String, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        if sql.status != Status::Ready {
            return;
        }
        if let Some(session) = &sql.session {
            sql.status = Status::Running;
            session.count(statement);
        }
        cx.notify();
    }

    /// `WHERE` over the rows, and under it why the server refused what was asked last.
    fn render_filter(&self, sql: &SqlFile, result: &SqlResult, cx: &mut Context<Self>) -> Option<AnyElement> {
        let filtered = result.origin.as_ref().is_some_and(|o| !o.filter.is_empty());
        let input = sql.filter_input.clone().filter(|_| result.origin.is_some() && sql.elsewhere(result).is_none() && (sql.table || sql.filter_open || filtered));
        if input.is_none() && sql.filter_error.is_none() {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        Some(
            v_flex()
                .flex_none()
                .border_b_1()
                .border_color(cx.theme().border)
                .children(input.map(|input| {
                    h_flex()
                        .id("sql-where")
                        .test_support()
                        .gap_2()
                        .px_2()
                        .py(px(2.))
                        .items_center()
                        .text_xs()
                        .child(div().flex_none().text_color(if filtered { cx.theme().primary } else { muted }).child("WHERE"))
                        .child(div().flex_1().min_w_0().font_family(cx.theme().mono_font_family.clone()).child(gpui_kit::component::input::Input::new(&input).xsmall()))
                        .when(filtered, |row| row.child(Button::new("sql-where-clear").xsmall().ghost().label("Clear").on_click(cx.listener(|this, _, window, cx| this.apply_filter(String::new(), window, cx)))))
                        .child(div().flex_none().text_color(muted).child("Enter applies"))
                }))
                .children(sql.filter_error.clone().map(|why| div().id("sql-where-said").test_support().px_2().pb_1().child(crate::copying::message("sql-where-error", why, crate::theme::signals(cx).bad, cx))))
                .into_any_element(),
        )
    }

    pub(super) fn copy_as(&mut self, ix: usize, format: Format, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        let Some(result) = sql.results.get(ix) else { return };
        let (columns, rows, order) = result.table.read(cx).delegate().snapshot();
        let (table, name) = (result.title.to_string(), format.name());
        let driver = sql.connection.as_deref().and_then(config::find).map_or(Driver::MySql, |c| c.driver);
        sql._export = cx.spawn(async move |this: WeakEntity<FileView>, cx| {
            let text = cx.background_spawn(async move { export::to_string(format, columns, &table, driver, order.iter().map(|&i| &*rows[i as usize])) }).await;
            let _ = this.update(cx, |this, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                if let Some(sql) = &mut this.sql {
                    sql.say(LogKind::Info, format!("Copied as {name}"), None);
                }
                cx.notify();
            });
        });
    }

    /// Whole: a result cut at the limit is run again and streamed; one that
    /// would change data is never run again, and only what was read is saved.
    pub(super) fn ask_save(&mut self, ix: usize, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        let Some(result) = sql.results.get(ix) else { return };
        if !result.partial() {
            return self.save_as(ix, format, false, cx);
        }
        let rows = result.table.read(cx).delegate().len();
        if let Some(from) = sql.elsewhere(result) {
            sql.say(LogKind::Info, format!("Saving the {rows} rows read from {from}: it is not the file's connection now, so nothing is run again"), None);
            return self.save_as(ix, format, false, cx);
        }
        if !only_reads(&result.sql) {
            sql.say(LogKind::Info, format!("Saving the {rows} rows read: this statement is not run again"), None);
            return self.save_as(ix, format, false, cx);
        }
        let name = sql.connection.as_deref().and_then(config::find).map_or_else(String::new, |c| c.name);
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (loaded, again) = (this.clone(), this.clone());
            let about = format!("The table holds {rows} of the rows. All of them means running the statement again on {name}: the data may have changed since.");
            dialog
                .title("Export which rows?")
                .w(px(560.))
                .content(move |content, _, _| content.child(div().text_sm().child(about.clone())))
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("sql-export-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("sql-export-loaded").outline().label(format!("The {rows} loaded")).on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = loaded.update(cx, |f, cx| f.save_as(ix, format, false, cx));
                        }))
                        .child(Button::new("sql-export-all").primary().label("Run again, all rows").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = again.update(cx, |f, cx| f.save_as(ix, format, true, cx));
                        })),
                )
        });
    }

    pub(super) fn save_as(&mut self, ix: usize, format: Format, run_again: bool, cx: &mut Context<Self>) {
        let Some(sql) = &self.sql else { return };
        let Some(result) = sql.results.get(ix) else { return };
        let suggested = format!("{}.{}", result.title, format.extension());
        let dir = self.path.parent().filter(|_| !sql.table).map(PathBuf::from).unwrap_or_else(|| self.root.clone());
        let picked = cx.prompt_for_new_path(&dir, Some(&suggested));
        let task = cx.spawn(async move |this: WeakEntity<FileView>, cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let job = this.update(cx, |this, cx| {
                let sql = this.sql.as_mut()?;
                let result = sql.results.get(ix)?;
                if run_again && result.partial() && only_reads(&result.sql) && sql.is_from_here(result) && sql.status == Status::Ready {
                    let (statement, table) = (result.origin.as_ref().map_or_else(|| result.sql.clone(), Origin::whole), result.title.to_string());
                    let session = sql.session.as_ref()?;
                    session.export(statement, format, path, table);
                    sql.status = Status::Running;
                    cx.notify();
                    return None;
                }
                let (columns, rows, order) = result.table.read(cx).delegate().snapshot();
                let (refused, title) = (run_again, result.title.to_string());
                if refused {
                    sql.say(LogKind::Failed, "Not run again: saving the rows that were read", None);
                }
                let driver = sql.connection.as_deref().and_then(config::find).map_or(Driver::MySql, |c| c.driver);
                Some((columns, rows, order, title, path, driver))
            });
            let Ok(Some((columns, rows, order, table, path, driver))) = job else { return };
            let shown = path.display().to_string();
            let written = cx
                .background_spawn(async move {
                    let tmp = path.with_extension(format!("{}.part", format.extension()));
                    let write = || -> std::io::Result<u64> {
                        let file = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
                        let mut writer = export::Writer::start(file, format, columns, &table, driver)?;
                        for &i in order.iter() {
                            writer.row(&rows[i as usize])?;
                        }
                        let count = writer.finish()?;
                        std::fs::rename(&tmp, &path)?;
                        Ok(count)
                    };
                    let outcome = write();
                    if outcome.is_err() {
                        let _ = std::fs::remove_file(&tmp);
                    }
                    outcome
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(sql) = &mut this.sql {
                    match written {
                        Ok(rows) => sql.say(LogKind::Info, format!("Exported {rows} rows to {shown}"), None),
                        Err(e) => sql.say(LogKind::Failed, format!("Export failed: {e}"), None),
                    }
                }
                cx.notify();
            });
        });
        if let Some(sql) = &mut self.sql {
            sql._export = task;
        }
    }

    pub(super) fn go_to_statement(&mut self, statement: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |state, cx| {
            state.set_selected_range(statement, cx);
            state.focus(window, cx);
        });
    }

    /// Output, then a tab for each result, and what the one shown holds.
    pub(in crate::task) fn render_sql_results(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sql = self.sql.as_ref().filter(|s| s.panel || s.table)?;
        let table_tab = sql.table;
        let muted = cx.theme().muted_foreground;
        let shown = match sql.shown {
            Tab::Result(ix) => sql.results.get(ix).map(|r| (ix, r)),
            _ => None,
        };
        let history = Button::new("sql-history-tab").xsmall().ghost().selected(sql.shown == Tab::History).label("History").on_click(cx.listener(|this, _, _, cx| this.show_history(cx)));
        let output = Button::new("sql-output").xsmall().ghost().selected(sql.shown == Tab::Output).label("Output").on_click(cx.listener(|this, _, _, cx| {
            if let Some(sql) = &mut this.sql {
                sql.shown = Tab::Output;
                sql.log_scroll.scroll_to_bottom();
                cx.notify();
            }
        }));
        let tabs: Vec<_> = sql.results.iter().enumerate().map(|(ix, result)| {
            let label: SharedString = if result.pinned { format!("• {}", result.title).into() } else { result.title.clone() };
            let selected = sql.shown == Tab::Result(ix);
            let tab = Button::new(("sql-result", ix)).xsmall().ghost().selected(selected).label(label).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(sql) = &mut this.sql {
                    sql.shown = Tab::Result(ix);
                    sql.filter_error = None;
                    this.sync_filter(window, cx);
                    cx.notify();
                }
            }));
            let waiting = result.table.read(cx).delegate().changes() > 0;
            h_flex().child(tab).when(selected && !result.open && !(table_tab && sql.results.len() == 1), |tab| {
                tab.child(Button::new(("sql-result-close", ix)).xsmall().ghost().label("×").tooltip(if waiting { "Save or discard its changes first" } else { "Close this result" }).disabled(waiting).on_click(cx.listener(move |this, _, _, cx| this.close_result(ix, cx))))
            })
        }).collect();
        let about = shown.and_then(|(_, r)| r.said.clone());
        let actions = shown.filter(|(_, r)| !r.open).map(|(ix, result)| {
            let this = cx.weak_entity();
            let cut = result.cut;
            let (more, searching, row_view, pinned) = (this.clone(), sql.search.is_some(), result.row_view, result.pinned);
            let (offset, rows) = result.origin.as_ref().map_or((0, MOST_ROWS), |o| (o.offset, o.rows()));
            let elsewhere = sql.elsewhere(result);
            let paged = elsewhere.is_none() && result.origin.is_some() && (cut || offset > 0);
            let counting = result.origin.as_ref().map(Origin::count).unwrap_or_default();
            // The last page says it itself.
            let read = result.table.read(cx).delegate().read_len();
            let ends = (!cut && read > 0).then(|| (offset + read) as u64);
            let total = sql.counted.as_ref().filter(|(of, _)| *of == counting).map(|(_, rows)| *rows).or(ends);
            let filterable = elsewhere.is_none() && result.origin.is_some();
            let waiting = result.table.read(cx).delegate().changes();
            let can_add = elsewhere.is_none() && sql.schema.borrow().as_ref().is_some_and(|schema| result.table.read(cx).delegate().columns().iter().filter_map(|c| c.source.as_ref()).any(|s| schema.table(&s.table).is_some_and(|t| !t.view)));
            let columns: Vec<(usize, String, bool)> = {
                let delegate = result.table.read(cx).delegate();
                delegate.columns().iter().enumerate().map(|(real, c)| (real, c.name.clone(), delegate.is_visible(real))).collect()
            };
            let table = result.table.clone();
            h_flex()
                .flex_none()
                .flex_wrap()
                .gap_1()
                .when_some(elsewhere, |bar, from| bar.child(div().flex_none().text_color(crate::theme::signals(cx).pending).child(format!("from {from}"))))
                .when(waiting > 0, |bar| {
                    bar.child(div().flex_none().text_color(crate::theme::signals(cx).pending).child(format!("● {waiting} not saved")))
                        .child(Button::new("sql-edits-review").xsmall().primary().label("Save…").tooltip("Shows what will run; nothing is written before you confirm it").on_click(cx.listener(move |this, _, window, cx| this.review_edits(ix, window, cx))))
                        .child(Button::new("sql-edits-discard").xsmall().ghost().label("Discard").on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(result) = this.sql.as_ref().and_then(|s| s.results.get(ix)) {
                                result.table.update(cx, |t, cx| {
                                    t.delegate_mut().discard_edits();
                                    cx.notify();
                                });
                            }
                            cx.notify();
                        })))
                })
                .when(can_add, |bar| {
                    bar.child(Button::new("sql-add-row").xsmall().ghost().label("+ Row").tooltip("An empty row to fill in: written when you Save").on_click(cx.listener(move |this, _, window, cx| this.add_row(ix, window, cx))))
                })
                .when(filterable && !table_tab, |bar| {
                    bar.child(Button::new("sql-filter").xsmall().ghost().label("Filter").selected(sql.filter_open).tooltip("A WHERE condition over this result, run on the server").on_click(cx.listener(|this, _, window, cx| this.toggle_filter(window, cx))))
                })
                .when(paged, |bar| {
                    let last = offset + read;
                    bar.child(Button::new("sql-page-prev").xsmall().ghost().label("◀").disabled(offset == 0).on_click(cx.listener(move |this, _, window, cx| this.read_window(ix, None, offset.saturating_sub(rows), window, cx))))
                        .child(div().flex_none().child(if read == 0 { format!("none after {offset}") } else { format!("{}–{last}", offset + 1) }))
                        .child(match total {
                            Some(total) => div().flex_none().child(format!("of {total}")).into_any_element(),
                            None => Button::new("sql-count")
                                .xsmall()
                                .ghost()
                                .label("of ?")
                                .tooltip("Counts all of the rows: on a large table it can take a while")
                                .disabled(sql.busy())
                                .on_click(cx.listener(move |this, _, _, cx| this.count_rows(counting.clone(), cx)))
                                .into_any_element(),
                        })
                        .child(Button::new("sql-page-next").xsmall().ghost().label("▶").disabled(!cut || total.is_some_and(|total| last as u64 >= total)).on_click(cx.listener(move |this, _, window, cx| this.read_window(ix, None, offset + rows, window, cx))))
                })
                .child(Button::new("sql-export").xsmall().ghost().label("Export ▾").dropdown_menu(move |mut menu, _, _| {
                    for format in Format::ALL {
                        let copy = this.clone();
                        menu = menu.item(PopupMenuItem::new(format!("Copy as {}", format.name())).on_click(move |_, _, cx| {
                            let _ = copy.update(cx, |f, cx| f.copy_as(ix, format, cx));
                        }));
                    }
                    menu = menu.separator();
                    for format in Format::ALL {
                        let save = this.clone();
                        let label = format!("Save as {}…", format.name());
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            let _ = save.update(cx, |f, cx| f.ask_save(ix, format, window, cx));
                        }));
                    }
                    menu
                }))
                .child(Button::new("sql-result-more").xsmall().ghost().label("⋯").tooltip("Search, columns, one row, pin").dropdown_menu(move |menu, window, cx| {
                    let (search, row, pin) = (more.clone(), more.clone(), more.clone());
                    let (columns, table) = (columns.clone(), table.clone());
                    menu.item(PopupMenuItem::new("Search in the result").checked(searching).on_click(move |_, window, cx| {
                        let _ = search.update(cx, |f, cx| f.toggle_search(window, cx));
                    }))
                    .item(PopupMenuItem::new("One row, a field a line").checked(row_view).on_click(move |_, _, cx| {
                        let _ = row.update(cx, |f, cx| {
                            if let Some(result) = f.sql.as_mut().and_then(|s| s.results.get_mut(ix)) {
                                result.row_view = !result.row_view;
                                cx.notify();
                            }
                        });
                    }))
                    .item(PopupMenuItem::new("Keep when the next statement runs").checked(pinned).on_click(move |_, _, cx| {
                        let _ = pin.update(cx, |f, cx| {
                            if let Some(result) = f.sql.as_mut().and_then(|s| s.results.get_mut(ix)) {
                                result.pinned = !result.pinned;
                                cx.notify();
                            }
                        });
                    }))
                    .submenu("Columns", window, cx, move |mut menu, _, _| {
                        menu = menu.max_h(px(420.)).scrollable(true);
                        for (real, name, shown) in &columns {
                            let (table, real) = (table.clone(), *real);
                            menu = menu.item(PopupMenuItem::new(name.clone()).checked(*shown).on_click(move |_, _, cx| {
                                table.update(cx, |t, cx| {
                                    t.delegate_mut().toggle_column(real);
                                    t.refresh(cx);
                                });
                            }));
                        }
                        menu
                    })
                }))
        });
        let body: AnyElement = match shown {
            Some((_, result)) if result.row_view => self.render_row_view(result, cx),
            Some((_, result)) => v_flex()
                .id("sql-table")
                .test_support()
                .size_full()
                .when_some(sql.search.clone(), |view, search| {
                    let found = result.table.read(cx).delegate().shown_len();
                    let all = result.table.read(cx).delegate().len();
                    view.child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .items_center()
                            .text_xs()
                            .child(div().w(px(320.)).child(gpui_kit::component::input::Input::new(&search).xsmall()))
                            .child(div().text_color(muted).child(format!("{found} of {all} rows"))),
                    )
                })
                .child(div().flex_1().min_h_0().child(DataTable::new(&result.table).stripe(true).bordered(false)))
                .when_some(sql.summary.as_ref().filter(|(key, _)| Some(key.0) == shown.map(|(ix, _)| ix)).map(|(_, s)| s.clone()), |view, s| {
                    let mut parts = vec![format!("{} cells", s.cells)];
                    if s.nulls > 0 {
                        parts.push(format!("{} NULL", s.nulls));
                    }
                    if let (Some(sum), Some(average), Some(least), Some(most)) = (&s.sum, &s.average, &s.least, &s.most) {
                        parts.push(format!("sum {sum}"));
                        parts.push(format!("avg {average}"));
                        parts.push(format!("min {least}"));
                        parts.push(format!("max {most}"));
                    }
                    view.child(h_flex().id("sql-summary").test_support().flex_none().justify_end().px_2().py(px(2.)).text_xs().text_color(muted).border_t_1().border_color(cx.theme().border).child(parts.join(" · ")))
                })
                .into_any_element(),
            None if table_tab && sql.log.is_empty() && !sql.busy() => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .text_sm()
                .text_color(muted)
                .child("Not read yet: opened again with the app, a table waits until it is asked for.")
                .child(Button::new("sql-table-read").small().outline().label("Read rows").on_click(cx.listener(|this, _, window, cx| this.read_table(window, cx))))
                .into_any_element(),
            None if sql.shown == Tab::History => self.render_sql_history(sql, cx),
            None => self.render_sql_log(sql, cx),
        };
        Some(
            v_flex()
                .id("sql-results")
                .test_support()
                .size_full()
                .min_h_0()
                .child(
                    h_flex()
                        .flex_none()
                        .flex_wrap()
                        .gap_1()
                        .px_2()
                        .py(px(2.))
                        .items_center()
                        .text_xs()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(output)
                        .when(!table_tab, |bar| bar.child(history))
                        .children(tabs)
                        .child(div().flex_1())
                        .when_some(about, |bar, about| bar.child(div().flex_none().text_color(muted).child(about)))
                        .children(actions)
                        .when(!table_tab, |bar| bar.child(Button::new("sql-close").xsmall().ghost().label("×").tooltip("Close the results").on_click(cx.listener(|this, _, _, cx| {
                            if let Some(sql) = &mut this.sql {
                                sql.panel = false;
                                cx.notify();
                            }
                        })))),
                )
                .children(shown.filter(|(_, r)| !r.open).and_then(|(_, r)| self.render_filter(sql, r, cx)))
                .child(div().flex_1().min_h_0().child(body))
                .into_any_element(),
        )
    }

    pub(super) fn close_result(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(sql) = self.sql.as_mut().filter(|sql| ix < sql.results.len() && !sql.busy()) else { return };
        sql.results.remove(ix);
        sql.shown = if sql.results.is_empty() { Tab::Output } else { Tab::Result(ix.saturating_sub(1)) };
        cx.notify();
    }

    /// The console: what ran, what it did, what failed, oldest first.
    pub(super) fn render_sql_log(&self, sql: &SqlFile, cx: &mut Context<Self>) -> AnyElement {
        let (muted, foreground) = (cx.theme().muted_foreground, cx.theme().foreground);
        let lines: Vec<_> = sql.log.iter().enumerate().map(|(ix, line)| {
            let color = match line.kind {
                LogKind::Failed => crate::theme::signals(cx).bad,
                LogKind::Statement => foreground,
                LogKind::Info => muted,
            };
            let place = line.place.clone();
            h_flex()
                .id(("sql-log", ix))
                .gap_3()
                .items_start()
                .child(div().flex_none().text_color(muted).child(line.at.clone()))
                .child(div().flex_1().min_w_0().text_color(color).child(crate::copying::text(("sql-log-text", ix), line.text.clone())))
                .when_some(place, |row, place| {
                    row.child(Button::new(("sql-log-go", ix)).xsmall().ghost().label("Go to").on_click(cx.listener(move |this, _, window, cx| this.go_to_statement(place.clone(), window, cx))))
                })
        }).collect();
        v_flex()
            .id("sql-output-log")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&sql.log_scroll)
            .gap_0p5()
            .px_3()
            .py_2()
            .text_xs()
            .font_family(cx.theme().mono_font_family.clone())
            .when(sql.log.is_empty(), |log| log.child(div().text_color(muted).child("Nothing has run yet")))
            .children(lines)
            .into_any_element()
    }

    /// Adds up the cells selected, off the UI thread, once for each selection.
    pub(super) fn summarize_selection(&mut self, table: &Entity<TableState<SqlRows>>, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        let Tab::Result(ix) = sql.shown else { return };
        if sql.results.get(ix).is_none_or(|r| r.table != *table) {
            return;
        }
        let state = table.read(cx);
        let Some((rows, cols)) = state.selected_cells().filter(|(rows, cols)| rows.len() * cols.len() > 1) else {
            if sql.summary.take().is_some() {
                sql._summary = Task::ready(());
                cx.notify();
            }
            return;
        };
        let delegate = state.delegate();
        let key: SelectionKey = (ix, rows.clone(), cols.clone(), delegate.changes());
        if sql.summary.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let (_, all, order) = delegate.snapshot();
        let reals: Vec<usize> = cols.map(|c| delegate.real_column(c)).collect();
        sql._summary = cx.spawn(async move |this: WeakEntity<FileView>, cx| {
            cx.background_executor().timer(Duration::from_millis(60)).await;
            let summary = cx
                .background_spawn(async move {
                    let mut cells = Vec::new();
                    for &row in &order[rows.start.min(order.len())..rows.end.min(order.len())] {
                        if let Some(values) = all.get(row as usize) {
                            cells.extend(reals.iter().filter_map(|&c| values.get(c)));
                        }
                    }
                    crate::db::value::summarize(cells.into_iter())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(sql) = &mut this.sql {
                    sql.summary = Some((key, summary));
                }
                cx.notify();
            });
        });
    }

    /// The selection, written out for pasting.
    pub(super) fn copy_selection(&mut self, table: &WeakEntity<TableState<SqlRows>>, how: CopyAs, cx: &mut Context<Self>) {
        let Some(table) = table.upgrade() else { return };
        let Some(sql) = &self.sql else { return };
        let driver = sql.connection.as_deref().and_then(config::find).map_or(Driver::MySql, |c| c.driver);
        let state = table.read(cx);
        let Some((rows, cols)) = state.selected_cells() else { return };
        let delegate = state.delegate();
        let reals: Vec<usize> = cols.map(|c| delegate.real_column(c)).collect();
        let names: Vec<String> = reals.iter().map(|&c| delegate.columns()[c].name.clone()).collect();
        let picked: Vec<Vec<crate::db::value::Cell>> = rows.filter_map(|r| delegate.row_id(r)).map(|at| reals.iter().filter_map(|&c| delegate.value(at, c).cloned()).collect()).collect();
        let source = reals.first().and_then(|&c| delegate.columns()[c].source.as_ref()).map(|s| s.table.clone());
        let name = source.or_else(|| sql.results.iter().find(|r| r.table == table).map(|r| r.title.to_string())).unwrap_or_else(|| "result".into());
        let copying = cx.spawn(async move |this: WeakEntity<FileView>, cx| {
            let text = cx
                .background_spawn(async move {
                    match how {
                        CopyAs::Format(format) => export::to_string(format, names, &name, driver, picked.iter().map(Vec::as_slice)),
                        CopyAs::InList => {
                            let mut seen = std::collections::BTreeSet::new();
                            let values: Vec<String> = picked.iter().flatten().filter(|c| !c.is_null()).map(|c| export::sql_value(c, driver)).filter(|v| seen.insert(v.clone())).collect();
                            format!("({})", values.join(", "))
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
        });
        if let Some(sql) = &mut self.sql {
            sql._export = copying;
        }
    }

    /// The result narrowed to what is true of a cell, on the server.
    pub(super) fn add_filter(&mut self, table: &WeakEntity<TableState<SqlRows>>, condition: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &self.sql else { return };
        let Some(ix) = sql.results.iter().position(|r| r.table.downgrade() == *table) else { return };
        let old = sql.results[ix].origin.as_ref().map(|o| o.filter.trim().to_string()).unwrap_or_default();
        let filter = if old.is_empty() { condition } else { format!("({old}) AND {condition}") };
        self.read_window(ix, Some(filter), 0, window, cx);
    }

    /// A row a foreign key leads to, in a result of its own beside this one.
    pub(super) fn open_related(&mut self, statement: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sql) = &mut self.sql {
            if sql.busy() {
                return;
            }
            sql.keep_results = true;
        }
        self.run_text(statement, window, cx);
    }

    /// Opens or closes the search over the results.
    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::InputState;
        let Some(sql) = &mut self.sql else { return };
        if sql.search.take().is_some() {
            for result in &sql.results {
                result.table.update(cx, |t, cx| {
                    t.delegate_mut().set_hits(None);
                    cx.notify();
                });
            }
            return cx.notify();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search in this result"));
        cx.subscribe(&input, |this: &mut FileView, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_result(cx);
            }
        })
        .detach();
        input.update(cx, |i, cx| i.focus(window, cx));
        sql.search = Some(input);
        cx.notify();
    }

    /// After a pause in typing, and off the UI thread: it reads every cell.
    pub(super) fn search_result(&mut self, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        let Tab::Result(ix) = sql.shown else { return };
        let (Some(result), Some(input)) = (sql.results.get(ix), &sql.search) else { return };
        let needle = input.read(cx).value().to_string();
        let (table, rows) = (result.table.clone(), result.table.read(cx).delegate().all_rows());
        sql._search = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let hits = if needle.is_empty() { None } else { Some(cx.background_spawn(async move { search_hits(&rows, &needle) }).await) };
            let _ = table.update(cx, |t, cx| {
                t.delegate_mut().set_hits(hits);
                cx.notify();
            });
        });
    }

    /// One row, a field a line: for a table too wide to read across.
    pub(super) fn render_row_view(&self, result: &SqlResult, cx: &mut Context<Self>) -> AnyElement {
        let table = result.table.clone();
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let state = table.read(cx);
        let delegate = state.delegate();
        let count = delegate.shown_len();
        let row = state.selected_cell().map_or(0, |(row, _)| row).min(count.saturating_sub(1));
        let at = delegate.row_id(row);
        let fields: Vec<_> = delegate
            .columns()
            .iter()
            .enumerate()
            .map(|(real, column)| {
                let cell = at.and_then(|at| delegate.value(at, real));
                let null = cell.is_none_or(|c| c.is_null());
                let text: SharedString = cell.map_or("NULL".to_string(), |c| c.shown().into_owned()).into();
                h_flex()
                    .gap_3()
                    .py(px(3.))
                    .items_start()
                    .border_b_1()
                    .border_color(border)
                    .child(div().w(px(220.)).flex_none().truncate().text_color(muted).child(column.name.clone()))
                    .child(div().flex_1().min_w_0().when(null, |v| v.italic().text_color(muted)).child(text))
            })
            .collect();
        let step = |id: &'static str, label: &'static str, to: Option<usize>, table: Entity<TableState<SqlRows>>, cx: &mut Context<Self>| {
            Button::new(id).xsmall().ghost().label(label).disabled(to.is_none()).on_click(cx.listener(move |_, _, _, cx| {
                if let Some(to) = to {
                    table.update(cx, |t, cx| t.set_selected_cell(to, 0, cx));
                    cx.notify();
                }
            }))
        };
        let previous = step("sql-row-prev", "◀", row.checked_sub(1), table.clone(), cx);
        let next = step("sql-row-next", "▶", (row + 1 < count).then_some(row + 1), table, cx);
        v_flex()
            .id("sql-row-view")
            .test_support()
            .size_full()
            .text_xs()
            .child(h_flex().flex_none().gap_2().px_3().py_1().items_center().child(previous).child(div().text_color(muted).child(format!("row {} of {count}", row + 1))).child(next))
            .child(v_flex().id("sql-row-fields").flex_1().min_h_0().overflow_y_scroll().px_3().children(fields))
            .into_any_element()
    }
}

pub(super) fn new_table(columns: Vec<ColumnInfo>, window: &mut Window, cx: &mut Context<FileView>) -> Entity<TableState<SqlRows>> {
    let table = cx.new(|cx| TableState::new(SqlRows::new(columns), window, cx).col_movable(false).cell_selectable(true).loop_selection(false));
    cx.subscribe_in(&table, window, |this: &mut FileView, table, event: &TableEvent, window, cx| {
        if let TableEvent::DoubleClickedCell(row, col) = event {
            this.edit_cell(table.clone(), *row, *col, window, cx);
        }
    })
    .detach();
    cx.observe(&table, |this: &mut FileView, table, cx| this.summarize_selection(&table, cx)).detach();
    let (file, weak) = (cx.weak_entity(), table.downgrade());
    table.update(cx, |t, _| t.delegate_mut().set_menu(Rc::new(move |rows, at, real, menu, cx| cell_menu(&file, &weak, rows, at, real, menu, cx))));
    cx.subscribe(&table, |_: &mut FileView, table, event: &TableEvent, cx| {
        if let TableEvent::ColumnWidthsChanged(widths) = event {
            table.update(cx, |t, _| t.delegate_mut().remember_widths(widths));
        }
    })
    .detach();
    table
}
