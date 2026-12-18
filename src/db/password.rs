//! A connection's password, in the system's keyring. Asked for only when a
//! connection is made or saved: the keyring may show its own dialog, which
//! nobody expects at the start of the app or from a page of Settings.
//!
//! On Linux an item is named after its connection (`ideae: Stage`), which the
//! window library's own credentials cannot do: it calls all of them
//! `zed-github-account`. One saved that way moves over when next read.

use anyhow::Result;
use gpui_kit::{App, Task};

/// Whether a connection has a password kept, as the form says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// In the keyring, under this name.
    As(String),
    /// Told by the Secret Service alone (Linux); elsewhere it is not asked.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Nothing,
    /// This system's keyring is not asked without need.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Unknown,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Unavailable(String),
}

pub(crate) static ITEM: crate::keyring::Kind = crate::keyring::Kind { kind: "database-password", key: "connection", path: "mysql", user: "connection" };

fn label(name: &str) -> String {
    format!("{}: {name}", crate::state::APP_ID)
}

/// Debug builds only: runs without a keyring (tests, the headless driver).
fn stand_in() -> Option<String> {
    if cfg!(debug_assertions) { std::env::var("IDEAE_DB_PASSWORD").ok() } else { None }
}

/// What the system calls where it keeps them.
pub fn keyring_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "the macOS Keychain"
    } else if cfg!(windows) {
        "Windows Credential Manager"
    } else {
        "the system keyring"
    }
}

#[cfg(target_os = "linux")]
mod service {
    use anyhow::{Context as _, Result};
    use oo7::Keyring;

    use super::{ITEM, Kept, label};
    use crate::keyring::service as keyring;

    /// What the window library names every item it saves.
    const OLD_LABEL: &str = "zed-github-account";

    fn attributes(id: &str) -> [(&'static str, String); 3] {
        ITEM.attributes(id)
    }

    async fn old_item(keyring: &Keyring, id: &str) -> Result<Option<oo7::Item>> {
        for item in keyring.search_items(&[("url", ITEM.url(id))]).await? {
            if item.label().await.is_ok_and(|l| l == OLD_LABEL) {
                return Ok(Some(item));
            }
        }
        Ok(None)
    }

    pub async fn read(id: &str, name: &str) -> Result<Option<String>> {
        if let Some(password) = keyring::read(&ITEM, id).await? {
            return Ok(Some(password));
        }
        let keyring = keyring::open().await?;
        let Some(old) = old_item(&keyring, id).await? else { return Ok(None) };
        old.unlock().await?;
        let secret = old.secret().await?;
        let password = String::from_utf8_lossy(secret.as_bytes()).into_owned();
        keyring.create_item(&label(name), &attributes(id), password.as_str(), true).await?;
        // Gone only once the new one reads back the same.
        let moved = keyring.search_items(&attributes(id)).await?.into_iter().next().context("the moved password is not in the keyring")?;
        moved.unlock().await?;
        if moved.secret().await?.as_bytes() == secret.as_bytes() {
            old.delete().await?;
        }
        Ok(Some(password))
    }

    pub async fn write(id: &str, name: &str, password: &str) -> Result<()> {
        keyring::write(&ITEM, id, &label(name), password).await?;
        if let Some(old) = old_item(&keyring::open().await?, id).await? {
            old.delete().await?;
        }
        Ok(())
    }

    /// The connection was renamed: so is its item.
    pub async fn rename(id: &str, name: &str) -> Result<()> {
        let keyring = keyring::open().await?;
        for item in keyring.search_items(&attributes(id)).await? {
            item.set_label(&label(name)).await?;
        }
        Ok(())
    }

    pub async fn delete(id: &str) -> Result<()> {
        keyring::delete(&ITEM, id).await?;
        if let Some(old) = old_item(&keyring::open().await?, id).await? {
            old.delete().await?;
        }
        Ok(())
    }

    /// Looks without unlocking anything: a form opening asks nobody for a password.
    pub async fn kept(id: &str, name: &str) -> Kept {
        let found = async {
            let keyring = Keyring::new().await?;
            if let Some(item) = keyring.search_items(&attributes(id)).await?.into_iter().next() {
                return anyhow::Ok(Kept::As(item.label().await?));
            }
            Ok(if old_item(&keyring, id).await?.is_some() { Kept::As(label(name)) } else { Kept::Nothing })
        };
        found.await.unwrap_or_else(|e| Kept::Unavailable(e.to_string()))
    }
}

/// Whether a read may ask the user: their store's question, a KeePass file's master password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    /// For what they did: Run, Test, a connection opened.
    User,
    /// In the background (a schema for completions): nobody is asked, and a password that would ask is not read.
    Nobody,
}

/// A saved connection's password, whatever its lock: [`read_for`] to connect as the user. Kept by the user in a store
/// of their own, it is read from there, each time, its question asked.
pub fn read(id: &str, name: &str, cx: &App) -> Task<Result<Option<String>>> {
    match super::config::find(id).filter(|c| c.password_ref.is_some()) {
        Some(connection) => by_reference(&connection, Asks::User, cx),
        None => read_keyring(id, name, cx),
    }
}

/// Read by its reference. Once its store gave it, a password left in the keyring from before is not needed: gone.
fn by_reference(connection: &super::config::Connection, asks: Asks, cx: &App) -> Task<Result<Option<String>>> {
    let Some(reference) = connection.password_ref.clone() else { return read_keyring(&connection.id, &connection.name, cx) };
    let reading = refs::read(reference.clone(), asks, cx);
    let id = connection.id.clone();
    cx.spawn(async move |cx| {
        let read = reading.await;
        if read.is_ok() {
            cx.update(|cx| keyring_not_needed(&id, &reference, cx));
        }
        read
    })
}

/// The saved connection reads by `reference` and still has a password in the keyring from before: deleted.
fn keyring_not_needed(id: &str, reference: &str, cx: &mut App) {
    let Some(connection) = super::config::find(id) else { return };
    if !connection.keyring_left || connection.password_ref.as_deref().map(str::trim) != Some(reference.trim()) {
        return;
    }
    let deleting = delete(id, cx);
    let id = id.to_string();
    cx.background_executor().spawn(async move {
        if deleting.await.is_ok() {
            super::config::keyring_emptied(&id);
        }
    })
    .detach();
}

/// The password kept for a connection in the system's keyring.
fn read_keyring(id: &str, name: &str, cx: &App) -> Task<Result<Option<String>>> {
    if let Some(password) = stand_in() {
        return Task::ready(Ok(Some(password)));
    }
    #[cfg(target_os = "linux")]
    {
        let (id, name) = (id.to_string(), name.to_string());
        cx.background_executor().spawn(async move { service::read(&id, &name).await })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = name;
        ITEM.read(id, cx)
    }
}

/// Why a password was not read, in words: the lock's and a store's as they are, the keyring's said to be its.
pub fn told(e: &anyhow::Error) -> String {
    let said = e.to_string();
    if said == super::guard::LOCKED || ["1Password", "KeePass", "Not read"].iter().any(|store| said.starts_with(store)) { said } else { format!("The keyring: {said}") }
}

/// A connection's password to connect with: a production one only while unlocked. One in a store of the user's is
/// read by the reference `connection` has, a form's not saved yet too, its store's question asked.
pub fn read_for(connection: &super::config::Connection, cx: &App) -> Task<Result<Option<String>>> {
    read_asking(connection, Asks::User, cx)
}

/// The same in the background: nobody is asked, and a password its store would ask for first is not read.
pub fn read_unasked_for(connection: &super::config::Connection, cx: &App) -> Task<Result<Option<String>>> {
    read_asking(connection, Asks::Nobody, cx)
}

fn read_asking(connection: &super::config::Connection, asks: Asks, cx: &App) -> Task<Result<Option<String>>> {
    if let Err(locked) = super::guard::may_run(connection) {
        return Task::ready(Err(anyhow::anyhow!(locked)));
    }
    by_reference(connection, asks, cx)
}

/// Whether reading its password now would ask the user: 1Password's does (its app's question), a KeePass file's
/// while the file is not open. No store is asked.
pub fn would_ask(connection: &super::config::Connection) -> bool {
    use super::secret_ref::{Kdbx, Store, check, unlocked};
    let Some(reference) = connection.password_ref.as_deref() else { return false };
    match check(reference) {
        Ok(Store::OnePassword) => true,
        Ok(Store::KeePass) => Kdbx::parse(reference).is_none_or(|k| !unlocked::is_open(&k.file)),
        Err(_) => false,
    }
}

pub fn write(id: &str, name: &str, password: &str, cx: &App) -> Task<Result<()>> {
    if stand_in().is_some() {
        return Task::ready(Ok(()));
    }
    #[cfg(target_os = "linux")]
    {
        let (id, name, password) = (id.to_string(), name.to_string(), password.to_string());
        cx.background_executor().spawn(async move { service::write(&id, &name, &password).await })
    }
    #[cfg(not(target_os = "linux"))]
    {
        ITEM.write(id, &label(name), password, cx)
    }
}

/// After the connection's name changed, with its password left as it was.
pub fn rename(id: &str, name: &str, cx: &App) -> Task<Result<()>> {
    if stand_in().is_some() {
        return Task::ready(Ok(()));
    }
    #[cfg(target_os = "linux")]
    {
        let (id, name) = (id.to_string(), name.to_string());
        cx.background_executor().spawn(async move { service::rename(&id, &name).await })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (id, name, cx);
        Task::ready(Ok(()))
    }
}

pub fn delete(id: &str, cx: &App) -> Task<Result<()>> {
    if stand_in().is_some() {
        return Task::ready(Ok(()));
    }
    #[cfg(target_os = "linux")]
    {
        let id = id.to_string();
        cx.background_executor().spawn(async move { service::delete(&id).await })
    }
    #[cfg(not(target_os = "linux"))]
    {
        ITEM.delete(id, cx)
    }
}

/// For the form: whether there is one, and under what name.
pub fn kept(id: &str, name: &str, cx: &App) -> Task<Kept> {
    if stand_in().is_some() {
        return Task::ready(Kept::As(label(name)));
    }
    #[cfg(target_os = "linux")]
    {
        let (id, name) = (id.to_string(), name.to_string());
        cx.background_executor().spawn(async move { service::kept(&id, &name).await })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (id, name, cx);
        Task::ready(Kept::Unknown)
    }
}

/// A KeePass file's master password the user gave, and how long the file stays open with it (`unlocked::MINUTES`).
pub struct Given {
    pub master: zeroize::Zeroizing<String>,
    pub keep: u32,
}

/// How a KeePass file's master password is asked of the user, for the passwords of the connections waiting for it
/// (how many, which grows while it is asked): the window's dialog (`task::ask_master_password`), set at the start.
/// None: not given.
pub type AskMaster = fn(std::path::PathBuf, std::rc::Rc<std::cell::Cell<usize>>, &mut App) -> futures::channel::oneshot::Receiver<Option<Given>>;

static ASK_MASTER: std::sync::OnceLock<AskMaster> = std::sync::OnceLock::new();

/// Sets how master passwords are asked: once, at the start.
pub fn ask_master_with(ask: AskMaster) {
    let _ = ASK_MASTER.set(ask);
}

/// Reads by reference. 1Password's: one call of its CLI at a time, the references asked meanwhile all in the next
/// (an agent's query on many connections: one question of its app); one already in the call going joins it. A
/// KeePass file's: its entries read a batch at a time with its master password, held (`unlocked`) or asked once;
/// while it is asked, every read of that file waits for the same answer: one question a file, never two.
mod refs {
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, HashSet};
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::time::Duration;

    use anyhow::Result;
    use futures::channel::oneshot;
    use gpui_kit::{App, AsyncApp, Task};
    use zeroize::Zeroizing;

    use super::{Asks, Given};
    use crate::db::secret_ref::{self, Kdbx, NotOpened, Store, unlocked};

    type Answer = oneshot::Sender<Result<String, String>>;

    /// 1Password's: the references of the call going now and of the next, each with who waits for it.
    #[derive(Default)]
    struct OnePassword {
        now: Vec<(String, Vec<Answer>)>,
        next: Vec<(String, Vec<Answer>)>,
        busy: bool,
    }

    /// A read waiting for its KeePass file.
    struct Waiting {
        reference: String,
        entry: String,
        asks: Asks,
        answer: Answer,
    }

    /// A KeePass file being read: who waits, and while its master password is asked, for how many connections.
    #[derive(Default)]
    struct File {
        waiting: Vec<Waiting>,
        asked: Rc<Cell<usize>>,
    }

    #[derive(Default)]
    struct Reads {
        op: OnePassword,
        files: HashMap<PathBuf, File>,
    }

    thread_local! {
        static READS: RefCell<Reads> = RefCell::default();
        /// Whether files left open for a time are watched for its end.
        static WATCHING: Cell<bool> = const { Cell::new(false) };
    }

    /// Debug builds only: a KeePass file's master password without asking (the headless driver).
    fn master_stand_in() -> Option<String> {
        if cfg!(debug_assertions) { std::env::var("IDEAE_KDBX_MASTER").ok() } else { None }
    }

    pub fn read(reference: String, asks: Asks, cx: &App) -> Task<Result<Option<String>>> {
        let (answer, answered) = oneshot::channel();
        let reference = reference.trim().to_string();
        match secret_ref::check(&reference) {
            Err(e) => return Task::ready(Err(anyhow::anyhow!(e))),
            Ok(Store::OnePassword) if asks == Asks::Nobody => return Task::ready(Err(anyhow::anyhow!("1Password: not read, for its app would ask; it is read when you connect"))),
            Ok(Store::OnePassword) => one_password(reference, answer, cx),
            Ok(Store::KeePass) => {
                let Some(Kdbx { file, entry }) = Kdbx::parse(&reference) else { return Task::ready(Err(anyhow::anyhow!("Not read: {reference}"))) };
                if let Err(locked) = keepass(file, Waiting { reference, entry, asks, answer }, cx) {
                    return Task::ready(Err(anyhow::anyhow!(locked)));
                }
            }
        }
        cx.background_executor().spawn(async move {
            match answered.await {
                Ok(Ok(password)) => Ok(Some(password)),
                Ok(Err(e)) => Err(anyhow::anyhow!(e)),
                Err(_) => Err(anyhow::anyhow!("Not read: the app was closing")),
            }
        })
    }

    fn one_password(reference: String, answer: Answer, cx: &App) {
        let start = READS.with(|reads| {
            let mut reads = reads.borrow_mut();
            let op = &mut reads.op;
            match op.now.iter_mut().chain(op.next.iter_mut()).find(|(r, _)| *r == reference) {
                Some((_, waiting)) => waiting.push(answer),
                None => op.next.push((reference, vec![answer])),
            }
            !std::mem::replace(&mut op.busy, true)
        });
        if !start {
            return;
        }
        cx.spawn(async move |_| {
            // Those asked at the same moment are all in `next` by the time this runs.
            while let Some(references) = READS.with(|reads| {
                let mut reads = reads.borrow_mut();
                let op = &mut reads.op;
                op.now = std::mem::take(&mut op.next);
                op.busy = !op.now.is_empty();
                op.busy.then(|| op.now.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>())
            }) {
                // Blocks while 1Password answers (its app may ask first): on a thread of its own.
                let read = crate::procs::on_thread(move || secret_ref::read_onepassword(&references)).await;
                let now = READS.with(|reads| std::mem::take(&mut reads.borrow_mut().op.now));
                for ((_, waiting), value) in now.into_iter().zip(read) {
                    for answer in waiting {
                        let _ = answer.send(value.clone());
                    }
                }
            }
        })
        .detach();
    }

    /// How many connections these are: one read twice counts once.
    fn connections(waiting: &[Waiting]) -> usize {
        waiting.iter().map(|w| w.reference.as_str()).collect::<HashSet<_>>().len()
    }

    fn not_open(file: &Path) -> String {
        format!("KeePass: {} is not open: its master password is asked when you connect", Kdbx::file_name(file))
    }

    /// Waits for its file; Err, not read, when it would ask and may not.
    fn keepass(file: PathBuf, waiting: Waiting, cx: &App) -> Result<(), String> {
        let (start, asking) = READS.with(|reads| {
            let mut reads = reads.borrow_mut();
            let asking = reads.files.get(&file).is_some_and(|f| f.asked.get() > 0);
            if waiting.asks == Asks::Nobody && !asking && !unlocked::is_open(&file) {
                return Err(not_open(&file));
            }
            let start = !reads.files.contains_key(&file);
            let f = reads.files.entry(file.clone()).or_default();
            f.waiting.push(waiting);
            if asking {
                f.asked.set(connections(&f.waiting));
            }
            Ok((start, asking))
        })?;
        if asking {
            // The question open says how many wait for it.
            cx.spawn(async move |cx| cx.update(|cx| cx.refresh_windows())).detach();
        }
        if start {
            cx.spawn(async move |cx| read_file(file, cx).await).detach();
        }
        Ok(())
    }

    /// Those waiting for `file`, all of them taken.
    fn take(file: &Path) -> Vec<Waiting> {
        READS.with(|reads| reads.borrow_mut().files.get_mut(file).map(|f| std::mem::take(&mut f.waiting)).unwrap_or_default())
    }

    /// Reads `file`'s entries for those who wait, a batch at a time, until none is left.
    async fn read_file(file: PathBuf, cx: &mut AsyncApp) {
        let name = Kdbx::file_name(&file);
        // Given in this run: who comes while the file is read is read with it too; then it is let go.
        let mut given: Option<Zeroizing<String>> = None;
        loop {
            let waiting = READS.with(|reads| {
                let mut reads = reads.borrow_mut();
                if reads.files.get(&file).is_none_or(|f| f.waiting.is_empty()) {
                    reads.files.remove(&file);
                    return None;
                }
                let f = &reads.files[&file];
                Some((f.waiting.iter().any(|w| w.asks == Asks::User), connections(&f.waiting), f.asked.clone()))
            });
            let Some((user, n, asked)) = waiting else { return };
            // Its own: held while the file is open, or given in this run.
            let mut master = unlocked::master(&file).map(|m| (m, true)).or_else(|| given.clone().map(|m| (m, false)));
            let mut keep = unlocked::EACH_TIME;
            if master.is_none() && user {
                asked.set(n);
                let answer = ask(file.clone(), asked.clone(), cx).await;
                asked.set(0);
                let Some(answer) = answer else {
                    for w in take(&file) {
                        let _ = w.answer.send(Err(format!("Not read: the master password of {name} was not given")));
                    }
                    continue;
                };
                keep = answer.keep;
                master = Some((answer.master, false));
            }
            let batch = take(&file);
            let Some((master, held)) = master else {
                // None of them may ask, and the file is not open.
                for w in batch {
                    let _ = w.answer.send(Err(not_open(&file)));
                }
                continue;
            };
            let entries: Vec<String> = batch.iter().map(|w| w.entry.clone()).collect();
            let (from, with) = (file.clone(), master.clone());
            // Blocks while the file is opened (its key derivation may take a second): on a thread of its own.
            let read = crate::procs::on_thread(move || secret_ref::read_keepass(&from, &with, &entries)).await;
            match read {
                Ok(values) => {
                    if !held && unlocked::hold(&file, &master, keep) {
                        cx.update(|cx| {
                            watch_time_up(cx);
                            cx.refresh_windows();
                        });
                    }
                    given = Some(master);
                    for (w, value) in batch.into_iter().zip(values) {
                        let _ = w.answer.send(value);
                    }
                }
                Err(not) => {
                    if let NotOpened::WrongMaster(_) = not {
                        given = None;
                        // Changed in KeePass since it was given: asked again the next time.
                        if held {
                            unlocked::lock(&file);
                            cx.update(|cx| cx.refresh_windows());
                        }
                    }
                    for w in batch {
                        let _ = w.answer.send(Err(not.said().to_string()));
                    }
                }
            }
        }
    }

    async fn ask(file: PathBuf, asked: Rc<Cell<usize>>, cx: &mut AsyncApp) -> Option<Given> {
        if let Some(master) = master_stand_in() {
            return Some(Given { master: Zeroizing::new(master), keep: unlocked::EACH_TIME });
        }
        let ask = *super::ASK_MASTER.get()?;
        let asking = cx.update(|cx| ask(file, asked, cx));
        asking.await.ok().flatten()
    }

    /// While files are open for a time: each let go when its time is up, its master password with it, and the
    /// windows told. The timer stands still while the machine sleeps: it looks again often, and `unlocked` asks the
    /// wall clock.
    fn watch_time_up(cx: &mut App) {
        if WATCHING.with(|w| w.replace(true)) {
            return;
        }
        cx.spawn(async move |cx| {
            let mut shown = unlocked::files();
            while let Some(left) = unlocked::left() {
                cx.background_executor().timer(left.min(Duration::from_secs(20)) + Duration::from_millis(200)).await;
                let now = unlocked::files();
                if now != shown {
                    shown = now;
                    cx.update(|cx| cx.refresh_windows());
                }
            }
            WATCHING.with(|w| w.set(false));
            cx.update(|cx| cx.refresh_windows());
        })
        .detach();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::{
        future::Future,
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
        thread::Thread,
    };

    use super::*;

    struct Unpark(Thread);

    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    fn block_on<T>(future: impl Future<Output = T>) -> T {
        let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
        let mut context = Context::from_waker(&waker);
        let mut future = pin!(future);
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(value) => return value,
                Poll::Pending => std::thread::park(),
            }
        }
    }

    /// Only in a private keyring: `IDEAE_PRIVATE_KEYRING` is set by what started one.
    #[test]
    #[ignore]
    fn a_password_is_kept_under_its_connection_s_name() {
        if std::env::var_os("IDEAE_PRIVATE_KEYRING").is_none() {
            return eprintln!("no private keyring: skipped");
        }
        block_on(async {
            let id = "keyring-test";
            assert_eq!(service::kept(id, "Stage").await, Kept::Nothing);
            service::write(id, "Stage", "first").await.unwrap();
            assert_eq!(service::kept(id, "Stage").await, Kept::As(label("Stage")));
            assert_eq!(service::read(id, "Stage").await.unwrap().as_deref(), Some("first"));
            service::write(id, "Stage", "second").await.unwrap();
            assert_eq!(service::read(id, "Stage").await.unwrap().as_deref(), Some("second"), "replaced, not added");
            service::rename(id, "Production").await.unwrap();
            assert_eq!(service::kept(id, "Production").await, Kept::As(label("Production")));
            assert_eq!(service::read(id, "Production").await.unwrap().as_deref(), Some("second"));
            service::delete(id).await.unwrap();
            assert_eq!(service::kept(id, "Production").await, Kept::Nothing);

            // One saved the old way moves over when read, and only then is the old one gone.
            let keyring = oo7::Keyring::new().await.unwrap();
            keyring.unlock().await.unwrap();
            let old = "old-way";
            keyring.create_item("zed-github-account", &[("url", ITEM.url(old)), ("username", "connection".to_string())], "kept", true).await.unwrap();
            assert_eq!(service::read(old, "Moved").await.unwrap().as_deref(), Some("kept"));
            assert_eq!(service::kept(old, "Moved").await, Kept::As(label("Moved")));
            assert!(keyring.search_items(&[("url", ITEM.url(old))]).await.unwrap().is_empty(), "the old item is gone");
            assert_eq!(service::read(old, "Moved").await.unwrap().as_deref(), Some("kept"));
            service::delete(old).await.unwrap();
        });
    }
}
