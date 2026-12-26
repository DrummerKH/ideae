//! Cells changed in a result and rows added or deleted, kept until Save shows the statements they
//! are; a CSV file into a table.

use super::*;

impl FileView {
    /// Where a change of this cell goes; None when the server's answer does not tell.
    pub(super) fn cell_target(&self, table: &Entity<TableState<SqlRows>>, at: u32, real: usize, cx: &App) -> Option<CellTarget> {
        let sql = self.sql.as_ref()?;
        let driver = sql.connection.as_deref().and_then(config::find)?.driver;
        if driver == Driver::Redis {
            return None;
        }
        let result = sql.results.iter().find(|r| r.table == *table)?;
        // A change goes only to the database its row was read from.
        if !sql.is_from_here(result) {
            return None;
        }
        if result.origin.as_ref().is_some_and(|o| statement::top_words(&o.base).iter().any(|w| w == "union" || w == "group")) {
            return None;
        }
        let schema = sql.schema.borrow().clone()?;
        let delegate = table.read(cx).delegate();
        if delegate.is_added(at) {
            let source = delegate.columns().get(real)?.source.as_ref()?;
            if source.database.as_ref().is_some_and(|d| !d.eq_ignore_ascii_case(&schema.database)) {
                return None;
            }
            schema.table(&source.table).filter(|t| !t.view)?;
            return Some(CellTarget { table: source.table.clone(), column: source.column.clone(), key: Vec::new() });
        }
        let target = edit_target(&schema, delegate.columns(), real)?;
        // The key as it was read: a change waiting on it does not move the row.
        let key: Option<Vec<(String, String)>> = target.key.iter().map(|(name, place)| delegate.read_value(at, *place).filter(|c| !c.is_null()).map(|c| (name.clone(), export::sql_value(c, driver)))).collect();
        Some(CellTarget { table: target.table, column: target.column, key: key? })
    }

    /// A new value for a cell, or NULL: it waits for Save.
    pub(super) fn stage_cell(&mut self, table: &Entity<TableState<SqlRows>>, at: u32, real: usize, value: Option<String>, cx: &mut Context<Self>) {
        use crate::db::value::{Cell, Kind};
        let Some(target) = self.cell_target(table, at, real, cx) else { return };
        let Some(driver) = self.sql.as_ref().and_then(|s| s.connection.as_deref()).and_then(config::find).map(|c| c.driver) else { return };
        let kind = table.read(cx).delegate().columns().get(real).map_or(Kind::Text, |c| c.kind);
        let (literal, new_value) = match value {
            None => ("NULL".to_string(), Cell::Null),
            Some(text) => {
                let literal = if kind.right_aligned() { statement::literal(&text, driver) } else { driver.string(&text) };
                (literal, kind.cell(mysql::Value::Bytes(text.into_bytes())))
            }
        };
        let edit = StagedEdit { table: target.table, column: target.column, key: target.key, literal, value: new_value };
        table.update(cx, |t, cx| {
            t.delegate_mut().stage(at, real, edit);
            cx.notify();
        });
        cx.notify();
    }

    /// A double click: typed in place where it can change and fits, else shown whole.
    pub(super) fn edit_cell(&mut self, table: Entity<TableState<SqlRows>>, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        use crate::db::value::Cell;
        use gpui_kit::component::input::InputState;
        let delegate = table.read(cx).delegate();
        let (real, Some(at)) = (delegate.real_column(col), delegate.row_id(row)) else { return };
        let current = delegate.value(at, real).cloned().unwrap_or(Cell::Null);
        let text = if current.is_null() { String::new() } else { current.copied().into_owned() };
        let in_place = !delegate.is_deleted(at) && !matches!(current, Cell::Bytes(_)) && !text.contains('\n') && text.chars().count() <= 500 && self.cell_target(&table, at, real, cx).is_some();
        if !in_place {
            return self.open_value(table, at, real, window, cx);
        }
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |i, cx| i.set_value(text.clone(), window, cx));
        let (held, typed, was_null) = (table.clone(), text, current.is_null());
        cx.subscribe(&input, move |this: &mut FileView, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.finish_cell(&held, &input, &typed, was_null, cx);
            }
        })
        .detach();
        table.update(cx, |t, cx| {
            t.delegate_mut().begin_edit(at, real, input.clone());
            cx.notify();
        });
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
    }

    pub(super) fn finish_cell(&mut self, table: &Entity<TableState<SqlRows>>, input: &Entity<gpui_kit::component::input::InputState>, before: &str, was_null: bool, cx: &mut Context<Self>) {
        if !table.read(cx).delegate().is_editing(input) {
            return;
        }
        let text = input.read(cx).value().to_string();
        let Some((at, real, _)) = table.update(cx, |t, cx| {
            cx.notify();
            t.delegate_mut().end_edit()
        }) else {
            return;
        };
        // Left as it was: a NULL does not become an empty string for having been looked at.
        if text != before {
            self.stage_cell(table, at, real, Some(text), cx);
        } else if was_null {
            cx.notify();
        }
    }

    pub(super) fn add_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.sql.as_ref().and_then(|s| s.results.get(ix)).map(|r| r.table.clone()) else { return };
        let row = table.update(cx, |t, cx| {
            let row = t.delegate_mut().add_row();
            t.refresh(cx);
            t.set_selected_cell(row, 0, cx);
            // It is the last of them: out of sight in any table longer than the window.
            t.scroll_to_row(row, cx);
            t.scroll_to_col(0, cx);
            row
        });
        self.edit_cell(table, row, 0, window, cx);
    }

    pub(super) fn toggle_delete_row(&mut self, table: &Entity<TableState<SqlRows>>, at: u32, cx: &mut Context<Self>) {
        let delegate = table.read(cx).delegate();
        let added = delegate.is_added(at);
        let columns = delegate.columns().len();
        // Any column of the row tells its table and key.
        let target = if added { Some(CellTarget { table: String::new(), column: String::new(), key: Vec::new() }) } else { (0..columns).find_map(|real| self.cell_target(table, at, real, cx)) };
        let Some(target) = target else { return };
        table.update(cx, |t, cx| {
            t.delegate_mut().toggle_delete(at, target.table, target.key);
            t.refresh(cx);
        });
        cx.notify();
    }

    /// A value whole, in a dialog: to read, and where it can change, to change.
    pub(super) fn open_value(&mut self, table: Entity<TableState<SqlRows>>, at: u32, real: usize, window: &mut Window, cx: &mut Context<Self>) {
        use crate::db::value::Cell;
        use gpui_kit::component::input::{Textarea, TextareaState};
        let delegate = table.read(cx).delegate();
        let current = delegate.value(at, real).cloned().unwrap_or(Cell::Null);
        let value = if current.is_null() { String::new() } else { current.copied().into_owned() };
        let binary = matches!(current, Cell::Bytes(_));
        let deleted = delegate.is_deleted(at);
        let can_edit = !binary && !deleted && self.cell_target(&table, at, real, cx).is_some();
        let shown: String = value.chars().take(VALUE_SHOWN).collect();
        let cut = shown.len() < value.len();
        let json = looks_like_json(&shown);
        let area = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 24));
        area.update(cx, |a, cx| a.set_value(shown.clone(), window, cx));
        let focused = area.clone();
        let is_null = current.is_null();
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (field, value, formatting) = (area.clone(), value.clone(), area.clone());
            let update = can_edit && !cut;
            let (table, area, original, this) = (table.clone(), area.clone(), shown.clone(), this.clone());
            let save = Rc::new(move |to_null: bool, window: &mut Window, cx: &mut App| {
                let text = area.read(cx).value().to_string();
                window.close_dialog(cx);
                if !to_null && text == original && !is_null {
                    return;
                }
                if !to_null && text.is_empty() && is_null {
                    return;
                }
                let table = table.clone();
                let _ = this.update(cx, |f, cx| f.stage_cell(&table, at, real, (!to_null).then_some(text), cx));
                window.refresh();
            });
            let to_null = save.clone();
            dialog
                .title(if cut { "Value (its beginning; Copy takes it whole)" } else { "Value" })
                .w(px(720.))
                .content(move |content, _, _| content.child(Textarea::new(&field)))
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .when(json, |row| {
                            row.child(Button::new("sql-value-json").ghost().label("Format JSON").on_click(move |_, window, cx| {
                                let text = formatting.read(cx).value().to_string();
                                if let Some(pretty) = pretty_json(&text) {
                                    formatting.update(cx, |a, cx| a.set_value(pretty, window, cx));
                                }
                            }))
                        })
                        .child(Button::new("sql-value-copy").ghost().label("Copy").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(value.clone()))))
                        .when(update, |row| {
                            row.child(Button::new("sql-value-null").ghost().label("Set NULL").on_click(move |_, window, cx| to_null(true, window, cx)))
                                .child(Button::new("sql-value-update").ghost().label("Change").tooltip("Waits with the other changes until you press Save").on_click(move |_, window, cx| save(false, window, cx)))
                        })
                        .child(Button::new("sql-value-close").primary().label("Close").on_click(|_, window, cx| window.close_dialog(cx))),
                )
        });
        focused.update(cx, |a, cx| a.focus(window, cx));
    }

    /// A CSV file into a table: its columns matched by name, shown, then run on a word.
    pub(in crate::task) fn import_csv(&mut self, table: String, window: &mut Window, cx: &mut Context<Self>) {
        let again = table.clone();
        if self.production_asks((Vec::new(), Some(format!("Import a CSV file into {table}").into())), move |f, window, cx| f.import_csv(again.clone(), window, cx), window, cx) {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        let importing = cx.spawn_in(window, async move |this: WeakEntity<FileView>, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let reading = path.clone();
            let looked = cx.background_spawn(async move { crate::db::csv::look_at(&reading) }).await;
            let _ = this.update_in(cx, |this, window, cx| this.confirm_import(table, path, looked, window, cx));
        });
        if let Some(sql) = &mut self.sql {
            sql._import = importing;
        }
    }

    pub(super) fn confirm_import(&mut self, table: String, path: PathBuf, looked: std::io::Result<(Vec<String>, usize, u8)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        let unread = sql.schema.borrow().is_none();
        let known = sql.schema.borrow().as_ref().and_then(|s| s.table(&table).map(|t| t.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>())).unwrap_or_default();
        let problem = match &looked {
            Err(e) => Some(format!("{}: {e}", path.display())),
            Ok(_) if unread => Some(format!("the columns of {table} are not read yet. Try again")),
            Ok((header, ..)) => {
                let unknown: Vec<&String> = header.iter().filter(|h| !known.iter().any(|k| k.eq_ignore_ascii_case(h))).collect();
                (!unknown.is_empty()).then(|| format!("{table} has no column {}", unknown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")))
            }
        };
        if let Some(problem) = problem {
            sql.say(LogKind::Failed, format!("Nothing was imported: {problem}"), None);
            sql.panel = true;
            sql.shown = Tab::Output;
            return cx.notify();
        }
        let Ok((header, count, separator)) = looked else { return };
        let columns: Vec<String> = header.iter().filter_map(|h| known.iter().find(|k| k.eq_ignore_ascii_case(h)).cloned()).collect();
        let empty_is_null = Rc::new(std::cell::Cell::new(true));
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let (about, list, flag, read_flag, this, table, columns, path) = (format!("{count} rows from {} into {table}.", path.display()), columns.join(", "), empty_is_null.clone(), empty_is_null.clone(), this.clone(), table.clone(), columns.clone(), path.clone());
            dialog
                .title("Import this file?")
                .w(px(640.))
                .content(move |content, _, _| {
                    let flag = flag.clone();
                    content.child(
                        v_flex()
                            .gap_2()
                            .child(div().text_sm().child(about.clone()))
                            .child(div().text_xs().text_color(muted).child(format!("Columns: {list}")))
                            .child(gpui_kit::component::checkbox::Checkbox::new("sql-import-null").checked(flag.get()).label("An empty field is NULL (\"\" stays an empty string)").on_click(move |checked, window, _| {
                                flag.set(*checked);
                                window.refresh();
                            }))
                            .child(div().text_xs().text_color(muted).child("In one transaction: all of the rows are kept, or none.")),
                    )
                })
                .footer(h_flex().justify_end().gap_2().child(Button::new("sql-import-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx))).child(
                    Button::new("sql-import-go").primary().label("Import").on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        let (table, columns, path, empty) = (table.clone(), columns.clone(), path.clone(), read_flag.get());
                        let _ = this.update(cx, |f, cx| {
                            let Some(sql) = &mut f.sql else { return };
                            if sql.status != Status::Ready {
                                sql.say(LogKind::Failed, "Not connected: nothing was imported", None);
                                return cx.notify();
                            }
                            if let Some(session) = &sql.session {
                                sql.status = Status::Running;
                                // A table's tab shows what came in.
                                sql.reread = (sql.table && !sql.results.is_empty()).then_some(0);
                                sql.counted = None;
                                if sql.manual {
                                    sql.uncommitted = true;
                                }
                                sql.panel = true;
                                sql.shown = Tab::Output;
                                session.import_csv(table, columns, path, separator, empty);
                            }
                            cx.notify();
                        });
                    }),
                ))
        });
    }

    /// The statements the waiting changes make, before they run.
    pub(super) fn review_edits(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &self.sql else { return };
        let Some(result) = sql.results.get(ix) else { return };
        let driver = sql.connection.as_deref().and_then(config::find).map_or(Driver::MySql, |c| c.driver);
        let statements = result.table.read(cx).delegate().save_statements(driver);
        let adds = result.table.read(cx).delegate().edits().keys().any(|(at, _)| result.table.read(cx).delegate().is_added(*at));
        let manual = sql.manual;
        // Locked production asks with the same statements shown: once is enough.
        if sql.connection.as_deref().and_then(config::find).is_some_and(|c| crate::db::guard::may_write(&c).is_err()) {
            if let Some(sql) = &mut self.sql {
                sql.applying_added = adds;
            }
            return self.apply_edits(ix, statements, window, cx);
        }
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (mono, muted) = (cx.theme().mono_font_family.clone(), cx.theme().muted_foreground);
            let (list, run, this) = (statements.clone(), statements.clone(), this.clone());
            dialog
                .title(if statements.len() == 1 { "Save this change?".to_string() } else { format!("Save these {} changes?", statements.len()) })
                .w(px(760.))
                .content(move |content, _, _| {
                    content.child(
                        v_flex()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child(if manual { "They join the open transaction, and wait for Commit." } else { "In one transaction: all of them are kept, or none." }))
                            .child(v_flex().id("sql-review-list").max_h(px(380.)).overflow_y_scroll().gap_1().text_sm().font_family(mono.clone()).children(list.iter().map(|s| div().child(s.clone())))),
                    )
                })
                .footer(h_flex().justify_end().gap_2().child(Button::new("sql-review-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx))).child(
                    Button::new("sql-review-apply").primary().label("Save").on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        let run = run.clone();
                        let _ = this.update(cx, |f, cx| {
                            if let Some(sql) = &mut f.sql {
                                sql.applying_added = adds;
                            }
                            f.apply_edits(ix, run, window, cx)
                        });
                    }),
                ))
        });
    }

    pub(super) fn apply_edits(&mut self, ix: usize, statements: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let again = statements.clone();
        if self.production_asks((statements.clone(), None), move |f, window, cx| f.apply_edits(ix, again.clone(), window, cx), window, cx) {
            return;
        }
        let Some(sql) = &mut self.sql else { return };
        if sql.status != Status::Ready {
            sql.say(LogKind::Failed, "Not connected: the changes still wait for Save", None);
            sql.shown = Tab::Output;
            return cx.notify();
        }
        if let Some(from) = sql.results.get(ix).and_then(|r| sql.elsewhere(r)) {
            sql.say(LogKind::Failed, format!("Not saved: these rows are from {from}. Go back to it, or discard the changes"), None);
            sql.shown = Tab::Output;
            return cx.notify();
        }
        for text in &statements {
            sql.say(LogKind::Statement, one_line(text), None);
        }
        if let Some(session) = &sql.session {
            sql.applying = Some(ix);
            sql.status = Status::Running;
            session.apply_batch(statements);
        }
        cx.notify();
    }
}

/// A cell's menu past Copy: what it can be pasted as, what it narrows the
/// result to, where its foreign keys lead, and what can be done to its row.
pub(super) fn cell_menu(file: &WeakEntity<FileView>, table: &WeakEntity<TableState<SqlRows>>, rows: &SqlRows, at: u32, real: usize, mut menu: gpui_kit::component::menu::PopupMenu, cx: &App) -> gpui_kit::component::menu::PopupMenu {
    let Some(view) = file.upgrade() else { return menu };
    let f = view.read(cx);
    let Some(sql) = &f.sql else { return menu };
    let driver = sql.connection.as_deref().and_then(config::find).map_or(Driver::MySql, |c| c.driver);
    menu = menu.separator().label("Copy selection as");
    let kinds = [("TSV with headers", CopyAs::Format(Format::Tsv)), ("CSV", CopyAs::Format(Format::Csv)), ("JSON", CopyAs::Format(Format::Json)), ("Markdown", CopyAs::Format(Format::Markdown)), ("SQL INSERT", CopyAs::Format(Format::Insert)), ("IN (…) list", CopyAs::InList)];
    for (label, how) in kinds {
        if driver == Driver::Redis && matches!(how, CopyAs::InList | CopyAs::Format(Format::Insert)) {
            continue;
        }
        let (file, table) = (file.clone(), table.clone());
        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = file.update(cx, |f, cx| f.copy_selection(&table, how, cx));
        }));
    }
    let Some(column) = rows.columns().get(real) else { return menu };
    let value = rows.read_value(at, real).cloned();
    let result = sql.results.iter().find(|r| r.table.downgrade() == *table);
    let here = result.is_some_and(|r| sql.is_from_here(r));
    if here && driver != Driver::Redis && result.is_some_and(|r| r.origin.is_some()) && !rows.is_added(at) {
        let name = driver.quoted(&column.name);
        let conditions: Vec<(String, String)> = match &value {
            Some(cell) if cell.is_null() => vec![(format!("{} IS NULL", column.name), format!("{name} IS NULL")), (format!("{} IS NOT NULL", column.name), format!("{name} IS NOT NULL"))],
            Some(cell) => {
                let literal = export::sql_value(cell, driver);
                let shown = ideae_core::text::ellipsized(&literal, 32);
                vec![(format!("{} = {shown}", column.name), format!("{name} = {literal}")), (format!("{} <> {shown}", column.name), format!("{name} <> {literal}"))]
            }
            None => Vec::new(),
        };
        menu = menu.separator().label("Filter");
        for (label, condition) in conditions {
            let (file, table) = (file.clone(), table.clone());
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                let _ = file.update(cx, |f, cx| f.add_filter(&table, condition.clone(), window, cx));
            }));
        }
    }
    let schema = sql.schema.borrow().clone();
    if let (true, Some(schema), Some(source), Some(cell)) = (here, &schema, &column.source, value.as_ref().filter(|c| !c.is_null()))
        && source.database.as_ref().is_none_or(|d| d.eq_ignore_ascii_case(&schema.database))
    {
        let literal = export::sql_value(cell, driver);
        let shown = ideae_core::text::ellipsized(&literal, 24);
        let out = schema.foreign_keys.iter().filter(|k| k.table == source.table && k.column == source.column).map(|k| (&k.to_table, &k.to_column));
        let back = schema.foreign_keys.iter().filter(|k| k.to_table == source.table && k.to_column == source.column).map(|k| (&k.table, &k.column));
        let links: Vec<(String, String)> = out.chain(back).map(|(table, col)| (format!("{table} where {col} = {shown}"), format!("SELECT * FROM {} WHERE {} = {literal} LIMIT 500", driver.quoted(table), driver.quoted(col)))).collect();
        if !links.is_empty() {
            menu = menu.separator().label("Open related");
            for (label, statement) in links {
                let file = file.clone();
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let _ = file.update(cx, |f, cx| f.open_related(statement.clone(), window, cx));
                }));
            }
        }
    }
    if let Some(strong) = table.upgrade() {
        let open = {
            let (file, strong) = (file.clone(), strong.clone());
            PopupMenuItem::new("Show value…").on_click(move |_, window, cx| {
                let strong = strong.clone();
                let _ = file.update(cx, |f, cx| f.open_value(strong, at, real, window, cx));
            })
        };
        menu = menu.separator().item(open);
        let editable = here && !rows.is_deleted(at) && column.source.is_some() && driver != Driver::Redis && result.is_some() && schema.as_ref().is_some_and(|s| column.source.as_ref().is_some_and(|c| s.table(&c.table).is_some_and(|t| !t.view)));
        if editable {
            let (file_null, table_null) = (file.clone(), strong.clone());
            menu = menu.item(PopupMenuItem::new("Set NULL").on_click(move |_, _, cx| {
                let _ = file_null.update(cx, |f, cx| f.stage_cell(&table_null, at, real, None, cx));
            }));
        }
        if editable || (here && rows.is_deleted(at)) {
            let (file, strong) = (file.clone(), strong.clone());
            let label = if rows.is_deleted(at) { "Keep this row" } else { "Delete row" };
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let _ = file.update(cx, |f, cx| f.toggle_delete_row(&strong, at, cx));
            }));
        }
    }
    menu
}

pub(super) fn looks_like_json(text: &str) -> bool {
    let trimmed = text.trim_start();
    (trimmed.starts_with('{') || trimmed.starts_with('[')) && pretty_json(text).is_some()
}

pub(super) fn pretty_json(text: &str) -> Option<String> {
    serde_json::to_string_pretty(&serde_json::from_str::<serde_json::Value>(text).ok()?).ok()
}
