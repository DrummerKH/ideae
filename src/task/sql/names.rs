//! The table or alias at the cursor: its definition, rows, DDL.

use super::*;

impl FileView {
    /// Frames the statement the cursor is in, once it stays a moment.
    pub(in crate::task) fn sql_cursor_moved(&mut self, cx: &mut Context<Self>) {
        let version = self.edit_version;
        let editor = self.editor.read(cx);
        let (cursor, selecting) = (editor.cursor(), !editor.selected_range().is_empty());
        let rope = editor.text().clone();
        let Some(sql) = &mut self.sql else { return };
        if sql.cursor_seen == (cursor, version) {
            return;
        }
        sql.cursor_seen = (cursor, version);
        let driver = sql.connection.as_deref().and_then(config::find).map_or(Driver::MySql, |c| c.driver);
        sql._cursor = cx.spawn(async move |this: WeakEntity<FileView>, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let place = if selecting {
                None
            } else {
                cx.background_spawn(async move {
                    let text = rope.to_string();
                    statement::at(&text, &statement::split_for(driver, &text), cursor)
                })
                .await
            };
            let _ = this.update(cx, |this, cx| {
                let color = cx.theme().muted_foreground.opacity(0.45);
                let editor = this.editor.clone();
                let Some(sql) = &mut this.sql else { return };
                let marks: Vec<RangeDecoration> = place.into_iter().map(|p| RangeDecoration::new(p).with_style(RangeDecorationStyle::Frame).with_color(color)).collect();
                match &sql.cursor_mark {
                    Some(mark) => mark.set(marks, cx),
                    None => sql.cursor_mark = Some(editor.update(cx, |state, cx| state.create_range_decorations_collection(marks, cx))),
                }
            });
        });
    }

    /// The name at the cursor, in the statement around it.
    pub(super) fn name_at_cursor(&self, cx: &App) -> Option<crate::db::schema::NameAt> {
        let sql = self.sql.as_ref()?;
        let driver = sql.connection.as_deref().and_then(config::find).map_or(Driver::MySql, |c| c.driver);
        let editor = self.editor.read(cx);
        let (text, cursor) = (editor.text().to_string(), editor.cursor());
        let around = statement::at(&text, &statement::split_for(driver, &text), cursor)?;
        if cursor < around.start || cursor > around.end {
            return None;
        }
        let schema = sql.schema.borrow().clone();
        let found = crate::db::schema::name_at(schema.as_deref(), &text[around.clone()], cursor - around.start)?;
        Some(match found {
            crate::db::schema::NameAt::Alias(place) => crate::db::schema::NameAt::Alias(place.start + around.start..place.end + around.start),
            other => other,
        })
    }

    pub(super) fn table_at_cursor(&self, cx: &App) -> Option<String> {
        use crate::db::schema::NameAt;
        match self.name_at_cursor(cx)? {
            NameAt::Table(table) | NameAt::Column { table, .. } => Some(table),
            NameAt::Alias(_) => None,
        }
    }

    /// The table in the Database panel, its columns, keys and indexes under it.
    pub(super) fn show_in_panel(&mut self, table: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.table_key(table) {
            let _ = self.task.update(cx, |t, cx| t.db_reveal(key, window, cx));
        }
    }

    /// The table as the panel names it: with the connection and the database of this file.
    fn table_key(&self, table: String) -> Option<(String, String, String)> {
        let sql = self.sql.as_ref()?;
        Some((sql.connection.clone()?, sql.database.clone()?, table))
    }

    /// Ctrl+B: a language server's answer if there is one; else an alias's
    /// declaration, the name in the schema, or a search of the project.
    pub(in crate::task) fn sql_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::db::schema::NameAt;
        use gpui_kit::component::input::GoToDefinition;
        let found = if self.lsp_client.is_some() { None } else { self.name_at_cursor(cx) };
        match found {
            // The cursor goes there, nothing selected: the next key must not type over the name.
            Some(NameAt::Alias(place)) => self.editor.update(cx, |state, cx| state.set_selected_range(place.start..place.start, cx)),
            Some(NameAt::Table(table) | NameAt::Column { table, .. }) => self.show_in_panel(table, window, cx),
            None => window.dispatch_action(Box::new(GoToDefinition), cx),
        }
    }

    pub(in crate::task) fn show_table_data(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.table_at_cursor(cx) {
            Some(table) => {
                let text = self.table_data_statement(&table);
                self.run_text(text, window, cx);
            }
            None => self.say_no_table(cx),
        }
    }

    pub(in crate::task) fn show_ddl_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.table_at_cursor(cx).and_then(|table| self.table_key(table)) {
            Some(key) => {
                let _ = self.task.update(cx, |t, cx| t.db_definition(key, window, cx));
            }
            None => self.say_no_table(cx),
        }
    }

    pub(super) fn say_no_table(&mut self, cx: &mut Context<Self>) {
        if let Some(sql) = &mut self.sql {
            let why = if sql.schema.borrow().is_some() { "The cursor is not on a table or a column of this database" } else { "Connect first: the schema tells what this name is" };
            sql.say(LogKind::Info, why, None);
            sql.panel = true;
            sql.shown = Tab::Output;
        }
        cx.notify();
    }
}
