//! A Redis key's own tab, opened from the Database panel: its type, time to
//! live and size over its value, a string's to edit in place, the entries of
//! a hash, a list or a set each in a dialog. A change goes to the server at
//! once, on production after the question any statement has there, and only
//! while the server still holds what is shown (`db::redis_keys::change`).

use std::time::Instant;

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{PopupMenuItem};

use super::sql_guard::{Write, production_gate, toggle_lock};
use super::*;
use crate::db::{
    browse, config, guard,
    redis_keys::{self, After, Change, Entry, Held, PAGE, Told},
};
use crate::dialogs::{Ask, Danger, confirm};

#[derive(Default)]
enum Shown {
    /// Opened again with the app: read when asked for.
    #[default]
    NotRead,
    /// As it was at that moment.
    Read(Told, Instant),
    Gone,
}

pub(super) struct KeyView {
    task: WeakEntity<TaskView>,
    connection: Option<String>,
    database: String,
    /// As shown (`redis_keys::shown`).
    name: String,
    shown: Shown,
    /// A read or a change is under way.
    busy: bool,
    /// Why the last of them failed.
    said: Option<SharedString>,
    /// A string's value; none where it cannot be changed here.
    editor: Option<Entity<TextareaState>>,
    /// Counts what is typed in it: edits made while a save was under way are not taken for saved.
    typed: u64,
    dirty: bool,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    _work: Task<()>,
}

/// What an entry's parts are called: where it is, and what is there.
fn parts(kind: &str) -> (&'static str, Option<&'static str>) {
    match kind {
        "hash" => ("Field", Some("Value")),
        "set" => ("Member", None),
        "zset" => ("Member", Some("Score")),
        "stream" => ("Entry", Some("Fields")),
        _ => ("#", Some("Value")),
    }
}

fn plural(kind: &str, n: u64) -> String {
    let one = match kind {
        "hash" => "field",
        "list" => "item",
        "stream" => "entry",
        _ => "member",
    };
    match n {
        1 => format!("1 {one}"),
        n if one == "entry" => format!("{} entries", db_panel::grouped(n)),
        n => format!("{} {one}s", db_panel::grouped(n)),
    }
}

impl KeyView {
    pub(super) fn new(task: WeakEntity<TaskView>, connection: Option<String>, database: Option<String>, name: String) -> Self {
        KeyView {
            task,
            connection,
            database: database.unwrap_or_else(|| "0".into()),
            name,
            shown: Shown::default(),
            busy: false,
            said: None,
            editor: None,
            typed: 0,
            dirty: false,
            selected: None,
            scroll: Default::default(),
            _work: Task::ready(()),
        }
    }

    /// What closing it would lose.
    pub(super) fn holds(&self) -> bool {
        self.dirty
    }

    pub(super) fn set_place(&mut self, id: &str, database: &str) {
        (self.connection, self.database) = (Some(id.to_string()), database.to_string());
    }

    fn told(&self) -> Option<&Told> {
        if let Shown::Read(told, _) = &self.shown { Some(told) } else { None }
    }

    fn entries(&self) -> &[Entry] {
        match self.told().map(|t| &t.held) {
            Some(Held::Entries { entries, .. }) => entries,
            _ => &[],
        }
    }

    /// The key read again, unless that would lose what was typed.
    pub(super) fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.dirty {
            self.say("Save or revert the value first: reading again would lose what you typed", cx);
            return;
        }
        self.said = None;
        self.load(window, cx);
    }

    fn say(&mut self, what: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.said = Some(what.into());
        cx.notify();
    }

    /// Runs `work` on a thread with the connection and its password; `then` takes what came of it.
    fn work<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&config::Connection, Option<String>, &str, &[u8]) -> Result<T, String> + Send + 'static,
        then: impl FnOnce(&mut Self, Result<T, String>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(connection) = self.connection.as_deref().and_then(config::find) else {
            return self.say("The connection of this key is gone: open the key from the Database panel again", cx);
        };
        let (database, key) = (self.database.clone(), redis_keys::raw(&self.name));
        let password = crate::db::password::read_for(&connection, cx);
        self.busy = true;
        self._work = cx.spawn_in(window, async move |this, cx| {
            let done = match password.await {
                Ok(password) => cx.background_spawn(crate::procs::on_thread(move || work(&connection, password, &database, &key))).await,
                Err(e) => Err(crate::db::password::told(&e)),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                then(this, done, window, cx);
                cx.notify();
            });
        });
        cx.notify();
    }

    /// As many entries as were read before, or the first page.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let most = self.entries().len().max(PAGE);
        self.work(move |connection, password, database, key| browse::key(connection, password, database, key, most), |this, read, window, cx| this.loaded(read, window, cx), window, cx);
    }

    fn loaded(&mut self, read: Result<Option<Told>, String>, window: &mut Window, cx: &mut Context<Self>) {
        match read {
            Ok(Some(told)) => {
                self.show_text(&told, window, cx);
                let entries = if let Held::Entries { entries, .. } = &told.held { entries.len() } else { 0 };
                self.selected = self.selected.filter(|at| *at < entries);
                self.shown = Shown::Read(told, Instant::now());
            }
            Ok(None) => {
                (self.shown, self.editor, self.dirty) = (Shown::Gone, None, false);
                if let Some(id) = &self.connection {
                    db_panel::key_gone(id, &self.database, &self.name, cx);
                }
            }
            Err(why) => self.said = Some(why.into()),
        }
    }

    /// The editor over a string, where all of it is there and is text: else it is only shown.
    fn show_text(&mut self, told: &Told, window: &mut Window, cx: &mut Context<Self>) {
        let text = match &told.held {
            Held::Text { bytes, cut: false } => std::str::from_utf8(bytes).ok(),
            _ => None,
        };
        let Some(text) = text else {
            (self.editor, self.dirty) = (None, false);
            return;
        };
        // Typed on while it was saved: that stays, over the value as it now is.
        if self.dirty {
            return;
        }
        let editor = match self.editor.clone() {
            Some(editor) => editor,
            None => {
                let editor = cx.new(|cx| TextareaState::new(window, cx));
                cx.subscribe(&editor, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.typed += 1;
                        this.dirty = true;
                        cx.notify();
                    }
                })
                .detach();
                editor
            }
        };
        if editor.read(cx).value().as_ref() != text {
            editor.update(cx, |e, cx| e.set_value(text.to_string(), window, cx));
        }
        // One the editor holds in another way (its line ends) would be changed by a save nobody asked that of.
        self.editor = (editor.read(cx).value().as_ref() == text).then_some(editor);
    }

    fn more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Told { kind, held: Held::Entries { next: Some(after), .. }, .. }) = self.told() else { return };
        if self.busy {
            return;
        }
        let (kind, after): (String, After) = (kind.clone(), after.clone());
        self.said = None;
        let read = move |connection: &config::Connection, password: Option<String>, database: &str, key: &[u8]| browse::key_page(connection, password, database, key, &kind, after);
        self.work(
            read,
            |this, read, _, _| match read {
                Ok((more, after)) => {
                    if let Shown::Read(Told { held: Held::Entries { entries, next }, .. }, _) = &mut this.shown {
                        redis_keys::add(entries, more);
                        *next = after;
                    }
                }
                Err(why) => this.said = Some(why.into()),
            },
            window,
            cx,
        );
    }

    /// Makes the change: on locked production once that is said, and what deletes always after a question.
    fn change(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.as_deref().and_then(config::find) else {
            return self.say("The connection of this key is gone: open the key from the Database panel again", cx);
        };
        let deletes = match &change {
            Change::Delete => Some(format!("Delete {}?", self.name)),
            Change::Remove { kind, was } => Some(format!("Remove {} from {}?", if kind == "list" { format!("item {}", redis_keys::text(&was.at)) } else { ideae_core::text::ellipsized(&redis_keys::text(&was.at), 60).to_string() }, self.name)),
            _ => None,
        };
        if connection.production && !guard::is_open(&connection.id) {
            let write = Write { statements: change.statements(&redis_keys::raw(&self.name)), ..Write::to(&connection.id) };
            let this = cx.weak_entity();
            let then = move |window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.make(change.clone(), window, cx));
            };
            return production_gate(write, Rc::new(then), window, cx);
        }
        match deletes {
            Some(title) => {
                let ask = Ask::new(title, "Delete", Danger::GoneForGood).told(format!("On {}, at once.", connection.name));
                let this = cx.weak_entity();
                confirm(window, cx, this, ask, move |this, window, cx| this.make(change.clone(), window, cx));
            }
            None => self.make(change, window, cx),
        }
    }

    fn make(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return self.say("Not changed: the key is being read. Try again", cx);
        }
        let (typed, saves) = (self.typed, matches!(change, Change::Text { .. }));
        self.said = None;
        self.work(
            move |connection, password, database, key| browse::change_key(connection, password, database, key, &change),
            move |this, done, window, cx| match done {
                Ok(()) => {
                    if saves && this.typed == typed {
                        this.dirty = false;
                    }
                    this.load(window, cx);
                }
                Err(why) => this.said = Some(why.into()),
            },
            window,
            cx,
        );
    }

    /// The string as typed to the server.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(editor), Some(Told { held: Held::Text { bytes, .. }, .. })) = (&self.editor, self.told()) else { return };
        if self.dirty && !self.busy {
            let change = Change::Text { was: bytes.clone(), now: editor.read(cx).value().as_bytes().to_vec() };
            self.change(change, window, cx);
        }
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dirty = false;
        if let Shown::Read(told, _) = &self.shown {
            let told = told.clone();
            self.show_text(&told, window, cx);
        }
        cx.notify();
    }

    /// An entry changed or, with none, added.
    fn entry_dialog(&mut self, was: Option<Entry>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.told().map(|t| t.kind.clone()).filter(|kind| kind != "stream") else { return };
        let (at_name, value_name) = parts(&kind);
        // An item's place is the list's to give.
        let at_name = (kind != "list").then_some(at_name);
        let long = matches!(kind.as_str(), "hash" | "list");
        let given = |bytes: Option<&Vec<u8>>| bytes.map(|b| redis_keys::text(b).into_owned()).unwrap_or_default();
        let at = cx.new(|cx| InputState::new(window, cx));
        at.update(cx, |i, cx| i.set_value(given(was.as_ref().map(|w| &w.at)), window, cx));
        let short = cx.new(|cx| InputState::new(window, cx));
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 16));
        let value = given(was.as_ref().map(|w| &w.value));
        if long {
            text.update(cx, |i, cx| i.set_value(value, window, cx));
        } else {
            short.update(cx, |i, cx| i.set_value(value, window, cx));
        }
        let typed_value = move |cx: &App, short: &Entity<InputState>, text: &Entity<TextareaState>| if long { text.read(cx).value() } else { short.read(cx).value() };
        // As the fields hold them: what is left as it is stays the server's bytes, whatever they are.
        let opened = (at.read(cx).value(), typed_value(cx, &short, &text));
        let first = if at_name.is_some() && was.is_none() { at.read(cx).focus_handle(cx) } else if long { text.read(cx).focus_handle(cx) } else if value_name.is_some() { short.read(cx).focus_handle(cx) } else { at.read(cx).focus_handle(cx) };
        let (this, said) = (cx.weak_entity(), Rc::new(std::cell::RefCell::new(None::<&'static str>)));
        let title = if was.is_some() { format!("Change in {}", self.name) } else { format!("Add to {}", self.name) };
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let save = {
                let (this, kind, was, opened, at, short, text, said) = (this.clone(), kind.clone(), was.clone(), opened.clone(), at.clone(), short.clone(), text.clone(), said.clone());
                Rc::new(move |window: &mut Window, cx: &mut App| {
                    let (typed_at, typed) = (at.read(cx).value(), typed_value(cx, &short, &text));
                    let bytes = |typed: &SharedString, opened: &SharedString, was: Option<&Vec<u8>>| match was {
                        Some(was) if typed == opened => Some(was.clone()),
                        was => redis_keys::typed(typed, was.map(Vec::as_slice)),
                    };
                    let (Some(at), Some(value)) = (bytes(&typed_at, &opened.0, was.as_ref().map(|w| &w.at)), bytes(&typed, &opened.1, was.as_ref().map(|w| &w.value))) else {
                        *said.borrow_mut() = Some("These bytes are no text: they stay in quotes, as \"\\xac\\xed\"");
                        return window.refresh();
                    };
                    let mut now = Entry { at, value };
                    if kind == "zset" {
                        now.value = now.value.trim_ascii().to_vec();
                        if std::str::from_utf8(&now.value).ok().and_then(|t| t.parse::<f64>().ok()).is_none_or(f64::is_nan) {
                            *said.borrow_mut() = Some("The score is a number");
                            return window.refresh();
                        }
                    }
                    window.close_dialog(cx);
                    if was.as_ref() != Some(&now) {
                        let change = Change::Put { kind: kind.clone(), was: was.clone(), now };
                        let _ = this.update(cx, |this, cx| this.change(change, window, cx));
                    }
                })
            };
            let (enter, click) = (save.clone(), save);
            let label = move |text: &'static str| div().w(px(64.)).flex_none().text_sm().text_color(muted).child(text);
            let (at, short, text, said) = (at.clone(), short.clone(), text.clone(), *said.borrow());
            dialog
                .title(ideae_core::text::ellipsized(&title, 80).to_string())
                .w(px(560.))
                .overlay_closable(false)
                .on_ok(move |_, window, cx| {
                    enter(window, cx);
                    false
                })
                .content(move |content, _, cx| {
                    content.child(
                        v_flex()
                            .gap_2()
                            .children(at_name.map(|name| h_flex().gap_2().items_center().child(label(name)).child(div().flex_1().child(Input::new(&at)))))
                            .children(value_name.map(|name| {
                                let field = if long { Textarea::new(&text).into_any_element() } else { Input::new(&short).into_any_element() };
                                h_flex().gap_2().items_start().child(label(name)).child(div().flex_1().min_w_0().child(field))
                            }))
                            .children(said.map(|said| div().text_xs().text_color(crate::theme::signals(cx).bad).child(said))),
                    )
                })
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("key-entry-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("key-entry-save").primary().label("Save").on_click(move |_, window, cx| click(window, cx))),
                )
        });
        first.focus(window, cx);
    }

    fn ttl_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ttl) = self.told().map(|t| t.ttl) else { return };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Empty: until it is deleted"));
        if let Some(ms) = ttl {
            input.update(cx, |i, cx| i.set_value(ms.div_ceil(1000).to_string(), window, cx));
        }
        input.read(cx).focus_handle(cx).focus(window, cx);
        let (this, said, name) = (cx.weak_entity(), Rc::new(std::cell::RefCell::new(None::<String>)), self.name.clone());
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let save = {
                let (this, input, said) = (this.clone(), input.clone(), said.clone());
                Rc::new(move |window: &mut Window, cx: &mut App| match redis_keys::seconds(&input.read(cx).value()) {
                    Ok(seconds) => {
                        window.close_dialog(cx);
                        if seconds.is_some() || ttl.is_some() {
                            let _ = this.update(cx, |this, cx| this.change(Change::Expire(seconds), window, cx));
                        }
                    }
                    Err(why) => {
                        *said.borrow_mut() = Some(why);
                        window.refresh();
                    }
                })
            };
            let (enter, click, input, said) = (save.clone(), save, input.clone(), said.borrow().clone());
            dialog
                .title(format!("How long {} lives", ideae_core::text::ellipsized(&name, 60)))
                .w(px(420.))
                .on_ok(move |_, window, cx| {
                    enter(window, cx);
                    false
                })
                .content(move |content, _, cx| {
                    content.child(
                        v_flex()
                            .gap_2()
                            .child(Input::new(&input))
                            .child(div().text_xs().text_color(muted).child("From now: seconds, or 15m, 2h, 7d. Then the server deletes it."))
                            .children(said.clone().map(|said| div().text_xs().text_color(crate::theme::signals(cx).bad).child(said))),
                    )
                })
                .footer(h_flex().justify_end().child(Button::new("key-ttl-save").primary().label("Set").on_click(move |_, window, cx| click(window, cx))))
        });
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let connection = self.connection.as_deref().and_then(config::find);
        let place = format!("{} · {}", connection.as_ref().map_or("Removed connection", |c| c.name.as_str()), self.database);
        let hue = connection.as_ref().and_then(|c| config::hue(c.color));
        let read = if let Shown::Read(told, at) = &self.shown { Some((told, at.elapsed())) } else { None };
        let there = read.is_some();
        let adds = read.is_some_and(|(told, _)| matches!(told.held, Held::Entries { .. }) && told.kind != "stream");
        h_flex()
            .id("key-bar")
            .test_support()
            .flex_none()
            .when_some(hue, |bar, hue| bar.bg(hue.opacity(0.16)).border_l_2().border_color(hue))
            .gap_1()
            .px_2()
            .py(px(2.))
            .items_center()
            .text_xs()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("key-refresh")
                    .xsmall()
                    .ghost()
                    .label(if matches!(self.shown, Shown::NotRead) { "▶ Read" } else { "⟳ Refresh" })
                    .disabled(self.busy)
                    .tooltip(format!("Reads the key again ({})", crate::keymap::label("sql_run")))
                    .on_click(cx.listener(|this, _, window, cx| this.read(window, cx))),
            )
            .children(connection.as_ref().filter(|c| c.production).map(|c| {
                let (id, until) = (c.id.clone(), guard::unlocked_until(&c.id));
                Button::new("key-production")
                    .xsmall()
                    .ghost()
                    .label(until.map_or_else(|| "PRODUCTION · read-only".to_string(), |until| format!("PRODUCTION · writable {until}")))
                    .text_color(crate::theme::signals(cx).bad)
                    .on_click(move |_, window, cx| toggle_lock(&id, window, cx))
            }))
            .child(div().min_w_0().truncate().text_color(muted).child(place))
            .when_some(read, |bar, (told, since)| {
                let ttl = told.ttl.map(|ms| ms.saturating_sub(since.as_millis() as u64));
                let length = if told.kind == "string" { human_size(told.length) } else { plural(&told.kind, told.length) };
                bar.child(div().id("key-kind").test_support().flex_none().px_1().font_semibold().child(told.kind.clone()))
                    .child(
                        Button::new("key-ttl")
                            .xsmall()
                            .ghost()
                            .label(match ttl {
                                Some(0) => "expired".to_string(),
                                Some(ms) => format!("expires in {}", redis_keys::lasts(ms)),
                                None => "does not expire".into(),
                            })
                            .tooltip("How long it lives: click to change")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.ttl_dialog(window, cx))),
                    )
                    .when(told.held != Held::Other, |bar| bar.child(div().flex_none().text_color(muted).child(length)))
                    .children(told.size.map(|size| div().flex_none().text_color(muted).child(format!("· {} in memory", human_size(size)))))
            })
            .child(div().flex_1())
            .when(self.busy, |bar| bar.child(div().flex_none().text_color(muted).child("working…")))
            .when(self.dirty, |bar| {
                bar.child(Button::new("key-revert").xsmall().ghost().label("Revert").disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.revert(window, cx))))
                    .child(Button::new("key-save").xsmall().primary().label("Save").disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.save(window, cx))))
            })
            .when(adds, |bar| bar.child(Button::new("key-add").xsmall().ghost().label("+ Add").disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.entry_dialog(None, window, cx)))))
            .when(there, |bar| {
                bar.child(Button::new("key-console").xsmall().ghost().label("Open in a console").on_click(cx.listener(|this, _, window, cx| {
                    let (Some(id), Some(kind)) = (this.connection.clone(), this.told().map(|t| t.kind.clone())) else { return };
                    let text = super::sql_schema::whole_table(config::Driver::Redis, &this.name, &kind);
                    let _ = this.task.update(cx, |t, cx| t.db_console(id, Some(this.database.clone()), Some(text), window, cx));
                })))
                .child(Button::new("key-delete").xsmall().ghost().label("Delete…").disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.change(Change::Delete, window, cx))))
            })
            .into_any_element()
    }

    fn render_entries(&self, kind: &str, more: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border, mono) = (theme.muted_foreground, theme.border, theme.mono_font_family.clone());
        let (at_name, value_name) = parts(kind);
        let (narrow, changes) = (matches!(kind, "list" | "stream"), kind != "stream");
        let first = move |cell: Div| if value_name.is_none() { cell.flex_1() } else if narrow { cell.flex_none().w(px(170.)) } else { cell.flex_none().w(relative(0.35)) };
        let head = h_flex()
            .flex_none()
            .px_2()
            .py_1()
            .gap_2()
            .text_xs()
            .text_color(muted)
            .border_b_1()
            .border_color(border)
            .child(first(div()).child(at_name))
            .children(value_name.map(|name| div().flex_1().child(name)));
        let view = cx.entity();
        let rows = uniform_list("key-entries", self.entries().len(), move |range, _, cx| {
            let this = view.read(cx);
            let (hover, chosen) = (cx.theme().accent, this.selected);
            range
                .filter_map(|ix| this.entries().get(ix).map(|entry| (ix, entry)))
                .map(|(ix, entry)| {
                    // One line of it: the whole in its dialog.
                    let short = |bytes: &[u8]| ideae_core::text::ellipsized(redis_keys::beginning(bytes, 2000).lines().next().unwrap_or_default(), 500).to_string();
                    let (select, menu_view) = (view.clone(), view.clone());
                    h_flex()
                        .id(("key-entry", ix))
                        .test_support()
                        .h(px(24.))
                        .w_full()
                        .px_2()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|row| row.bg(hover))
                        .when(chosen == Some(ix), |row| row.bg(hover))
                        .on_click(move |e, window, cx| {
                            select.update(cx, |this, cx| {
                                this.selected = Some(ix);
                                if e.click_count() == 2 {
                                    let entry = this.entries().get(ix).cloned();
                                    this.entry_dialog(entry, window, cx);
                                }
                                cx.notify();
                            });
                        })
                        .child(first(div()).truncate().child(short(&entry.at)))
                        .when(value_name.is_some(), |row| row.child(div().flex_1().min_w_0().truncate().child(short(&entry.value))))
                        .context_menu(move |menu, _, cx| {
                            let this = menu_view.read(cx);
                            let (Some(entry), Some(kind)) = (this.entries().get(ix).cloned(), this.told().map(|t| t.kind.clone())) else { return menu };
                            let (edit, remove, was) = (menu_view.clone(), menu_view.clone(), entry.clone());
                            menu.when(changes, |menu| {
                                menu.item(PopupMenuItem::new("Change…").on_click(move |_, window, cx| edit.update(cx, |this, cx| this.entry_dialog(Some(was.clone()), window, cx))))
                            })
                            .item(crate::copying::item(if kind == "list" { "Copy place".into() } else { format!("Copy {}", at_name.to_lowercase()) }, redis_keys::text(&entry.at).into_owned()))
                            .when_some(value_name, |menu, name| menu.item(crate::copying::item(format!("Copy {}", name.to_lowercase()), redis_keys::text(&entry.value).into_owned())))
                            .separator()
                            .item(PopupMenuItem::new("Remove…").on_click(move |_, window, cx| {
                                remove.update(cx, |this, cx| this.change(Change::Remove { kind: kind.clone(), was: entry.clone() }, window, cx));
                            }))
                        })
                })
                .collect()
        });
        v_flex()
            .size_full()
            .child(head)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .text_sm()
                    .font_family(mono)
                    .child(rows.size_full().track_scroll(&self.scroll))
                    .child(gpui_kit::component::scroll::Scrollbar::vertical(&self.scroll)),
            )
            .when(more, |list| {
                let read = db_panel::grouped(self.entries().len() as u64);
                let of = self.told().map(|t| plural(&t.kind, t.length)).unwrap_or_default();
                list.child(
                    h_flex()
                        .flex_none()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .border_t_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .child(Button::new("key-more").xsmall().outline().label("More").disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.more(window, cx))))
                        .child(format!("{read} of {of} read")),
                )
            })
            .into_any_element()
    }

    fn render_held(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let middle = |text: &'static str| v_flex().size_full().items_center().justify_center().gap_2().text_sm().text_color(muted).child(text);
        match &self.shown {
            Shown::NotRead if self.busy => middle("Reading…").into_any_element(),
            Shown::NotRead if self.said.is_some() => div().into_any_element(),
            Shown::NotRead => middle("Not read yet: opened again with the app, a key waits until it is asked for.")
                .child(Button::new("key-read").small().outline().label("Read").on_click(cx.listener(|this, _, window, cx| this.read(window, cx))))
                .into_any_element(),
            Shown::Gone => middle("There is no such key: it was deleted, or its time was up.").id("key-gone").test_support().into_any_element(),
            Shown::Read(told, _) => match &told.held {
                Held::Other => middle("A value of this type is read by its module's own commands: open a console.").into_any_element(),
                Held::Entries { next, .. } => self.render_entries(&told.kind, next.is_some(), cx),
                Held::Text { bytes, cut } => match &self.editor {
                    Some(editor) => div().id("key-text").test_support().size_full().p_2().font_family(cx.theme().mono_font_family.clone()).child(Textarea::new(editor).h_full()).into_any_element(),
                    None => {
                        let why = if *cut { format!("The first {} of it. Change it in a console.", human_size(bytes.len() as u64)) } else { "Not plain text: shown as redis-cli writes it. Change it in a console.".into() };
                        v_flex()
                            .size_full()
                            .child(div().flex_none().px_2().py_1().text_xs().text_color(muted).child(why))
                            .child(
                                div()
                                    .id("key-bytes")
                                    .test_support()
                                    .flex_1()
                                    .min_h_0()
                                    .p_2()
                                    .overflow_y_scroll()
                                    .text_sm()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .child(crate::copying::text("key-bytes-text", ideae_core::text::ellipsized(&redis_keys::text(bytes), MOST_DRAWN).to_string())),
                            )
                            .into_any_element()
                    }
                },
            },
        }
    }
}

/// Characters of a value that cannot be edited which are drawn.
const MOST_DRAWN: usize = 20_000;

impl Render for KeyView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = self.render_bar(cx);
        let held = self.render_held(cx);
        v_flex()
            .size_full()
            .on_action(cx.listener(|this, _: &super::file::SaveFile, window, cx| this.save(window, cx)))
            .child(bar)
            .children(self.said.clone().map(|said| div().id("key-said").test_support().flex_none().px_2().py_1().child(crate::copying::message("key-said-text", said, crate::theme::signals(cx).bad, cx))))
            .child(div().flex_1().min_h_0().child(held))
    }
}

#[cfg(all(test, unix))]
impl KeyView {
    /// Its type and value as read: a string's text, else its entries.
    pub(super) fn test_told(&self) -> Option<(String, Vec<String>)> {
        let told = self.told()?;
        let held = match &told.held {
            Held::Text { bytes, .. } => vec![redis_keys::text(bytes).into_owned()],
            Held::Entries { entries, .. } => entries.iter().map(|e| format!("{}={}", redis_keys::text(&e.at), redis_keys::text(&e.value))).collect(),
            Held::Other => Vec::new(),
        };
        (!self.busy).then_some((told.kind.clone(), held))
    }

    pub(super) fn test_ttl(&self) -> Option<u64> {
        self.told()?.ttl
    }

    pub(super) fn test_said(&self) -> Option<String> {
        self.said.as_ref().map(|s| s.to_string())
    }

    /// The keyboard in the value, all of it selected: what is typed next takes its place.
    pub(super) fn test_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.clone() {
            editor.update(cx, |e, cx| {
                e.focus(window, cx);
                e.select_all(window, cx);
            });
        }
    }
}
