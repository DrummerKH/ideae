//! A statement on its way to the server: which, on what connection, asked first where it writes to
//! production, its values filled in, and what the server says back.

use super::*;

impl FileView {
    pub(in crate::task) fn run_statement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            return self.read_table(window, cx);
        }
        let Some(sql) = &self.sql else { return };
        if sql.busy() {
            return;
        }
        let Some(connection) = sql.connection.clone().filter(|id| config::find(id).is_some()) else {
            return self.ask_which_connection(window, cx);
        };
        let driver = config::find(&connection).map_or(Driver::MySql, |c| c.driver);
        let editor = self.editor.read(cx);
        let (rope, selection, cursor) = (editor.text().clone(), editor.selected_range(), editor.cursor());
        let picking = cx.spawn_in(window, async move |this: WeakEntity<FileView>, cx| {
            let statements = cx.background_spawn(async move { pick(driver, &rope.to_string(), selection, cursor) }).await;
            let _ = this.update_in(cx, |this, window, cx| this.with_parameter_values(connection, statements, window, cx));
        });
        if let Some(sql) = &mut self.sql {
            sql._pick = picking;
            // Asked anew, how many there are is not known.
            sql.counted = None;
        }
    }

    /// A run with no connection chosen: asks which, and goes on with it.
    pub(super) fn ask_which_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if config::list().is_empty() {
            return self.ask_for_connection(window, cx);
        }
        let this = cx.weak_entity();
        super::sql_dialog::choose_connection_dialog(
            "Run against which connection?",
            self.root.clone(),
            false,
            Rc::new(move |id, window, cx| {
                let _ = this.update(cx, |f, cx| {
                    let database = config::find(&id).and_then(|c| c.database);
                    config::remember(&f.path, &id, database.as_deref());
                    if let Some(sql) = &mut f.sql {
                        sql.connection = Some(id);
                        sql.database = database;
                    }
                    f.run_statement(window, cx);
                });
            }),
            window,
            cx,
        );
    }

    pub(super) fn ask_for_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        super::sql_dialog::connection_dialog(
            None,
            Some(Rc::new(move |id: String, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |f, cx| f.choose_connection(id, window, cx));
            })),
            window,
            cx,
        );
    }

    /// An `UPDATE` or `DELETE` with no `WHERE` is asked about first. Enter does
    /// not answer: it takes the pointer on the button.
    pub(super) fn with_parameter_values(&mut self, connection: String, statements: Vec<(Range<usize>, String)>, window: &mut Window, cx: &mut Context<Self>) {
        let driver = config::find(&connection).map_or(Driver::MySql, |c| c.driver);
        let every: Vec<String> = if driver == Driver::Redis { Vec::new() } else { statements.iter().filter(|(_, s)| statement::changes_every_row(s)).map(|(_, s)| one_line(s)).collect() };
        // On locked production the one question says both (`start_run`).
        if every.is_empty() || config::find(&connection).is_some_and(|c| crate::db::guard::may_write(&c).is_err()) {
            return self.fill_parameters(connection, statements, window, cx);
        }
        let target = config::find(&connection).map_or_else(String::new, |c| c.name);
        let this = cx.weak_entity();
        let held = Rc::new(RefCell::new(Some((connection, statements))));
        window.open_dialog(cx, move |dialog, _, cx| {
            let (mono, muted) = (cx.theme().mono_font_family.clone(), cx.theme().muted_foreground);
            let (every, target, this, held) = (every.clone(), target.clone(), this.clone(), held.clone());
            dialog
                .title("Change every row?")
                .w(px(640.))
                .content(move |content, _, _| {
                    content.child(
                        v_flex()
                            .gap_2()
                            .child(div().text_sm().text_color(muted).child(format!("No WHERE: on {target} this changes every row of the table.")))
                            .children(every.iter().map(|s| div().text_sm().font_family(mono.clone()).child(s.clone()))),
                    )
                })
                .footer(h_flex().justify_end().gap_2().child(Button::new("sql-every-cancel").primary().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx))).child(
                    Button::new("sql-every-run").danger().label("Run it").on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        let Some((connection, statements)) = held.borrow_mut().take() else { return };
                        let _ = this.update(cx, |f, cx| f.fill_parameters(connection, statements, window, cx));
                    }),
                ))
        });
    }

    /// Asks for the values of `:name` parameters, if the statements have any.
    pub(super) fn fill_parameters(&mut self, connection: String, statements: Vec<(Range<usize>, String)>, window: &mut Window, cx: &mut Context<Self>) {
        let driver = config::find(&connection).map_or(Driver::MySql, |c| c.driver);
        // A Redis line's `:` is its own: key names are written that way.
        if driver == Driver::Redis {
            return self.start_run(connection, statements, window, cx);
        }
        let mut names: Vec<String> = Vec::new();
        for (_, text) in &statements {
            for name in statement::parameters(text) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        if names.is_empty() {
            return self.start_run(connection, statements, window, cx);
        }
        use gpui_kit::component::input::{Input, InputState};
        let last = self.sql.as_ref().map(|s| s.parameters.clone()).unwrap_or_default();
        let fields: Vec<(String, Entity<InputState>)> = names
            .into_iter()
            .map(|name| {
                let value = last.get(&name).cloned().unwrap_or_default();
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("A value, a number or NULL"));
                input.update(cx, |i, cx| i.set_value(value, window, cx));
                (name, input)
            })
            .collect();
        let first = fields.first().map(|(_, input)| input.clone());
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let go = {
                let (fields, this, connection, statements) = (fields.clone(), this.clone(), connection.clone(), statements.clone());
                Rc::new(move |window: &mut Window, cx: &mut App| {
                    let values: std::collections::HashMap<String, String> = fields.iter().map(|(n, i)| (n.clone(), i.read(cx).value().to_string())).collect();
                    let filled: Vec<_> = statements.iter().map(|(r, text)| (r.clone(), statement::with_parameters(text, driver, |n| values.get(n).cloned()))).collect();
                    window.close_dialog(cx);
                    let connection = connection.clone();
                    let _ = this.update(cx, |f, cx| {
                        if let Some(sql) = &mut f.sql {
                            sql.parameters.extend(values);
                        }
                        f.start_run(connection, filled, window, cx);
                    });
                })
            };
            let rows = fields.clone();
            dialog
                .title("Parameters")
                .w(px(480.))
                .on_ok({
                    let go = go.clone();
                    move |_, window, cx| {
                        go(window, cx);
                        false
                    }
                })
                .content(move |content, _, _| {
                    content.child(v_flex().gap_2().children(rows.iter().map(|(name, input)| {
                        h_flex().gap_2().items_center().child(div().w(px(120.)).flex_none().text_sm().child(format!(":{name}"))).child(div().flex_1().child(Input::new(input)))
                    })))
                })
                .footer(h_flex().justify_end().gap_2().child(Button::new("sql-params-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx))).child(
                    Button::new("sql-params-run").primary().label("Run").on_click({
                        let go = go.clone();
                        move |_, window, cx| go(window, cx)
                    }),
                ))
        });
        // After the dialog took the keyboard: what is typed next is the value.
        if let Some(input) = first {
            input.update(cx, |i, cx| {
                i.focus(window, cx);
                i.select_all(window, cx);
            });
        }
    }

    /// Every statement of the file, once it has been said how many.
    pub(in crate::task) fn run_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            return self.read_table(window, cx);
        }
        let Some(sql) = &self.sql else { return };
        if sql.busy() {
            return;
        }
        let Some(connection) = sql.connection.clone().filter(|id| config::find(id).is_some()) else {
            return self.ask_for_connection(window, cx);
        };
        let target = config::find(&connection).map_or_else(String::new, |c| c.name);
        let driver = config::find(&connection).map_or(Driver::MySql, |c| c.driver);
        let rope = self.editor.read(cx).text().clone();
        let picking = cx.spawn_in(window, async move |this: WeakEntity<FileView>, cx| {
            let statements = cx
                .background_spawn(async move {
                    let text = rope.to_string();
                    statement::split_for(driver, &text).into_iter().map(|r| (r.clone(), text[r].to_string())).collect::<Vec<_>>()
                })
                .await;
            let _ = this.update_in(cx, |_, window, cx| {
                let count = statements.len();
                let weak = cx.weak_entity();
                let (held, connection) = (Rc::new(RefCell::new(Some(statements))), connection.clone());
                window.open_dialog(cx, move |dialog, _, _| {
                    let (held, weak, connection) = (held.clone(), weak.clone(), connection.clone());
                    dialog
                        .title("Run the whole file?")
                        .w(px(460.))
                        .content({
                            let text = format!("{} on {target}, one after another. The run stops at the first error.", if count == 1 { "1 statement".to_string() } else { format!("{count} statements") });
                            move |content, _, _| content.child(div().text_sm().child(text.clone()))
                        })
                        .footer(h_flex().justify_end().gap_2().child(Button::new("sql-file-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx))).child(
                            Button::new("sql-file-run").primary().label("Run all").on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let Some(statements) = held.borrow_mut().take() else { return };
                                let connection = connection.clone();
                                let _ = weak.update(cx, |f, cx| f.with_parameter_values(connection, statements, window, cx));
                            }),
                        ))
                });
            });
        });
        if let Some(sql) = &mut self.sql {
            sql._pick = picking;
        }
    }

    /// Lays out the selection's statements, else the whole file's. Statements
    /// it cannot lay out without changing them stay as they are.
    pub(in crate::task) fn format_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            return;
        }
        let is_redis = self.sql.as_ref().and_then(|s| s.connection.as_deref()).and_then(config::find).is_some_and(|c| c.driver == Driver::Redis);
        if is_redis || self.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("redis")) {
            return;
        }
        let editor = self.editor.read(cx);
        let (rope, selection) = (editor.text().clone(), editor.selected_range());
        let version = self.edit_version;
        let picking = cx.spawn_in(window, async move |this: WeakEntity<FileView>, cx| {
            let done = cx
                .background_spawn(async move {
                    let text = rope.to_string();
                    let within = if selection.is_empty() { 0..text.len() } else { selection };
                    crate::db::format::replace(&text, within)
                })
                .await;
            let Some((range, laid_out)) = done else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                // Typed in meanwhile: the places no longer hold.
                if this.edit_version != version {
                    return;
                }
                this.editor.update(cx, |state, cx| {
                    state.set_selected_range(range, cx);
                    state.replace(laid_out, window, cx);
                });
            });
        });
        if let Some(sql) = &mut self.sql {
            sql._pick = picking;
        }
    }

    /// `EXPLAIN` of the statement at the cursor; the file is not changed.
    pub(in crate::task) fn explain_statement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            return;
        }
        let Some(sql) = &self.sql else { return };
        if sql.busy() {
            return;
        }
        let Some(connection) = sql.connection.clone().filter(|id| config::find(id).is_some()) else {
            return self.ask_for_connection(window, cx);
        };
        let driver = config::find(&connection).map_or(Driver::MySql, |c| c.driver);
        let editor = self.editor.read(cx);
        let (rope, selection, cursor) = (editor.text().clone(), editor.selected_range(), editor.cursor());
        let picking = cx.spawn_in(window, async move |this: WeakEntity<FileView>, cx| {
            let statements = cx.background_spawn(async move { pick(driver, &rope.to_string(), selection, cursor) }).await;
            let explained: Vec<_> = statements.into_iter().take(1).map(|(r, text)| (r, format!("EXPLAIN {text}"))).collect();
            let _ = this.update_in(cx, |this, window, cx| this.with_parameter_values(connection, explained, window, cx));
        });
        if let Some(sql) = &mut self.sql {
            sql._pick = picking;
        }
    }

    /// This file's connection is production and locked: asks to write `what` there, and runs
    /// `again` once it is unlocked. False when there is nothing to ask.
    pub(super) fn production_asks(&self, what: (Vec<String>, Option<SharedString>), again: impl Fn(&mut FileView, &mut Window, &mut Context<FileView>) + 'static, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(connection) = self.sql.as_ref().and_then(|s| s.connection.as_deref()).and_then(config::find).filter(|c| crate::db::guard::may_write(c).is_err()) else { return false };
        let (this, again) = (cx.weak_entity(), Rc::new(again));
        let then: super::sql_guard::Then = Rc::new(move |window, cx| {
            let again = again.clone();
            let _ = this.update(cx, |f, cx| again(f, window, cx));
        });
        let write = super::sql_guard::Write { statements: what.0, about: what.1, ..super::sql_guard::Write::to(&connection.id) };
        super::sql_guard::production_gate(write, then, window, cx);
        true
    }

    /// Production was asked about and the answer was no.
    pub(super) fn not_run(&mut self, connection: &str, cx: &mut Context<Self>) {
        if let Some(sql) = &mut self.sql {
            sql.say(LogKind::Info, format!("Not run on {connection}"), None);
            sql.panel = true;
            sql.shown = Tab::Output;
        }
        cx.notify();
    }

    pub(super) fn start_run(&mut self, connection: String, statements: Vec<(Range<usize>, String)>, window: &mut Window, cx: &mut Context<Self>) {
        // What writes to production asks first: here, and refused by the session too.
        // What this run was for (a page, a sort, a followed key) waits with it, and is
        // gone with a Cancel, not left for the next statement.
        let writing = config::find(&connection).map(|c| {
            statements.iter().filter(|(_, sql)| crate::db::guard::may_run(&c, sql).is_err()).map(|(_, sql)| sql.clone()).collect::<Vec<_>>()
        });
        if let Some(writing) = writing.filter(|w| !w.is_empty()) {
            let every = config::find(&connection).is_some_and(|c| c.driver != Driver::Redis) && writing.iter().any(|sql| statement::changes_every_row(sql));
            let mut write = super::sql_guard::Write {
                statements: writing,
                warning: every.then(|| "No WHERE: this changes every row of the table.".into()),
                ..super::sql_guard::Write::to(&connection)
            };
            let held = self.sql.as_mut().map(|sql| (sql.next_origin.take(), std::mem::take(&mut sql.keep_results)));
            let held = Rc::new(RefCell::new(held));
            let this = cx.weak_entity();
            let (declined, name) = (this.clone(), config::find(&connection).map_or_else(String::new, |c| c.name));
            write.otherwise = Some(Rc::new(move |_, cx| {
                let _ = declined.update(cx, |f, cx| f.not_run(&name, cx));
            }));
            let then: super::sql_guard::Then = Rc::new(move |window, cx| {
                let (connection, statements) = (connection.clone(), statements.clone());
                let held = held.borrow_mut().take();
                let _ = this.update(cx, |f, cx| {
                    if let (Some(sql), Some((origin, keep))) = (&mut f.sql, held) {
                        sql.next_origin = origin;
                        sql.keep_results = keep;
                    }
                    f.start_run(connection, statements, window, cx)
                });
            });
            return super::sql_guard::production_gate(write, then, window, cx);
        }
        let color = cx.theme().primary.opacity(0.12);
        let marks: Vec<RangeDecoration> = statements.iter().map(|(r, _)| RangeDecoration::new(r.clone()).with_style(RangeDecorationStyle::Fill).with_color(color)).collect();
        let editor = self.editor.clone();
        let Some(sql) = &mut self.sql else { return };
        sql.panel = true;
        if statements.is_empty() {
            sql.say(LogKind::Failed, "No statement here to run", None);
            sql.shown = Tab::Output;
            cx.notify();
            return;
        }
        // Cell changes not saved yet are not thrown away by the next statement,
        // nor is the result a foreign key was followed from.
        let keep = std::mem::take(&mut sql.keep_results);
        sql.replace_results = false;
        sql.filter_error = None;
        if !keep {
            // Another window onto a result: that one is seen until the server answers, and after it refuses.
            sql.replace_results = sql.next_origin.is_some();
            if !sql.replace_results {
                sql.results.retain(|r| r.pinned || r.table.read(cx).delegate().has_changes());
            }
        }
        if !sql.replace_results || sql.results.is_empty() {
            sql.shown = Tab::Output;
        }
        if let Some(mark) = &sql.error_mark {
            mark.clear(cx);
        }
        sql.running = statements.clone();
        if let Some(id) = &sql.connection {
            // A page or a filter is the same statement looked at: not one more in the history.
            if sql.next_origin.is_none() {
                crate::db::history::add(id.clone(), sql.database.clone(), statements.iter().map(|(_, s)| s.clone()).collect());
            }
        }
        match &sql.mark {
            Some(mark) => mark.set(marks, cx),
            None => sql.mark = Some(editor.update(cx, |state, cx| state.create_range_decorations_collection(marks, cx))),
        }
        match &sql.session {
            Some(session) if sql.status == Status::Ready => {
                sql.status = Status::Running;
                sql.outcome = Outcome::Running;
                session.run(statements);
            }
            _ => {
                sql.outcome = Outcome::Running;
                sql.pending = Some(statements);
                self.connect(connection, window, cx);
            }
        }
        cx.notify();
    }

    pub(in crate::task) fn stop_statement(&mut self, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        if sql.outcome == Outcome::Running {
            sql.outcome = Outcome::None;
        }
        match sql.status {
            Status::Running => {
                if let Some(session) = &sql.session {
                    session.stop();
                }
            }
            Status::Connecting => {
                sql.end();
                cx.notify();
            }
            _ => {}
        }
    }

    pub(in crate::task) fn choose_connection(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let holds = self.sql_holds(cx);
        if let Some(sql) = &mut self.sql
            && holds
        {
            sql.say(LogKind::Failed, "Commit or roll back, and apply or discard the cell changes first: another connection would lose them", None);
            sql.panel = true;
            sql.shown = Tab::Output;
            return cx.notify();
        }
        // A table's tab is of one database, whatever the connection's own is.
        let database = match &self.sql {
            Some(sql) if sql.table => sql.database.clone(),
            _ => config::find(&id).and_then(|c| c.database),
        };
        config::remember(&self.path, &id, database.as_deref());
        let Some(sql) = &mut self.sql else { return };
        sql.end();
        sql.connection = Some(id.clone());
        sql.database = database;
        sql.databases.clear();
        sql.version = None;
        *sql.schema.borrow_mut() = None;
        self.connect(id, window, cx);
        cx.notify();
    }

    pub(super) fn choose_database(&mut self, name: String, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let holds = self.sql_holds(cx);
        let Some(sql) = &mut self.sql else { return };
        if sql.status == Status::Running {
            return;
        }
        if holds {
            sql.say(LogKind::Failed, "Commit or roll back, and save or discard the cell changes first: another database would lose them", None);
            sql.panel = true;
            sql.shown = Tab::Output;
            return cx.notify();
        }
        if let Some(connection) = &sql.connection {
            config::remember(&path, connection, Some(&name));
        }
        *sql.schema.borrow_mut() = None;
        if let Some(session) = &sql.session {
            session.use_database(name.clone());
            session.load_schema(name.clone());
        }
        sql.database = Some(name);
        cx.notify();
    }

    /// Typing in a file that has a database and has not connected yet: its
    /// schema is read for the completions, as kept or from the server. A
    /// connection whose password would ask first gives only what was kept (its store's question, a KeePass file
    /// not open): nothing is asked for what the user did not do.
    pub(in crate::task) fn want_schema(&mut self, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        if sql.session.is_some() || sql.schema.borrow().is_some() {
            return;
        }
        let (Some(id), Some(database)) = (sql.connection.clone(), sql.database.clone()) else { return };
        let asked = (id, database);
        // Per keystroke: no more than comparing names, until something is to be read.
        let unasked = |connection: &crate::db::config::Connection| !crate::db::password::would_ask(connection);
        if let Some((id, database, was_locked)) = &sql.schema_asked
            && (id, database) == (&asked.0, &asked.1)
            && !(*was_locked && crate::db::config::find(id).is_some_and(|c| unasked(&c)))
        {
            return;
        }
        let Some(connection) = crate::db::config::find(&asked.0) else { return };
        let locked = !unasked(&connection);
        sql.schema_asked = Some((asked.0.clone(), asked.1.clone(), locked));
        sql._schema = cx.spawn(async move |this: WeakEntity<FileView>, cx| {
            // What was kept first: the keyring is asked only when there is nothing.
            let (id, database) = (connection.id.clone(), asked.1.clone());
            let mut read = cx.background_spawn(async move { crate::db::schema_cache::read(&id, &database).map(|(_, schema)| schema) }).await;
            if read.is_none() {
                let Ok(password) = this.update(cx, |_, cx| crate::db::password::read_unasked_for(&connection, cx)) else { return };
                if let Ok(password) = password.await {
                    let database = asked.1.clone();
                    read = cx.background_spawn(crate::procs::on_thread(move || crate::db::browse::schema(&connection, password, &database))).await.ok();
                }
            }
            let Some(schema) = read else { return };
            let _ = this.update(cx, |this, _| {
                let Some(sql) = &this.sql else { return };
                let same = sql.connection.as_ref() == Some(&asked.0) && sql.database.as_ref() == Some(&asked.1);
                if same && sql.schema.borrow().is_none() {
                    *sql.schema.borrow_mut() = Some(Arc::new(schema));
                }
            });
        });
    }

    pub(super) fn connect(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        // What waited to run does not: its connection is gone, or production is locked.
        let not_run = |sql: &mut SqlFile| {
            if sql.outcome == Outcome::Running {
                sql.outcome = Outcome::Failed;
            }
        };
        let Some(connection) = config::find(&id) else {
            if let Some(sql) = &mut self.sql {
                not_run(sql);
            }
            return cx.notify();
        };
        let password = crate::db::password::read_for(&connection, cx);
        let Some(sql) = &mut self.sql else { return };
        sql.session = None;
        sql.status = Status::Connecting;
        let database = sql.database.clone();
        sql._events = cx.spawn_in(window, async move |this: WeakEntity<FileView>, cx| {
            let password = match password.await {
                Ok(password) => password,
                Err(e) => {
                    let said = crate::db::password::told(&e);
                    let _ = this.update_in(cx, |this, window, cx| this.sql_event(Event::Lost(said), window, cx));
                    return;
                }
            };
            let (session, events) = Session::start(connection, password, database);
            if this.update(cx, |this, _| {
                if let Some(sql) = &mut this.sql {
                    sql.session = Some(session);
                }
            }).is_err() {
                return;
            }
            while let Ok(event) = events.recv().await {
                if this.update_in(cx, |this, window, cx| this.sql_event(event, window, cx)).is_err() {
                    break;
                }
            }
        });
    }

    pub(super) fn sql_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        match event {
            Event::Connected { version, encrypted } => {
                sql.encrypted = encrypted;
                let product = sql.connection.as_deref().and_then(config::find).map_or("Server", |c| c.driver.name());
                let tunnel = sql.connection.as_deref().and_then(config::find).is_some_and(|c| c.ssh.is_some());
                let here = sql.connection.as_deref().and_then(config::find).is_some_and(|c| c.is_here());
                let how = match (tunnel, encrypted) {
                    (true, true) => "through the bastion, encrypted to the server",
                    (true, false) => "through the bastion, not encrypted past it",
                    (false, true) => "encrypted",
                    (false, false) if here => "on this machine",
                    (false, false) => "NOT encrypted",
                };
                sql.say(if tunnel || encrypted || here { LogKind::Info } else { LogKind::Failed }, format!("Connected: {product} {version}, {how}"), None);
                sql.version = Some(version.into());
                sql.status = Status::Ready;
                if let Some(session) = &sql.session {
                    session.list_databases();
                    if let Some(database) = sql.database.clone() {
                        session.load_schema(database);
                    }
                    if sql.manual {
                        session.set_manual(true);
                    }
                    if let Some(statements) = sql.pending.take() {
                        sql.status = Status::Running;
                        session.run(statements);
                    }
                }
            }
            Event::Lost(message) => {
                if sql.outcome == Outcome::Running {
                    sql.outcome = Outcome::Failed;
                }
                sql.next_origin = None;
                sql.replace_results = false;
                sql.applying = None;
                sql.reread = None;
                if sql.uncommitted {
                    sql.say(LogKind::Failed, "The open transaction is gone with the connection: its changes were not kept", None);
                }
                let refused = login_refused(&message);
                sql.say(LogKind::Failed, message, None);
                sql.session = None;
                sql.pending = None;
                sql.running.clear();
                (sql.uncommitted, sql.may_hold) = (false, false);
                sql.status = Status::Off;
                sql.version = None;
                sql.panel = true;
                sql.shown = Tab::Output;
                // A connection imported, or a password changed: asked where it can be typed.
                if refused && let Some(id) = sql.connection.clone() {
                    sql.say(LogKind::Info, "Check the login and the password of this connection", None);
                    let this = cx.weak_entity();
                    let again = id.clone();
                    super::sql_dialog::connection_dialog(
                        Some(id),
                        Some(Rc::new(move |_: String, window: &mut Window, cx: &mut App| {
                            let _ = this.update(cx, |f, cx| f.choose_connection(again.clone(), window, cx));
                        })),
                        window,
                        cx,
                    );
                }
            }
            Event::Databases(names) => sql.databases = names,
            Event::Result { statement, columns } => {
                let ran = sql.running.iter().find(|(r, _)| *r == statement).map(|(_, s)| s.clone()).unwrap_or_default();
                let schema = sql.schema.borrow().clone();
                let mut origin = sql.next_origin.take().or_else(|| only_reads(&ran).then(|| Origin { base: ran.clone(), ..Default::default() }));
                if let Some(origin) = &mut origin {
                    origin.tie_break = key_places(schema.as_deref(), &columns);
                }
                let current = origin.as_ref().and_then(|o| o.sort).map(|(c, down)| (c, if down { ColumnSort::Descending } else { ColumnSort::Ascending }));
                let table = new_table(columns, window, cx);
                if origin.is_some() {
                    let (file, weak) = (cx.weak_entity(), table.downgrade());
                    table.update(cx, |t, _| {
                        t.delegate_mut().set_server_sort(
                            Rc::new(move |column, sort, window, cx| {
                                let _ = file.update(cx, |f, cx| f.sort_on_server(&weak, column, sort, window, cx));
                            }),
                            current,
                        );
                    });
                }
                // Named after what it looks at: a filter's wrapper would name it SELECT.
                let title = match origin.as_ref().and_then(|o| o.page) {
                    Some(_) => self.path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
                    None => title_of(origin.as_ref().map_or(&ran, |o| &o.base)),
                };
                let from = (sql.connection.clone(), sql.database.clone());
                if std::mem::take(&mut sql.replace_results) {
                    sql.results.retain(|r| r.pinned || r.table.read(cx).delegate().has_changes());
                }
                sql.results.push(SqlResult { title: title.into(), origin, statement, sql: ran, table, open: true, cut: false, said: None, pinned: false, row_view: false, from });
                sql.shown = Tab::Result(sql.results.len() - 1);
                self.sync_filter(window, cx);
                return cx.notify();
            }
            Event::Rows(batch) => {
                if let Some(table) = sql.results.last().filter(|r| r.open).map(|r| r.table.clone()) {
                    table.update(cx, |table, cx| {
                        // Sized once, by the first rows: a refresh takes back widths the user dragged.
                        if table.delegate_mut().append(batch) {
                            table.refresh(cx);
                        } else {
                            cx.notify();
                        }
                    });
                }
            }
            Event::ResultDone { statement, affected, took: time, cut } => {
                let ran = sql.running.iter().find(|(r, _)| *r == statement).map(|(_, s)| s.clone()).unwrap_or_default();
                sql.say(LogKind::Statement, one_line(&ran), None);
                if !only_reads(&ran) {
                    sql.counted = None;
                }
                // What a statement did is known by what it is, a row returned or not.
                if sql.manual && !ran.is_empty() && !only_reads(&ran) {
                    sql.uncommitted = true;
                }
                let open = sql.results.len().checked_sub(1).filter(|&ix| sql.results[ix].open && sql.results[ix].statement == statement);
                match open {
                    Some(ix) => {
                        let result = &mut sql.results[ix];
                        result.open = false;
                        let read = result.table.read(cx).delegate().len();
                        let page = result.origin.as_ref().and_then(|o| o.page).filter(|page| read >= *page);
                        let (cut, most) = (cut || page.is_some(), page.unwrap_or(MOST_ROWS));
                        result.cut = cut;
                        let partial = result.partial();
                        result.table.update(cx, |t, _| t.delegate_mut().set_cut(partial));
                        let rows = result.table.read(cx).delegate().len();
                        let said = if page.is_some() { format!("{rows} rows a page · {}", took(time)) } else if cut { format!("the first {rows} rows (at most {most}) · {}", took(time)) } else { format!("{} · {}", rows_said(rows as u64), took(time)) };
                        result.said = Some(said.clone().into());
                        sql.say(LogKind::Info, said, None);
                    }
                    None => {
                        sql.say(LogKind::Info, format!("{} affected · {}", rows_said(affected), took(time)), None);
                        if changes_schema(&ran)
                            && let (Some(session), Some(database)) = (&sql.session, sql.database.clone())
                        {
                            session.load_schema(database);
                        }
                        if let Some(database) = used_database(&ran) {
                            if let Some(id) = &sql.connection {
                                config::remember(&self.path, id, Some(&database));
                            }
                            *sql.schema.borrow_mut() = None;
                            if let Some(session) = &sql.session {
                                session.load_schema(database.clone());
                            }
                            sql.database = Some(database);
                        }
                    }
                }
            }
            Event::Failed { statement, message, at } => {
                let ran = sql.running.iter().find(|(r, _)| *r == statement).map(|(_, s)| s.clone()).unwrap_or_default();
                if let Some(result) = sql.results.last_mut() {
                    result.open = false;
                }
                if !ran.is_empty() {
                    sql.say(LogKind::Statement, one_line(&ran), None);
                }
                // A page, an order or a filter refused: said over the rows it was of, which stay.
                let looked = sql.next_origin.is_some() && sql.replace_results && matches!(sql.shown, Tab::Result(ix) if ix < sql.results.len());
                if looked {
                    sql.filter_error = Some(message.clone().into());
                }
                // Or the next statement's result would take this one's filter for its own.
                sql.next_origin = None;
                sql.replace_results = false;
                sql.applying = None;
                // A place in the statement is one in the file only while the text is as it ran.
                let as_ran = !statement.is_empty() && statement.end <= self.editor.read(cx).text().len() && self.editor.read(cx).text().slice(statement.clone()).to_string() == ran;
                let place = at.filter(|_| as_ran).map(|at| {
                    let rest = ran.get(at..).unwrap_or("");
                    let length = rest.find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')')).unwrap_or(rest.len()).max(1);
                    let start = statement.start + at.min(ran.len());
                    start..(start + length).min(statement.end).max(start)
                });
                if let Some(place) = place.clone().filter(|p| !p.is_empty()) {
                    let mark = vec![RangeDecoration::new(place).with_style(RangeDecorationStyle::Fill).with_color(crate::theme::signals(cx).bad.opacity(0.35))];
                    match &sql.error_mark {
                        Some(collection) => collection.set(mark, cx),
                        None => sql.error_mark = Some(self.editor.update(cx, |state, cx| state.create_range_decorations_collection(mark, cx))),
                    }
                }
                sql.say(LogKind::Failed, message, place.or((!statement.is_empty()).then_some(statement)));
                if !looked {
                    sql.shown = Tab::Output;
                }
                sql.outcome = Outcome::Failed;
            }
            Event::Idle { stopped } => {
                if let Some(ix) = sql.reread.take() {
                    let offset = sql.results.get(ix).and_then(|r| r.origin.as_ref()).map_or(0, |o| o.offset);
                    sql.status = Status::Ready;
                    sql.running.clear();
                    sql.keep_results = false;
                    self.read_window(ix, None, offset, window, cx);
                    return cx.notify();
                }
                sql.status = Status::Ready;
                sql.running.clear();
                sql.next_origin = None;
                sql.replace_results = false;
                if sql.outcome == Outcome::Running {
                    sql.outcome = if stopped { Outcome::None } else { Outcome::Done };
                }
                if stopped {
                    if let Some(result) = sql.results.last_mut().filter(|r| r.open) {
                        result.open = false;
                        let rows = result.table.read(cx).delegate().len();
                        result.said = Some(format!("stopped · {rows} rows read").into());
                    }
                    sql.say(LogKind::Info, "Stopped", None);
                }
            }
            Event::Note { text, failed } => {
                sql.say(if failed { LogKind::Failed } else { LogKind::Info }, text, None);
                if failed {
                    sql.reread = None;
                    sql.panel = true;
                    sql.shown = Tab::Output;
                }
            }
            Event::Counted { sql: asked, outcome } => match outcome {
                Ok(rows) => sql.counted = Some((asked, rows)),
                Err(why) => sql.say(LogKind::Failed, format!("Not counted: {why}"), None),
            },
            Event::Manual(manual) => sql.manual = manual,
            Event::Open(open) => sql.may_hold = open,
            Event::TransactionEnded => {
                sql.uncommitted = false;
                sql.counted = None;
            }
            Event::BatchDone { error } => {
                let applied_ix = sql.applying.take();
                let applied = applied_ix.and_then(|ix| sql.results.get(ix));
                match (error, applied) {
                    (None, Some(result)) => {
                        let count = result.table.read(cx).delegate().changes();
                        let added = result.table.read(cx).delegate().columns().len() > 0 && sql.applying_added;
                        result.table.update(cx, |t, cx| {
                            t.delegate_mut().keep_edits();
                            cx.notify();
                        });
                        if added {
                            sql.reread = applied_ix;
                        }
                        sql.counted = None;
                        if sql.manual {
                            sql.uncommitted = true;
                        }
                        let tail = if sql.manual { ": waiting for Commit" } else { "" };
                        sql.say(LogKind::Info, format!("Saved {count} change{}{tail}", if count == 1 { "" } else { "s" }), None);
                    }
                    (Some(error), _) => {
                        sql.say(LogKind::Failed, format!("Nothing was saved: {error}"), None);
                        sql.panel = true;
                        sql.shown = Tab::Output;
                    }
                    _ => {}
                }
            }
            Event::Schema(schema) => {
                if let Some(id) = &sql.connection {
                    crate::task::db_panel::schema_read(id, &schema, cx);
                }
                *sql.schema.borrow_mut() = Some(schema);
            }
        }
        cx.notify();
    }

    /// Reads what the chosen database holds, for the completions.
    pub(in crate::task) fn load_schema(&mut self, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        match (&sql.session, sql.database.clone()) {
            (Some(session), Some(database)) => session.load_schema(database),
            _ => sql.say(LogKind::Info, "Connect and choose a database to read its schema", None),
        }
        cx.notify();
    }

    /// Runs a statement that is not in the file: a table's data, a page of it.
    pub(in crate::task) fn run_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = &self.sql else { return };
        if sql.busy() {
            return;
        }
        let Some(connection) = sql.connection.clone().filter(|id| config::find(id).is_some()) else {
            return self.ask_for_connection(window, cx);
        };
        self.with_parameter_values(connection, vec![(0..0, text)], window, cx);
    }

    pub(super) fn toggle_manual(&mut self, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        if sql.status == Status::Running {
            return;
        }
        // `SET autocommit = 1` would commit what is open without anyone having said so.
        if sql.manual && sql.uncommitted {
            sql.say(LogKind::Failed, "Commit or roll back first", None);
            sql.panel = true;
            sql.shown = Tab::Output;
            return cx.notify();
        }
        let manual = !sql.manual;
        match &sql.session {
            Some(session) => session.set_manual(manual),
            None => sql.manual = manual,
        }
        cx.notify();
    }

    pub(super) fn end_transaction(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if commit && self.sql.as_ref().is_some_and(|s| s.uncommitted || s.may_hold) && self.production_asks((vec!["COMMIT".into()], None), |f, window, cx| f.end_transaction(true, window, cx), window, cx) {
            return;
        }
        let Some(sql) = &mut self.sql else { return };
        if sql.status == Status::Running {
            return;
        }
        // Nothing open any more once the server says so: a refused Commit leaves it open.
        if let Some(session) = &sql.session {
            if commit { session.commit() } else { session.rollback() }
        }
        cx.notify();
    }
}
