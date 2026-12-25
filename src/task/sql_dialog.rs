//! A connection's form: the database, and the bastion it is reached through.

use std::cell::RefCell;

use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::PopupMenuItem;

use super::*;
use crate::db::config::{self, Bastion, Connection, Driver, SshHop, Tls, TlsMode};
use crate::db::{mask, seen::{self, Seen}};

pub type Saved = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// The masked columns as typed, none where that is a server's own list: kept so, it follows the connection's kind.
fn own_columns(typed: &str) -> Option<Vec<String>> {
    let own = mask::parse_columns(typed);
    Driver::ALL.iter().all(|driver| own != mask::columns_of(*driver, None)).then_some(own)
}

/// Where a connection's password is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// Kept here, in the system's keyring.
    Keychain,
    OnePassword,
    KeePass,
}

impl Source {
    const ALL: [Source; 3] = [Source::Keychain, Source::OnePassword, Source::KeePass];

    /// A connection's, by its reference: none is the keyring.
    fn of(reference: Option<&str>) -> Source {
        match reference.and_then(crate::db::secret_ref::Store::of) {
            Some(crate::db::secret_ref::Store::OnePassword) => Source::OnePassword,
            Some(crate::db::secret_ref::Store::KeePass) => Source::KeePass,
            None => Source::Keychain,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Source::Keychain => "keyring",
            Source::OnePassword => "1password",
            Source::KeePass => "keepass",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Source::Keychain if cfg!(target_os = "macos") => "Keychain",
            Source::Keychain if cfg!(windows) => "Credential Manager",
            Source::Keychain => "Keyring",
            Source::OnePassword => "1Password",
            Source::KeePass => "KeePass",
        }
    }
}

#[derive(Clone)]
struct Fields {
    /// Pasted, its parts fill the fields below (`db::url`).
    url: Entity<InputState>,
    /// The name a URL gave it: another URL gives another.
    named: Rc<RefCell<String>>,
    /// What is seldom changed is shown.
    advanced: Rc<std::cell::Cell<bool>>,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    /// Where its password is: kept here (the system's keyring), or in a store of the user's, by a reference.
    source: Rc<std::cell::Cell<Source>>,
    /// Its reference in 1Password (`op://vault/item/field`).
    secret: Entity<InputState>,
    /// The KeePass file it is in, and its entry there (`Group/Entry`).
    kdbx_file: Entity<InputState>,
    kdbx_entry: Entity<InputState>,
    database: Entity<InputState>,
    driver: Rc<std::cell::Cell<Driver>>,
    /// The bastion chosen; none is a direct connection.
    bastion: Rc<RefCell<Option<String>>>,
    tls: Rc<std::cell::Cell<TlsMode>>,
    ca: Entity<InputState>,
    color: Rc<std::cell::Cell<Option<u8>>>,
    production: Rc<std::cell::Cell<bool>>,
    agents: Rc<std::cell::Cell<bool>>,
    /// Agents told its personal data masked: as the user said, or (none) as its profile has it.
    mask: Rc<std::cell::Cell<Option<bool>>>,
    /// The columns masked whole, a comma or a line apart: its server's list (`mask::columns_of`) until changed.
    masked_columns: Entity<TextareaState>,
    seen: Rc<RefCell<Seen>>,
    said: Rc<RefCell<Option<(bool, String)>>>,
    /// Whether a password is kept for it, once the keyring has said.
    kept: Rc<RefCell<Option<crate::db::password::Kept>>>,
    /// The keyring may hold its password: it was kept there, or still is since it went to a store.
    keyring_may_hold: bool,
    /// The connection this one is a copy of, whose password in the keyring is copied unless one is typed.
    copied_from: Option<String>,
}

fn default_key() -> String {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|home| PathBuf::from(home).join(".ssh").join("id_ed25519"))
        .filter(|key| key.is_file())
        .map(|key| key.display().to_string())
        .unwrap_or_default()
}

impl Fields {
    /// All that was typed and chosen, to know whether closing would lose any of it.
    fn typed(&self, cx: &App) -> String {
        let inputs = [&self.name, &self.host, &self.port, &self.user, &self.password, &self.secret, &self.kdbx_file, &self.kdbx_entry, &self.database, &self.ca];
        let mut out: String = inputs.iter().map(|i| format!("{}\0", i.read(cx).value())).collect();
        out.push_str(&self.masked_columns.read(cx).value());
        let chosen = (self.driver.get().name(), self.bastion.borrow().clone(), self.tls.get().name(), self.color.get(), self.production.get(), self.agents.get(), self.mask.get(), self.source.get().word());
        out.push_str(&format!("{chosen:?}{:?}", self.seen.borrow()));
        out
    }

    /// The parts of a URL into the fields; what it does not say stays.
    fn fill(&self, parts: crate::db::url::Parts, window: &mut Window, cx: &mut App) {
        let set = |field: &Entity<InputState>, value: String, window: &mut Window, cx: &mut App| field.update(cx, |i, cx| i.set_value(value, window, cx));
        self.choose_driver(parts.driver, window, cx);
        // Named after where it is, unless it has a name.
        if self.name.read(cx).value().trim().is_empty() || *self.named.borrow() == self.name.read(cx).value().as_ref() {
            let name = parts.database.clone().filter(|_| parts.driver != Driver::Redis).unwrap_or_else(|| parts.host.clone());
            *self.named.borrow_mut() = name.clone();
            set(&self.name, name, window, cx);
        }
        set(&self.host, parts.host, window, cx);
        set(&self.port, parts.port.to_string(), window, cx);
        if let Some(user) = parts.user {
            set(&self.user, user, window, cx);
        }
        if let Some(password) = parts.password {
            self.source.set(Source::Keychain);
            set(&self.password, password, window, cx);
        }
        if let Some(database) = parts.database {
            set(&self.database, database, window, cx);
        }
        if let Some(mode) = parts.tls {
            self.tls.set(mode);
        }
        window.refresh();
    }

    fn choose_driver(&self, driver: Driver, window: &mut Window, cx: &mut App) {
        let before = self.driver.replace(driver);
        // A port that was the old server's own follows the new one; so do masked columns.
        if self.port.read(cx).value().trim() == before.default_port().to_string() {
            self.port.update(cx, |i, cx| i.set_value(driver.default_port().to_string(), window, cx));
        }
        if own_columns(&self.masked_columns.read(cx).value()).is_none() {
            let list = mask::columns_of(driver, None).join(", ");
            self.masked_columns.update(cx, |i, cx| i.set_value(list, window, cx));
        }
    }

    fn read(&self, id: String, cx: &App) -> Result<Connection, String> {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_string();
        let port = |field: &Entity<InputState>, name: &str, default: u16| {
            let typed = text(field);
            if typed.is_empty() { Ok(default) } else { typed.parse::<u16>().ok().filter(|p| *p > 0).ok_or(format!("{name} is not a port")) }
        };
        let host = text(&self.host);
        if host.is_empty() {
            return Err("A host is needed".into());
        }
        let bastion = self.bastion.borrow().clone();
        let ssh = bastion.as_deref().and_then(config::find_bastion).map(|b| b.hop);
        if bastion.is_some() && ssh.is_none() {
            return Err("That bastion is gone: choose another".into());
        }
        let ca = text(&self.ca);
        let name = text(&self.name);
        let password_ref = match self.source.get() {
            Source::Keychain => None,
            Source::OnePassword => {
                let reference = text(&self.secret);
                if reference.is_empty() {
                    return Err("Give its 1Password reference: op://vault/item/field".into());
                }
                crate::db::secret_ref::check(&reference)?;
                Some(reference)
            }
            Source::KeePass => {
                let reference = crate::db::secret_ref::Kdbx { file: PathBuf::from(text(&self.kdbx_file)), entry: text(&self.kdbx_entry) }.reference();
                crate::db::secret_ref::check(&reference)?;
                Some(reference)
            }
        };
        let database = text(&self.database);
        let seen = self.seen.borrow().clone();
        match &seen {
            Seen::Spaces(chosen) if chosen.is_empty() => return Err("Choose the spaces it is listed in, or Everywhere".into()),
            Seen::Projects(chosen) if chosen.is_empty() => return Err("Choose the projects it is listed in, or Everywhere".into()),
            _ => {}
        }
        Ok(Connection {
            id,
            name: if name.is_empty() { host.clone() } else { name },
            driver: self.driver.get(),
            port: port(&self.port, "The port", self.driver.get().default_port())?,
            host,
            user: text(&self.user),
            database: (!database.is_empty()).then_some(database),
            bastion,
            ssh,
            tls: Tls { mode: self.tls.get(), ca: (!ca.is_empty()).then(|| PathBuf::from(ca)) },
            color: self.color.get(),
            production: self.production.get(),
            agents: self.agents.get(),
            mask: self.mask.get(),
            masked_columns: own_columns(&self.masked_columns.read(cx).value()),
            keyring_left: password_ref.is_some() && self.keyring_may_hold,
            password_ref,
            seen,
        })
    }
}

/// Adds a connection (`id` none) or edits one; `saved` is told its id.
pub fn connection_dialog(id: Option<String>, saved: Option<Saved>, window: &mut Window, cx: &mut App) {
    connection_form(id, None, saved, window, cx);
}

/// A new connection with all that `of` has, its password too, to change what differs; `saved` is told its id.
pub fn duplicate_dialog(of: &str, saved: Option<Saved>, window: &mut Window, cx: &mut App) {
    let Some(of) = config::find(of) else { return };
    connection_form(None, Some(of), saved, window, cx);
}

fn connection_form(id: Option<String>, copy_of: Option<Connection>, saved: Option<Saved>, window: &mut Window, cx: &mut App) {
    // A password in a store of the user's goes with its reference: only the keyring's is to be copied.
    let password_of = copy_of.clone().filter(|c| c.password_ref.is_none());
    let copying = copy_of.is_some();
    let editing = copy_of.map(|c| Connection { name: config::copy_name(&c.name), ..c }).or_else(|| id.as_deref().and_then(config::find));
    let input = |value: String, placeholder: &'static str, window: &mut Window, cx: &mut App| {
        let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        state.update(cx, |i, cx| i.set_value(value, window, cx));
        state
    };
    let e = editing.as_ref();
    let kdbx = e.and_then(|c| c.password_ref.as_deref()).and_then(crate::db::secret_ref::Kdbx::parse);
    let fields = Fields {
        url: input(String::new(), "Optional: postgres://user:password@host/database", window, cx),
        named: Rc::default(),
        // Open where any of it is not as it comes.
        advanced: Rc::new(std::cell::Cell::new(e.is_some_and(|c| c.agents || c.color.is_some() || c.tls != Tls::default()))),
        name: input(e.map(|c| c.name.clone()).unwrap_or_default(), "Stage", window, cx),
        host: input(e.map(|c| c.host.clone()).unwrap_or_default(), "db-internal", window, cx),
        port: input(e.map_or(3306, |c| c.port).to_string(), "3306", window, cx),
        user: input(e.map(|c| c.user.clone()).unwrap_or_default(), "user", window, cx),
        password: input(String::new(), if e.is_some_and(|c| c.password_ref.is_none()) || id.is_some() { "Type to replace" } else { "Password" }, window, cx),
        source: Rc::new(std::cell::Cell::new(Source::of(e.and_then(|c| c.password_ref.as_deref())))),
        secret: input(e.and_then(|c| c.password_ref.clone()).filter(|r| Source::of(Some(r)) == Source::OnePassword).unwrap_or_default(), "op://vault/item/password", window, cx),
        kdbx_file: input(kdbx.as_ref().map(|k| k.file.display().to_string()).unwrap_or_default(), "/path/to/file.kdbx", window, cx),
        kdbx_entry: input(kdbx.as_ref().map(|k| k.entry.clone()).unwrap_or_default(), "Group/Entry", window, cx),
        database: input(e.and_then(|c| c.database.clone()).unwrap_or_default(), "Optional", window, cx),
        driver: Rc::new(std::cell::Cell::new(e.map_or(Driver::MySql, |c| c.driver))),
        bastion: Rc::new(RefCell::new(e.and_then(|c| c.bastion.clone()))),
        tls: Rc::new(std::cell::Cell::new(e.map_or(TlsMode::Prefer, |c| c.tls.mode))),
        ca: input(e.and_then(|c| c.tls.ca.as_ref()).map(|p| p.display().to_string()).unwrap_or_default(), "Optional: else the public authorities", window, cx),
        color: Rc::new(std::cell::Cell::new(e.and_then(|c| c.color))),
        production: Rc::new(std::cell::Cell::new(e.is_some_and(|c| c.production))),
        agents: Rc::new(std::cell::Cell::new(e.is_some_and(|c| c.agents))),
        mask: Rc::new(std::cell::Cell::new(e.and_then(|c| c.mask))),
        masked_columns: {
            let state = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6).placeholder("Names or patterns with *; table.column for one table's, !table.column to leave one out"));
            let columns = mask::columns_of(e.map_or(Driver::MySql, |c| c.driver), e.and_then(|c| c.masked_columns.as_deref())).join(", ");
            state.update(cx, |i, cx| i.set_value(columns, window, cx));
            state
        },
        seen: Rc::new(RefCell::new(e.map(|c| c.seen.clone()).unwrap_or_default())),
        said: Rc::default(),
        kept: Rc::default(),
        copied_from: password_of.as_ref().map(|c| c.name.clone()),
        keyring_may_hold: !copying && e.is_some_and(|c| c.password_ref.is_none() || c.keyring_left),
    };
    if let Some(connection) = password_of.as_ref().or(e.filter(|_| !copying)) {
        let (asking, kept) = (crate::db::password::kept(&connection.id, &connection.name, cx), fields.kept.clone());
        window
            .spawn(cx, async move |cx| {
                *kept.borrow_mut() = Some(asking.await);
                let _ = cx.update(|window, _| window.refresh());
            })
            .detach();
    }
    let old_name = e.map(|c| c.name.clone());
    let was_production = e.is_some_and(|c| c.production);
    fields.password.update(cx, |i, cx| i.set_masked(true, window, cx));
    let the_id = id.clone().unwrap_or_else(config::new_id);
    let existing = id.is_some();
    let first = if existing || copying { fields.name.clone() } else { fields.url.clone() };
    let filling = fields.clone();
    window
        .subscribe(&fields.url, cx, move |url, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(parts) = crate::db::url::parse(&url.read(cx).value())
            {
                filling.fill(parts, window, cx);
            }
        })
        .detach();
    let opened_with = fields.typed(cx);

    window.open_dialog(cx, move |dialog, _, _| {
        let store = {
            let (fields, the_id, saved, old_name, password_of) = (fields.clone(), the_id.clone(), saved.clone(), old_name.clone(), password_of.clone());
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let connection = match fields.read(the_id.clone(), cx) {
                    Ok(connection) => connection,
                    Err(why) => {
                        *fields.said.borrow_mut() = Some((false, why));
                        return window.refresh();
                    }
                };
                let password = fields.password.read(cx).value().to_string();
                let (id, name) = (connection.id.clone(), connection.name.clone());
                let by_reference = connection.password_ref.is_some();
                let keyring_left = connection.keyring_left;
                config::put(connection);
                crate::task::forget_in_panel(&id, cx);
                window.close_dialog(cx);
                let saved = saved.clone();
                // Its password of before stays in the keyring until the store gives it: read now, as Test does,
                // while the user expects the store's question; the keyring's is deleted once it is read.
                if keyring_left {
                    let (reading, name) = (crate::db::password::read(&id, &name, cx), name.clone());
                    window
                        .spawn(cx, async move |cx| {
                            if let Err(e) = reading.await {
                                let said = format!("{name}: its password stays in {} until its reference is read. {}", crate::db::password::keyring_name(), crate::db::password::told(&e));
                                let _ = cx.update(|window, cx| window.push_notification(said, cx));
                            }
                        })
                        .detach();
                }
                let copied = password_of.as_ref().filter(|_| password.is_empty() && !by_reference).map(|of| crate::db::password::read_for(of, cx));
                // Read from the user's store each time: nothing to keep here.
                if copied.is_none() && (password.is_empty() || by_reference) {
                    if !copying && old_name.as_ref().is_some_and(|old| *old != name) {
                        crate::db::password::rename(&id, &name, cx).detach();
                    }
                    if let Some(saved) = saved {
                        saved(id, window, cx);
                    }
                    return;
                }
                // Told once the keyring has it: connecting reads it from there.
                window
                    .spawn(cx, async move |cx| {
                        let password = match copied {
                            Some(reading) => reading.await.map_err(|e| format!("The password was not copied. {}", crate::db::password::told(&e))),
                            None => Ok(Some(password)),
                        };
                        let failed = match password {
                            Ok(Some(password)) => match cx.update(|_, cx| crate::db::password::write(&id, &name, &password, cx)) {
                                Ok(writing) => writing.await.err().map(|e| format!("The password was not saved: the system's keyring said {e}")),
                                Err(_) => return,
                            },
                            Ok(None) => None,
                            Err(why) => Some(why),
                        };
                        let _ = cx.update(|window, cx| {
                            if let Some(why) = failed {
                                window.push_notification(why, cx);
                            }
                            if let Some(saved) = saved {
                                saved(id, window, cx);
                            }
                        });
                    })
                    .detach();
            })
        };
        // Out of production's guard only once that is said; any other change is no danger to it.
        let save: Rc<dyn Fn(&mut Window, &mut App)> = {
            let (store, fields, named) = (store.clone(), fields.clone(), old_name.clone().unwrap_or_default());
            Rc::new(move |window: &mut Window, cx: &mut App| {
                if was_production && !fields.production.get() {
                    let store = store.clone();
                    let ask = crate::dialogs::Ask::new(format!("Make {named} a development connection?"), "Make it development", crate::dialogs::Danger::GoneForGood)
                        .told("Statements that change data will run on it without asking.");
                    crate::dialogs::ask(window, cx, ask, move |window, cx| store(window, cx));
                } else {
                    store(window, cx);
                }
            })
        };
        let test = {
            let (fields, the_id, password_of) = (fields.clone(), the_id.clone(), password_of.clone());
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let connection = match fields.read(the_id.clone(), cx) {
                    Ok(connection) => connection,
                    Err(why) => {
                        *fields.said.borrow_mut() = Some((false, why));
                        return window.refresh();
                    }
                };
                *fields.said.borrow_mut() = Some((true, "Connecting…".into()));
                window.refresh();
                let typed = fields.password.read(cx).value().to_string();
                // A copy's is still the first one's, read as that one's: production's only while unlocked.
                let stored = match &password_of {
                    Some(of) if typed.is_empty() && connection.password_ref.is_none() => Some(crate::db::password::read_for(of, cx)),
                    _ => (connection.password_ref.is_some() || (typed.is_empty() && existing)).then(|| crate::db::password::read_for(&connection, cx)),
                };
                let said = fields.said.clone();
                window
                    .spawn(cx, async move |cx| {
                        let password = match stored {
                            Some(reading) => match reading.await {
                                Ok(password) => password,
                                Err(e) => {
                                    *said.borrow_mut() = Some((false, e.to_string()));
                                    let _ = cx.update(|window, _| window.refresh());
                                    return;
                                }
                            },
                            None => (!typed.is_empty()).then_some(typed),
                        };
                        let product = connection.driver.name();
                        let outcome = crate::procs::on_thread(move || crate::db::session::test(&connection, password)).await;
                        *said.borrow_mut() = Some(match outcome {
                            Ok(version) => (true, format!("Connected: {product} {version}")),
                            Err(e) => (false, e.to_string()),
                        });
                        let _ = cx.update(|window, _| window.refresh());
                    })
                    .detach();
            }
        };
        let content_fields = fields.clone();
        dialog
            .title(if existing { "Edit connection" } else if copying { "Duplicate connection" } else { "New connection" })
            .w(px(560.))
            // What was typed is not lost to a click beside it, nor to an Escape without a question.
            .overlay_closable(false)
            .on_cancel({
                let (fields, opened_with) = (fields.clone(), opened_with.clone());
                move |_, window, cx| {
                    if fields.typed(cx) == opened_with {
                        return true;
                    }
                    let ask = crate::dialogs::Ask::new("Discard what you changed?", "Discard", crate::dialogs::Danger::GoneForGood).cancel("Keep editing");
                    crate::dialogs::ask(window, cx, ask, |window, cx| window.defer(cx, |window, cx| window.close_dialog(cx)));
                    false
                }
            })
            .on_ok({
                let save = save.clone();
                move |_, window, cx| {
                    save(window, cx);
                    false
                }
            })
            .content(move |content, _, cx| {
                let f = content_fields.clone();
                let muted = cx.theme().muted_foreground;
                let label = |text: &'static str| div().text_sm().w(px(96.)).flex_none().child(text);
                let row = |name: &'static str, field: &Entity<InputState>| h_flex().gap_2().items_center().child(label(name)).child(div().flex_1().child(Input::new(field)));
                let with_port = |name: &'static str, field: &Entity<InputState>, port: &Entity<InputState>| {
                    h_flex().gap_2().items_center().child(label(name)).child(div().flex_1().child(Input::new(field))).child(div().text_sm().child("Port")).child(div().w(px(76.)).flex_none().child(Input::new(port)))
                };
                let chosen = f.bastion.borrow().clone();
                let through = chosen.as_deref().and_then(config::find_bastion);
                let on = through.is_some();
                let mode = f.tls.get();
                let said = f.said.borrow().clone();
                content.child(
                    v_flex()
                        .gap_2()
                        .child(row("URL", &f.url))
                        .child(h_flex().gap_1().items_center().child(label("Server")).children(Driver::ALL.into_iter().enumerate().map(|(ix, driver)| {
                            let fields = f.clone();
                            Button::new(("sql-driver", ix)).xsmall().ghost().label(driver.name()).selected(f.driver.get() == driver).on_click(move |_, window, cx| {
                                fields.choose_driver(driver, window, cx);
                                window.refresh();
                            })
                        })))
                        .child(row("Name", &f.name))
                        .child(with_port("Host", &f.host, &f.port))
                        .child(row("User", &f.user))
                        // Where its password is: kept here, or in a store of the user's (db/secret_ref.rs).
                        .child(h_flex().gap_1().items_center().child(label("Password")).children(Source::ALL.into_iter().map(|source| {
                            let chosen = f.source.clone();
                            Button::new(SharedString::from(format!("sql-password-{}", source.word())))
                                .xsmall()
                                .ghost()
                                .label(source.label())
                                .selected(chosen.get() == source)
                                .on_click(move |_, window, _| {
                                    chosen.set(source);
                                    window.refresh();
                                })
                        })))
                        .map(|this| {
                            // Moved from the keyring: there until the new reference is read (on Save, or connecting).
                            let left_behind = || if f.keyring_may_hold && f.source.get() != Source::Keychain { format!(" Until this reference is read, its password of before stays in {} too.", crate::db::password::keyring_name()) } else { String::new() };
                            let blank = || div().w(px(96.)).flex_none();
                            let hint = |text: String, warn: bool| h_flex().gap_2().child(blank()).child(div().flex_1().min_w_0().text_xs().text_color(if warn { crate::theme::signals(cx).pending } else { muted }).child(text));
                            match f.source.get() {
                                Source::Keychain => {
                                    use crate::db::password::{Kept, keyring_name};
                                    let typed = !f.password.read(cx).value().is_empty();
                                    let (text, warn) = match f.kept.borrow().clone() {
                                        _ if typed => (format!("Saved in {} when you press Save, never in a file.", keyring_name()), false),
                                        Some(Kept::As(_) | Kept::Unknown) if f.copied_from.is_some() => {
                                            (format!("The password of “{}” is copied on Save, unless you type another.", f.copied_from.as_deref().unwrap_or_default()), false)
                                        }
                                        Some(Kept::As(item)) => (format!("Saved in {} as “{item}”.", keyring_name()), false),
                                        Some(Kept::Nothing) => (format!("No password saved. One typed here goes to {}.", keyring_name()), true),
                                        Some(Kept::Unavailable(why)) => (format!("{} cannot be reached: {why}", keyring_name()), true),
                                        Some(Kept::Unknown) => (format!("Kept in {}, never in a file.", keyring_name()), false),
                                        None => (format!("Kept in {}, never in a file.", keyring_name()), false),
                                    };
                                    this.child(h_flex().gap_2().items_center().child(blank()).child(div().flex_1().child(Input::new(&f.password).mask_toggle()))).child(hint(text, warn))
                                }
                                Source::OnePassword => this
                                    .child(row("Reference", &f.secret))
                                    .child(hint(format!("In 1Password, the arrow of its password field: Copy Secret Reference. Read each time it is needed with 1Password's CLI (op); none is kept here.{}", left_behind()), false)),
                                Source::KeePass => {
                                    let file = f.kdbx_file.clone();
                                    this.child(
                                        h_flex().gap_2().items_center().child(label("File")).child(div().flex_1().child(Input::new(&f.kdbx_file))).child(Button::new("sql-kdbx-choose").small().label("Choose…").on_click(move |_, window, cx| {
                                            let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose".into()) });
                                            let file = file.clone();
                                            window
                                                .spawn(cx, async move |cx| {
                                                    let Ok(Ok(Some(paths))) = picked.await else { return };
                                                    let Some(path) = paths.into_iter().next() else { return };
                                                    let _ = cx.update(|window, cx| file.update(cx, |i, cx| i.set_value(path.display().to_string(), window, cx)));
                                                })
                                                .detach();
                                        })),
                                    )
                                    .child(row("Entry", &f.kdbx_entry))
                                    .child(hint(
                                        format!(
                                            "Its groups, then its title. The file's master password is asked when a connection needs it, once for those read together; {}{}",
                                            match config::kdbx_minutes() {
                                                crate::db::secret_ref::unlocked::EACH_TIME => "asked each time (Settings, Databases).".to_string(),
                                                m => format!("the file then stays open {} (Settings, Databases).", crate::db::guard::lasts_for(m)),
                                            },
                                            left_behind()
                                        ),
                                        false,
                                    ))
                                }
                            }
                        })
                        .child(row("Database", &f.database))
                        .child(h_flex().gap_2().items_center().child(label("Connect")).child({
                            let (pick, new, picked) = (f.bastion.clone(), f.bastion.clone(), chosen.clone());
                            let shown = through.as_ref().map_or_else(|| "Directly".to_string(), |b| format!("Through {}", b.name));
                            Button::new("sql-bastion").small().outline().label(format!("{shown} ▾")).dropdown_menu(move |mut menu, _, _| {
                                let direct = pick.clone();
                                menu = menu.item(PopupMenuItem::new("Directly").checked(picked.is_none()).on_click(move |_, window, _| {
                                    *direct.borrow_mut() = None;
                                    window.refresh();
                                }));
                                let bastions = config::bastions();
                                if !bastions.is_empty() {
                                    menu = menu.separator();
                                }
                                for bastion in bastions {
                                    let (choose, id) = (pick.clone(), bastion.id.clone());
                                    menu = menu.item(PopupMenuItem::new(bastion.name.clone()).checked(picked.as_deref() == Some(bastion.id.as_str())).on_click(move |_, window, _| {
                                        *choose.borrow_mut() = Some(id.clone());
                                        window.refresh();
                                    }));
                                }
                                let new = new.clone();
                                menu.separator().item(PopupMenuItem::new("New bastion…").on_click(move |_, window, cx| {
                                    let new = new.clone();
                                    bastion_dialog(None, Some(Rc::new(move |id, window, _| {
                                        *new.borrow_mut() = Some(id);
                                        window.refresh();
                                    })), window, cx);
                                }))
                            })
                        }).when_some(chosen.clone(), |row, id| {
                            row.child(Button::new("sql-bastion-edit").xsmall().ghost().label("Edit bastion…").on_click(move |_, window, cx| {
                                bastion_dialog(Some(id.clone()), Some(Rc::new(|_, window, _| window.refresh())), window, cx);
                            }))
                        }))
                        .when(on, |this| this.child(div().text_xs().text_color(muted).child("The host above is as the bastion knows it.")))
                        .child(h_flex().gap_1().items_center().child(label("Profile")).children([(false, "Development"), (true, "Production")].into_iter().map(|(on, name)| {
                            let production = f.production.clone();
                            Button::new(SharedString::from(format!("sql-profile-{name}")))
                                .xsmall()
                                .ghost()
                                .label(name)
                                .when(on, |b| b.text_color(crate::theme::signals(cx).bad))
                                .selected(production.get() == on)
                                .on_click(move |_, window, _| {
                                    production.set(on);
                                    window.refresh();
                                })
                        })))
                        .when(f.production.get(), |this| {
                            this.child(h_flex().gap_2().child(div().w(px(96.)).flex_none()).child(div().flex_1().min_w_0().text_xs().text_color(muted).child(format!(
                                "What reads runs at once, in a session the server keeps read-only. What changes something is shown and asked first; the connection then takes changes {}.",
                                crate::db::guard::lasts()
                            ))))
                        })
                        .children(seen_row(&f.seen, label("Listed in"), cx))
                        .child({
                            let advanced = f.advanced.clone();
                            Button::new("sql-advanced").xsmall().ghost().self_start().label(if f.advanced.get() { "▾ Agents, color, encryption" } else { "▸ Agents, color, encryption" }).on_click(move |_, window, _| {
                                advanced.set(!advanced.get());
                                window.refresh();
                            })
                        })
                        .when(f.advanced.get(), |this| this
                        // Redis takes no statements: nothing for agents to ask.
                        .when(f.driver.get() != Driver::Redis, |this| this.child(h_flex().gap_1().items_center().child(label("Agents")).children([(false, "Not allowed"), (true, "May ask")].into_iter().map(|(on, name)| {
                            let agents = f.agents.clone();
                            Button::new(SharedString::from(format!("sql-agents-{on}")))
                                .xsmall()
                                .ghost()
                                .label(name)
                                .selected(agents.get() == on)
                                .on_click(move |_, window, _| {
                                    agents.set(on);
                                    window.refresh();
                                })
                        }))))
                        .when(f.agents.get() && f.driver.get() != Driver::Redis, |this| {
                            let hint = |text: &'static str| h_flex().gap_2().child(div().w(px(96.)).flex_none()).child(div().flex_1().min_w_0().text_xs().text_color(muted).child(text));
                            let masks = f.mask.get().unwrap_or(f.production.get());
                            this.child(hint(
                                "A task's agent may ask to run a statement that reads on it: each one is shown to you to run or decline, and runs read-only. Agents at work see it at once.",
                            ))
                            .child(h_flex().gap_1().items_center().child(label("Personal data")).children([(true, "Masked"), (false, "As it is")].into_iter().map(|(on, name)| {
                                let (mask, production) = (f.mask.clone(), f.production.clone());
                                Button::new(SharedString::from(format!("sql-mask-{on}")))
                                    .xsmall()
                                    .ghost()
                                    .label(name)
                                    .selected(masks == on)
                                    .on_click(move |_, window, _| {
                                        // As its profile has it, it follows the profile.
                                        mask.set((on != production.get()).then_some(on));
                                        window.refresh();
                                    })
                            })))
                            .child(hint(if masks {
                                "What agents are told goes on to their model's servers: these columns as MASKED: tokens (one value, one token), and so what is under these names in JSON, XML and key=value; emails, IBANs, card numbers and phones anywhere. Production masks unless you say otherwise."
                            } else {
                                "What agents are told goes on to their model's servers: its rows as they are."
                            }))
                            .when(masks, |this| this.child(h_flex().gap_2().items_start().child(label("Masked columns")).child(div().flex_1().child(Textarea::new(&f.masked_columns)))))
                        })
                        .child(h_flex().gap_1().items_center().child(label("Color")).child({
                            let color = f.color.clone();
                            Button::new("sql-color-none").xsmall().ghost().label("None").selected(color.get().is_none()).on_click(move |_, window, _| {
                                color.set(None);
                                window.refresh();
                            })
                        }).children(config::COLORS.iter().enumerate().map(|(ix, (name, hue))| {
                            let color = f.color.clone();
                            Button::new(("sql-color", ix)).xsmall().ghost().label(*name).text_color(hsla(*hue, 0.75, 0.45, 1.)).selected(color.get() == Some(ix as u8)).on_click(move |_, window, _| {
                                color.set(Some(ix as u8));
                                window.refresh();
                            })
                        })))
                        .child(h_flex().gap_1().items_center().child(label("Encryption")).children(TlsMode::ALL.into_iter().enumerate().map(|(ix, option)| {
                            let tls = f.tls.clone();
                            Button::new(("sql-tls", ix)).xsmall().ghost().label(option.name()).selected(mode == option).on_click(move |_, window, _| {
                                tls.set(option);
                                window.refresh();
                            })
                        })))
                        .when(mode == TlsMode::Verify, |this| this.child(row("CA file", &f.ca)))
                        .child(div().text_xs().text_color(muted).child(match mode {
                            TlsMode::Off if on => "Not encrypted past the bastion.",
                            TlsMode::Off => "Not encrypted: what you read can be seen on the network.",
                            TlsMode::Prefer => "Encrypted when the server can do it, plain when it cannot.",
                            TlsMode::Require => "Always encrypted; the server's certificate is not checked.",
                            TlsMode::Verify => "Always encrypted, and the certificate has to be this server's.",
                        }))
                        )
                        // Its room is there before it is said: the buttons stay under the pointer.
                        .child(div().id("sql-test-said").test_support().h(px(34.)).overflow_y_scroll().text_xs().when_some(said, |this, (good, text)| {
                            this.text_color(if good { crate::theme::signals(cx).good } else { crate::theme::signals(cx).bad }).child(crate::copying::text("sql-test-text", text))
                        })),
                )
            })
            .footer(
                h_flex()
                    .justify_between()
                    .w_full()
                    .child(Button::new("sql-test").ghost().label("Test Connection").on_click(test))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Button::new("sql-dialog-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                            .child(Button::new("sql-dialog-save").primary().label("Save").on_click({
                                let save = save.clone();
                                move |_, window, cx| save(window, cx)
                            })),
                    ),
            )
    });
    first.update(cx, |i, cx| i.focus(window, cx));
}

/// Adds a bastion (`id` none) or edits one, for every connection going through it.
pub fn bastion_dialog(id: Option<String>, saved: Option<Saved>, window: &mut Window, cx: &mut App) {
    let editing = id.as_deref().and_then(config::find_bastion);
    let input = |value: String, placeholder: &'static str, window: &mut Window, cx: &mut App| {
        let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        state.update(cx, |i, cx| i.set_value(value, window, cx));
        state
    };
    let e = editing.as_ref();
    let name = input(e.map(|b| b.name.clone()).unwrap_or_default(), "Production bastion", window, cx);
    let host = input(e.map(|b| b.hop.host.clone()).unwrap_or_default(), "bastion.example.com", window, cx);
    let port = input(e.map_or(22, |b| b.hop.port).to_string(), "22", window, cx);
    let user = input(e.map(|b| b.hop.user.clone()).unwrap_or_default(), "user", window, cx);
    let key = input(e.map_or_else(default_key, |b| b.hop.key.as_ref().map(|k| k.display().to_string()).unwrap_or_default()), "ssh's own choice, or its agent", window, cx);
    let uses = id.as_deref().map_or(0, config::bastion_uses);
    let the_id = id.clone().unwrap_or_else(config::new_id);
    let said: Rc<RefCell<Option<String>>> = Rc::default();
    let first = if e.is_some() { name.clone() } else { host.clone() };
    window.open_dialog(cx, move |dialog, _, _| {
        let save = {
            let (name, host, port, user, key, the_id, saved, said) = (name.clone(), host.clone(), port.clone(), user.clone(), key.clone(), the_id.clone(), saved.clone(), said.clone());
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_string();
                let (host_text, key_text, user_text) = (text(&host), text(&key), text(&user));
                let typed_port = text(&port);
                let parsed = if typed_port.is_empty() { Some(22) } else { typed_port.parse::<u16>().ok().filter(|p| *p > 0) };
                let problem = if host_text.is_empty() { Some("A host is needed") } else if parsed.is_none() { Some("That is not a port") } else { None };
                if let Some(problem) = problem {
                    *said.borrow_mut() = Some(problem.to_string());
                    return window.refresh();
                }
                let typed_name = text(&name);
                let login = if user_text.is_empty() { host_text.clone() } else { format!("{user_text}@{host_text}") };
                config::put_bastion(Bastion {
                    id: the_id.clone(),
                    name: if typed_name.is_empty() { login } else { typed_name },
                    hop: SshHop { host: host_text, port: parsed.unwrap_or(22), user: user_text, key: (!key_text.is_empty()).then(|| PathBuf::from(key_text)) },
                });
                window.close_dialog(cx);
                if let Some(saved) = &saved {
                    saved(the_id.clone(), window, cx);
                }
            })
        };
        let (name, host, port, user, key, said) = (name.clone(), host.clone(), port.clone(), user.clone(), key.clone(), said.clone());
        dialog
            .title(if uses > 0 { format!("Edit bastion ({uses} connections use it)") } else { "Bastion".to_string() })
            .w(px(520.))
            .on_ok({
                let save = save.clone();
                move |_, window, cx| {
                    save(window, cx);
                    false
                }
            })
            .content(move |content, _, cx| {
                let muted = cx.theme().muted_foreground;
                let label = |text: &'static str| div().text_sm().w(px(96.)).flex_none().child(text);
                let row = |text: &'static str, field: &Entity<InputState>| h_flex().gap_2().items_center().child(label(text)).child(div().flex_1().child(Input::new(field)));
                content.child(
                    v_flex()
                        .gap_2()
                        .child(row("Name", &name))
                        .child(h_flex().gap_2().items_center().child(label("Host")).child(div().flex_1().child(Input::new(&host))).child(div().text_sm().child("Port")).child(div().w(px(76.)).flex_none().child(Input::new(&port))))
                        .child(row("User", &user))
                        .child(row("Private key", &key))
                        .child(div().text_xs().text_color(muted).child("Runs your ssh: its agent, known_hosts and ~/.ssh/config apply. A key with a passphrase has to be in ssh-agent."))
                        .when_some(said.borrow().clone(), |this, text| this.child(div().text_xs().text_color(crate::theme::signals(cx).bad).child(text))),
                )
            })
            .footer(h_flex().justify_end().gap_2().child(Button::new("sql-bastion-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx))).child(
                Button::new("sql-bastion-save").primary().label("Save").on_click({
                    let save = save.clone();
                    move |_, window, cx| save(window, cx)
                }),
            ))
    });
    first.update(cx, |i, cx| i.focus(window, cx));
}

type ImportList = Rc<RefCell<Option<Vec<(crate::db::import::Found, bool)>>>>;
/// What a look in a folder is doing, or how it ended.
type Looking = Rc<RefCell<Option<(bool, String)>>>;

/// The data sources of the projects in a folder chosen, added to the list
/// below those found already.
fn look_in_folder(list: ImportList, looking: Looking, window: &mut Window, cx: &mut App) {
    let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Look here".into()) });
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(folder) = paths.into_iter().next() else { return };
            *looking.borrow_mut() = Some((true, format!("Looking in {}…", folder.display())));
            let _ = cx.update(|window, _| window.refresh());
            let existing = config::list();
            let shown = folder.display().to_string();
            let (found, cut) = cx.background_spawn(async move { crate::db::import::find_in(&folder, &existing) }).await;
            let count = found.len();
            *looking.borrow_mut() = Some((
                false,
                if cut {
                    format!("{shown}: stopped after 20,000 folders, {count} data sources found so far. A smaller folder is looked through whole.")
                } else {
                    format!("{shown}: {count} data sources.")
                },
            ));
            {
                let mut list = list.borrow_mut();
                let items = list.get_or_insert_with(Vec::new);
                for f in found {
                    if !items.iter().any(|(i, _)| i.connection.id == f.connection.id) {
                        let take = !f.known;
                        items.push((f, take));
                    }
                }
            }
            let _ = cx.update(|window, _| window.refresh());
        })
        .detach();
}

/// What DataGrip knows, to bring over: never its passwords.
pub fn import_dialog(window: &mut Window, cx: &mut App) {
    let found: ImportList = Rc::default();
    let looking: Looking = Rc::default();
    let filling = found.clone();
    let existing = config::list();
    let reading = cx.background_spawn(async move { crate::db::import::find(&existing) });
    window
        .spawn(cx, async move |cx| {
            let list = reading.await;
            // Below what a folder looked in already brought, not over it.
            let mut filled = filling.borrow_mut();
            let items = filled.get_or_insert_with(Vec::new);
            for f in list {
                if !items.iter().any(|(i, _)| i.connection.id == f.connection.id) {
                    let take = !f.known;
                    items.push((f, take));
                }
            }
            drop(filled);
            let _ = cx.update(|window, _| window.refresh());
        })
        .detach();
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let good = crate::theme::signals(cx).good;
        let (shown, taking, adding) = (found.clone(), found.clone(), found.clone());
        let (status, look) = (looking.clone(), looking.clone());
        dialog
            .title("Import from DataGrip")
            .w(px(640.))
            .content(move |content, _, _| {
                let list = shown.borrow();
                let body = match list.as_ref() {
                    None => div().text_sm().text_color(muted).child("Reading DataGrip's settings and the IDEs' projects…").into_any_element(),
                    Some(items) if items.is_empty() => div().text_sm().text_color(muted).child("No MySQL, PostgreSQL or Redis data source found.").into_any_element(),
                    Some(items) => v_flex()
                        .id("sql-import-list")
                        .max_h(px(420.))
                        .overflow_y_scroll()
                        .gap_1()
                        .children(items.iter().enumerate().map(|(ix, (item, take))| {
                            let c = &item.connection;
                            let through = c.ssh.as_ref().map(|h| format!(" · through {}", h.host)).unwrap_or_default();
                            let about = format!("{} · {}@{}:{}{through}{}", c.driver.name(), c.user, c.host, c.port, if item.known { " · already here" } else { "" });
                            let toggled = shown.clone();
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(gpui_kit::component::checkbox::Checkbox::new(("sql-import", ix)).checked(*take).on_click(move |checked, window, _| {
                                    if let Some(entry) = toggled.borrow_mut().as_mut().and_then(|l| l.get_mut(ix)) {
                                        entry.1 = *checked;
                                    }
                                    window.refresh();
                                }))
                                .child(v_flex().flex_1().min_w_0().child(div().text_sm().child(c.name.clone())).child(div().text_xs().text_color(muted).truncate().child(about)))
                        }))
                        .into_any_element(),
                };
                let status = status.borrow().clone();
                content.child(v_flex().gap_2().child(body).when_some(status, |this, (busy, text)| this.child(div().text_xs().text_color(if busy { muted } else { good }).child(text))).child(div().text_xs().text_color(muted).child("Passwords stay in DataGrip: each connection asks for its own once, in its form.")))
            })
            .footer(h_flex().justify_end().gap_2().child({
                Button::new("sql-import-folder")
                    .ghost()
                    .label("Look in a folder…")
                    .tooltip("The projects in a folder and under it, for those no IDE opened lately")
                    .disabled(look.borrow().as_ref().is_some_and(|(busy, _)| *busy))
                    .on_click({
                        let look = look.clone();
                        move |_, window, cx| look_in_folder(adding.clone(), look.clone(), window, cx)
                    })
            })
            .child(div().flex_1())
            .child(Button::new("sql-import-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx))).child(
                Button::new("sql-import-run").primary().label("Import").on_click(move |_, window, cx| {
                        if let Some(items) = taking.borrow().as_ref() {
                            for (item, take) in items {
                                if *take {
                                    // One already here keeps what DataGrip does not know of it:
                                    // its profile, mark and encryption.
                                    let mut connection = item.connection.clone();
                                    if let Some(here) = config::find(&connection.id) {
                                        connection.production = here.production;
                                        connection.agents = here.agents;
                                        connection.mask = here.mask;
                                        connection.masked_columns = here.masked_columns.clone();
                                        connection.color = here.color;
                                        connection.tls = here.tls;
                                    }
                                    config::put(connection);
                                    crate::task::forget_in_panel(&item.connection.id, cx);
                                }
                            }
                        }
                        window.close_dialog(cx);
                        window.refresh();
                }),
            ))
    });
}

/// A KeePass file's master password, asked over the window for the connections whose passwords are read from it now
/// (`waiting`, which grows while it is asked: they all wait for this one answer). The file then stays open for the
/// time chosen in Settings, or it is asked again the next time. None: not given (closed, cancelled).
pub fn ask_master_password(file: PathBuf, waiting: Rc<std::cell::Cell<usize>>, cx: &mut App) -> futures::channel::oneshot::Receiver<Option<crate::db::password::Given>> {
    use crate::db::secret_ref::unlocked;
    let (tx, rx) = futures::channel::oneshot::channel();
    let answer = Rc::new(RefCell::new(Some(tx)));
    let Some(handle) = cx.active_window().or_else(|| cx.windows().into_iter().next()) else {
        return rx;
    };
    let name = crate::db::secret_ref::Kdbx::file_name(&file);
    let keep = config::kdbx_minutes();
    let kept = match keep {
        unlocked::EACH_TIME => "Asked each time it is needed, never kept.".to_string(),
        m => format!("It then stays open {}: its master password held in memory, never written. How long: Settings, Databases.", crate::db::guard::lasts_for(m)),
    };
    let _ = handle.update(cx, move |_, window, cx| {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Master password"));
        input.update(cx, |i, cx| i.set_masked(true, window, cx));
        let focused = Rc::new(std::cell::Cell::new(false));
        window.open_dialog(cx, move |dialog, _, _| {
            let (input, answer, focused, kept, name, waiting) = (input.clone(), answer.clone(), focused.clone(), kept.clone(), name.clone(), waiting.clone());
            let unlock = {
                let (input, answer) = (input.clone(), answer.clone());
                move |window: &mut Window, cx: &mut App| {
                    let master = input.read(cx).value().to_string();
                    if master.is_empty() {
                        return;
                    }
                    if let Some(tx) = answer.borrow_mut().take() {
                        let _ = tx.send(Some(crate::db::password::Given { master: zeroize::Zeroizing::new(master), keep }));
                    }
                    window.close_dialog(cx);
                }
            };
            dialog
                .title("KeePass")
                .w(px(460.))
                .on_ok({
                    let unlock = unlock.clone();
                    move |_, window, cx| {
                        unlock(window, cx);
                        false
                    }
                })
                .on_close({
                    let answer = answer.clone();
                    move |_, _, _| {
                        if let Some(tx) = answer.borrow_mut().take() {
                            let _ = tx.send(None);
                        }
                    }
                })
                .content(move |content, window, cx| {
                    if !focused.replace(true) {
                        let input = input.clone();
                        window.defer(cx, move |window, cx| input.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    let n = waiting.get().max(1);
                    let told = format!("{name}: its master password, to read the password of {} from it. {kept}", if n == 1 { "a connection".to_string() } else { format!("{n} connections") });
                    content.child(v_flex().gap_2().child(div().text_sm().child(told)).child(Input::new(&input).mask_toggle()))
                })
                .footer(h_flex().justify_end().child(Button::new("kdbx-unlock").primary().label("Unlock").on_click(move |_, window, cx| unlock(window, cx))))
        });
    });
    rx
}

/// Where the connection is listed: everywhere, or in the spaces or projects marked. Nothing to choose where there is
/// one project and no space.
fn seen_row(seen: &Rc<RefCell<Seen>>, label: Div, cx: &App) -> Option<AnyElement> {
    let (spaces, projects) = (seen::spaces(), seen::projects());
    let now = seen.borrow().clone();
    if now == Seen::Everywhere && spaces.is_empty() && projects.len() < 2 {
        return None;
    }
    let kind = |id: &'static str, name: &'static str, on: bool, to: Seen| {
        let seen = seen.clone();
        Button::new(id).xsmall().ghost().label(name).selected(on).on_click(move |_, window, _| {
            if !on {
                *seen.borrow_mut() = to.clone();
            }
            window.refresh();
        })
    };
    let choices: Vec<(String, bool, Seen)> = match &now {
        Seen::Everywhere => Vec::new(),
        Seen::Spaces(chosen) => spaces.iter().map(|(id, name)| (name.clone(), chosen.contains(id), Seen::Spaces(toggled(chosen, id)))).collect(),
        Seen::Projects(chosen) => projects.iter().map(|p| (p.name.clone(), chosen.contains(&p.path), Seen::Projects(toggled(chosen, &p.path)))).collect(),
    };
    let row = h_flex()
        .gap_1()
        .items_center()
        .child(label)
        .child(kind("sql-seen-everywhere", "Everywhere", now == Seen::Everywhere, Seen::Everywhere))
        .when(!spaces.is_empty(), |row| row.child(kind("sql-seen-spaces", "Some spaces", matches!(now, Seen::Spaces(_)), Seen::Spaces(Vec::new()))))
        .child(kind("sql-seen-projects", "Some projects", matches!(now, Seen::Projects(_)), Seen::Projects(Vec::new())));
    let marks = choices.into_iter().enumerate().map(|(ix, (name, on, to))| {
        let seen = seen.clone();
        Button::new(("sql-seen", ix)).xsmall().outline().label(if on { format!("✓ {name}") } else { name }).selected(on).on_click(move |_, window, _| {
            *seen.borrow_mut() = to.clone();
            window.refresh();
        })
    });
    let chosen = now != Seen::Everywhere;
    Some(
        v_flex()
            .gap_1()
            .child(row)
            .when(chosen, |this| {
                this.child(
                    h_flex().gap_2().items_start().child(div().w(px(96.)).flex_none()).child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().id("sql-seen-list").max_h(px(96.)).overflow_y_scroll().child(h_flex().flex_wrap().gap_1().children(marks)))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Elsewhere it is behind the line “more from other projects”.")),
                    ),
                )
            })
            .into_any_element(),
    )
}

/// With `one` where it was not, without it where it was.
fn toggled<T: Clone + PartialEq>(chosen: &[T], one: &T) -> Vec<T> {
    let mut out: Vec<T> = chosen.iter().filter(|c| *c != one).cloned().collect();
    if out.len() == chosen.len() {
        out.push(one.clone());
    }
    out
}

/// Removes a connection once that is said: its password, history and what was read of it go too.
pub fn remove_connection(id: &str, window: &mut Window, cx: &mut App) {
    let Some(connection) = config::find(id) else { return };
    let production = if connection.production { "It is a production connection. " } else { "" };
    let ask = crate::dialogs::Ask::new(format!("Remove {}?", connection.name), "Remove", crate::dialogs::Danger::GoneForGood)
        .told(format!("{production}Its password saved here and its history of statements go with it. Nothing changes on the server."));
    let id = connection.id;
    crate::dialogs::ask(window, cx, ask, move |window, cx| {
        config::remove(&id);
        crate::task::forget_in_panel(&id, cx);
        crate::db::guard::lock(&id);
        crate::db::password::delete(&id, cx).detach();
        crate::db::history::clear(Some(id.clone()));
        crate::db::schema_cache::forget(&id);
        let gone = id.clone();
        cx.background_spawn(async move { crate::db::table_tab::forget(&gone) }).detach();
        window.refresh();
    });
}

/// The connections, by name, production ones last and red, with a search over them: `then` with the one chosen.
/// Enter takes the first found, unless that is production: it takes the pointer. Those listed in other projects than
/// `task`'s are under a line that shows them, `all` at once.
pub fn choose_connection_dialog(title: &'static str, task: PathBuf, all: bool, then: Rc<dyn Fn(String, &mut Window, &mut App)>, window: &mut Window, cx: &mut App) {
    let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find by name or host"));
    window.subscribe(&search, cx, |_, event: &InputEvent, window, _| if matches!(event, InputEvent::Change) { window.refresh() }).detach();
    let focused = search.clone();
    let all = Rc::new(std::cell::Cell::new(all));
    window.open_dialog(cx, move |dialog, _, cx| {
        let (muted, bad) = (cx.theme().muted_foreground, crate::theme::signals(cx).bad);
        let words = search.read(cx).value().trim().to_lowercase();
        let hit = |c: &Connection| c.name.to_lowercase().contains(&words) || c.host.to_lowercase().contains(&words);
        let (mut found, mut others) = seen::parted(&task);
        found.retain(hit);
        others.retain(hit);
        let (all, here, more) = (all.clone(), found.len(), if all.get() { 0 } else { others.len() });
        if all.get() {
            found.extend(others);
        }
        let first = found.first().filter(|c| !c.production).map(|c| c.id.clone());
        let (enter, click, field) = (then.clone(), then.clone(), search.clone());
        dialog
            .title(title)
            .w(px(520.))
            .on_ok(move |_, window, cx| {
                if let Some(id) = first.clone() {
                    window.close_dialog(cx);
                    enter(id, window, cx);
                }
                false
            })
            .content(move |content, _, _| {
                let mut production = false;
                let mut rows: Vec<AnyElement> = Vec::new();
                for (ix, c) in found.iter().enumerate() {
                    if ix == here {
                        production = false;
                        rows.push(div().pt_2().px_2().text_xs().text_color(muted).child("FROM OTHER PROJECTS").into_any_element());
                    }
                    if c.production && !std::mem::replace(&mut production, true) {
                        rows.push(div().pt_2().px_2().text_xs().text_color(bad).child("PRODUCTION").into_any_element());
                    }
                    let (click, id) = (click.clone(), c.id.clone());
                    let about = format!("{} · {}@{}:{}{}", c.driver.name(), c.user, c.host, c.port, c.ssh.as_ref().map(|h| format!(" · through {}", h.host)).unwrap_or_default());
                    rows.push(
                        h_flex()
                            .id(("sql-which-row", ix))
                            .test_support()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|row| row.bg(muted.opacity(0.15)))
                            .child(div().size(px(8.)).flex_none().rounded_full().when_some(config::hue(c.color), |dot, color| dot.bg(color)))
                            .child(v_flex().flex_1().min_w_0().child(div().text_sm().when(c.production, |name| name.text_color(bad)).child(c.name.clone())).child(div().text_xs().text_color(muted).truncate().child(about)))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                click(id.clone(), window, cx);
                            })
                            .into_any_element(),
                    );
                }
                if more > 0 {
                    let all = all.clone();
                    rows.push(
                        div()
                            .id("sql-which-more")
                            .test_support()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .text_sm()
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(|row| row.bg(muted.opacity(0.15)))
                            .child(seen::more(more))
                            .on_click(move |_, window, _| {
                                all.set(true);
                                window.refresh();
                            })
                            .into_any_element(),
                    );
                }
                content.child(
                    v_flex()
                        .gap_2()
                        .child(Input::new(&field))
                        .child(v_flex().id("sql-which").h(px(380.)).overflow_y_scroll().gap_1().children(rows).when(found.is_empty() && more == 0, |list| list.child(div().px_2().text_sm().text_color(muted).child("No such connection")))),
                )
            })
    });
    focused.update(cx, |i, cx| i.focus(window, cx));
}
