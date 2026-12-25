//! Scratch files and the history of what ran.

use super::*;

impl FileView {
    /// A new file for statements that belong to no project, kept with the app's data.
    /// A new file of no project, on this file's connection.
    pub(super) fn new_scratch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (task, connection, database) = (self.task.clone(), self.sql.as_ref().and_then(|s| s.connection.clone()), self.sql.as_ref().and_then(|s| s.database.clone()));
        let making = cx.background_spawn(async move { crate::db::scratch::create() });
        let opening = cx.spawn_in(window, async move |this: WeakEntity<FileView>, cx| {
            match making.await {
                Ok(path) => {
                    if let Some(connection) = &connection {
                        config::remember(&path, connection, database.as_deref());
                    }
                    // Not from inside this file's update: opening reads the file in view.
                    let _ = task.update_in(cx, |t, window, cx| t.open_file(path, 0, window, cx));
                }
                Err(e) => {
                    let _ = this.update(cx, |this, cx| this.scratch_failed(format!("No scratch file: {e}"), cx));
                }
            }
        });
        if let Some(sql) = &mut self.sql {
            sql._pick = opening;
        }
    }

    pub(super) fn scratch_failed(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(sql) = &mut self.sql {
            sql.say(LogKind::Failed, text, None);
            sql.panel = true;
            sql.shown = Tab::Output;
        }
        cx.notify();
    }

    pub(super) fn rename_scratch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::{Input, InputState};
        self.save_now(cx);
        let from = self.path.clone();
        let stem = from.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |i, cx| i.set_value(stem, window, cx));
        let (task, focused, said): (_, _, Rc<RefCell<Option<String>>>) = (self.task.clone(), input.clone(), Rc::default());
        let bad = crate::theme::signals(cx).bad;
        window.open_dialog(cx, move |dialog, _, _| {
            let go = {
                let (input, from, task, said) = (input.clone(), from.clone(), task.clone(), said.clone());
                Rc::new(move |window: &mut Window, cx: &mut App| {
                    let typed = input.read(cx).value().to_string();
                    let (job, task, said, from) = (from.clone(), task.clone(), said.clone(), from.clone());
                    let renaming = cx.background_spawn(async move { crate::db::scratch::rename(&job, &typed) });
                    window
                        .spawn(cx, async move |cx| {
                            let outcome = renaming.await;
                            let _ = cx.update(|window, cx| match outcome {
                                Ok(to) => {
                                    window.close_dialog(cx);
                                    config::file_moved(&from, &to);
                                    let _ = task.update(cx, |t, cx| t.renamed(from.clone(), to, window, cx));
                                }
                                Err(why) => {
                                    *said.borrow_mut() = Some(why);
                                    window.refresh();
                                }
                            });
                        })
                        .detach();
                })
            };
            let (field, said) = (input.clone(), said.clone());
            dialog
                .title("Rename scratch file")
                .w(px(440.))
                .on_ok({
                    let go = go.clone();
                    move |_, window, cx| {
                        go(window, cx);
                        false
                    }
                })
                .content(move |content, _, _| {
                    content.child(v_flex().gap_2().child(Input::new(&field)).when_some(said.borrow().clone(), |this, why| this.child(div().text_xs().text_color(bad).child(why))))
                })
                .footer(h_flex().justify_end().gap_2().child(Button::new("sql-scratch-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx))).child(
                    Button::new("sql-scratch-rename").primary().label("Rename").on_click({
                        let go = go.clone();
                        move |_, window, cx| go(window, cx)
                    }),
                ))
        });
        focused.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
    }

    /// Into the project, under a name chosen there; the tab goes with it.
    pub(super) fn scratch_to_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_now(cx);
        let from = self.path.clone();
        let suggested = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let picked = cx.prompt_for_new_path(&self.root, Some(&suggested));
        let task = self.task.clone();
        let moving = cx.spawn_in(window, async move |this: WeakEntity<FileView>, cx| {
            let Ok(Ok(Some(to))) = picked.await else { return };
            let (job_from, job_to) = (from.clone(), to.clone());
            let outcome = cx.background_spawn(async move { crate::db::scratch::move_out(&job_from, &job_to) }).await;
            match outcome {
                Ok(()) => {
                    config::file_moved(&from, &to);
                    let _ = task.update_in(cx, |t, window, cx| t.renamed(from, to, window, cx));
                }
                Err(why) => {
                    let _ = this.update(cx, |this, cx| this.scratch_failed(format!("Not moved: {why}"), cx));
                }
            }
        });
        if let Some(sql) = &mut self.sql {
            sql._pick = moving;
        }
    }

    pub(super) fn delete_scratch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let holds = self.sql_holds(cx);
        let task = self.task.clone();
        let description = if holds { "Its uncommitted transaction or cell changes not saved are lost too." } else { "It goes to the system's trash, where there is one." };
        crate::dialogs::confirm(window, cx, task, crate::dialogs::Ask::new(format!("Delete {name}?"), "Delete", crate::dialogs::Danger::GoneForGood).told(description), move |t, window, cx| {
            if let Some(ix) = t.text_tab(&path, cx) {
                t.remove_tab(ix, window, cx);
            }
            let gone = path.clone();
            cx.background_spawn(async move {
                if let Err(e) = crate::db::scratch::delete(&gone) {
                    eprintln!("scratch: {e}");
                }
            })
            .detach();
        });
    }

    /// New, the latest ones to open, and what can be done with this one.
    pub(super) fn scratch_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (this, task, path) = (cx.weak_entity(), self.task.clone(), self.path.clone());
        let here = crate::db::scratch::is_scratch(&self.path);
        Button::new("sql-console").xsmall().ghost().label("Scratch ▾").tooltip("SQL files of no project, kept by the app").dropdown_menu(move |mut menu, _, _| {
            let new = this.clone();
            menu = menu.item(PopupMenuItem::new("New scratch file").on_click(move |_, window, cx| {
                let _ = new.update(cx, |f, cx| f.new_scratch(window, cx));
            }));
            let files = crate::db::scratch::list();
            if !files.is_empty() {
                menu = menu.separator().label("Open");
            }
            let now = crate::state::now();
            for file in files.into_iter().filter(|f| f.size > 0 || f.path == path).take(SCRATCH_LISTED) {
                let connection = config::recall(&file.path).and_then(|c| config::find(&c.connection)).map_or_else(|| "no connection".to_string(), |c| c.name);
                let label = format!("{} · {connection} · {}", file.name.trim_end_matches(".sql"), crate::local_time::day(file.used, now));
                let (task, target, current) = (task.clone(), file.path.clone(), file.path == path);
                menu = menu.item(PopupMenuItem::new(label).checked(current).on_click(move |_, window, cx| {
                    let target = target.clone();
                    let _ = task.update(cx, |t, cx| t.open_file(target, 0, window, cx));
                }));
            }
            if here {
                let (rename, keep, delete) = (this.clone(), this.clone(), this.clone());
                menu = menu
                    .separator()
                    .item(PopupMenuItem::new("Rename…").on_click(move |_, window, cx| {
                        let _ = rename.update(cx, |f, cx| f.rename_scratch(window, cx));
                    }))
                    .item(PopupMenuItem::new("Save to Project…").on_click(move |_, window, cx| {
                        let _ = keep.update(cx, |f, cx| f.scratch_to_project(window, cx));
                    }))
                    .item(PopupMenuItem::new("Delete…").on_click(move |_, window, cx| {
                        let _ = delete.update(cx, |f, cx| f.delete_scratch(window, cx));
                    }));
            }
            menu
        })
    }

    pub(super) fn show_history(&mut self, cx: &mut Context<Self>) {
        let Some(sql) = &mut self.sql else { return };
        sql.shown = Tab::History;
        let reading = cx.spawn(async move |this: WeakEntity<FileView>, cx| {
            let entries = cx.background_spawn(async { crate::db::history::list() }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(sql) = &mut this.sql {
                    sql.history = Rc::new(entries);
                }
                cx.notify();
            });
        });
        sql._export = reading;
        cx.notify();
    }

    pub(super) fn insert_at_cursor(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |state, cx| {
            state.focus(window, cx);
            state.replace(text, window, cx);
        });
    }

    pub(super) fn render_sql_history(&self, sql: &SqlFile, cx: &mut Context<Self>) -> AnyElement {
        let entries = sql.history.clone();
        let this = cx.weak_entity();
        let count = entries.len();
        if count == 0 {
            return div().p_3().text_xs().text_color(cx.theme().muted_foreground).child("Nothing has run yet").into_any_element();
        }
        let connection = sql.connection.clone();
        let header = h_flex()
            .flex_none()
            .gap_2()
            .px_2()
            .py_1()
            .items_center()
            .text_xs()
            .child(div().flex_1().text_color(cx.theme().muted_foreground).child(format!("{count} statements, the latest 1000 at most. Statements that set a password are not kept.")))
            .child(Button::new("sql-history-clear").xsmall().ghost().label("Clear ▾").dropdown_menu({
                let this = this.clone();
                move |mut menu, _, _| {
                    if let Some(id) = connection.clone() {
                        let name = config::find(&id).map_or_else(|| "this connection".to_string(), |c| c.name);
                        let (one, id) = (this.clone(), id.clone());
                        menu = menu.item(PopupMenuItem::new(format!("Clear for {name}")).on_click(move |_, _, cx| {
                            crate::db::history::clear(Some(id.clone()));
                            let _ = one.update(cx, |f, cx| f.history_changed(Some(id.clone()), cx));
                        }));
                    }
                    let all = this.clone();
                    menu.item(PopupMenuItem::new("Clear all").on_click(move |_, _, cx| {
                        crate::db::history::clear(None);
                        let _ = all.update(cx, |f, cx| f.history_changed(None, cx));
                    }))
                }
            }));
        let list = uniform_list("sql-history-list", count, move |range, _, cx| {
            let muted = cx.theme().muted_foreground;
            let now = crate::state::now();
            range
                .map(|ix| {
                    let entry = &entries[ix];
                    let name = config::find(&entry.connection).map_or_else(|| "removed".to_string(), |c| c.name);
                    let (put, run, forget) = (this.clone(), this.clone(), this.clone());
                    let (to_put, to_run, to_forget) = (entry.sql.clone(), entry.sql.clone(), entry.clone());
                    h_flex()
                        .id(("sql-history", ix))
                        .h(px(24.))
                        .px_2()
                        .gap_3()
                        .items_center()
                        .text_xs()
                        .child(div().w(px(150.)).flex_none().text_color(muted).child(crate::local_time::day_and_hour(entry.at, now)))
                        .child(div().w(px(120.)).flex_none().truncate().text_color(muted).child(name))
                        .child(div().flex_1().min_w_0().truncate().font_family(cx.theme().mono_font_family.clone()).child(one_line(&entry.sql)))
                        .child(Button::new(("sql-history-put", ix)).xsmall().ghost().label("Insert").on_click(move |_, window, cx| {
                            let _ = put.update(cx, |f, cx| f.insert_at_cursor(&to_put, window, cx));
                        }))
                        .child(Button::new(("sql-history-run", ix)).xsmall().ghost().label("Run").on_click(move |_, window, cx| {
                            let _ = run.update(cx, |f, cx| f.run_text(to_run.clone(), window, cx));
                        }))
                        .child(Button::new(("sql-history-forget", ix)).xsmall().ghost().label("×").tooltip("Forget this statement").on_click(move |_, _, cx| {
                            crate::db::history::remove(to_forget.clone());
                            let gone = to_forget.clone();
                            let _ = forget.update(cx, |f, cx| {
                                if let Some(sql) = &mut f.sql {
                                    sql.history = Rc::new(sql.history.iter().filter(|e| **e != gone).cloned().collect());
                                }
                                cx.notify();
                            });
                        }))
                })
                .collect::<Vec<_>>()
        })
        .flex_1()
        .min_h_0();
        v_flex().size_full().child(header).child(list).into_any_element()
    }

    pub(super) fn history_changed(&mut self, connection: Option<String>, cx: &mut Context<Self>) {
        if let Some(sql) = &mut self.sql {
            sql.history = Rc::new(match connection {
                Some(id) => sql.history.iter().filter(|e| e.connection != id).cloned().collect(),
                None => Vec::new(),
            });
        }
        cx.notify();
    }
}
