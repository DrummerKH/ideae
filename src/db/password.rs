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

/// A saved connection's password, whatever its lock: [`read_for`] to connect as the user. Kept by the user in a store
/// of their own, it is read from there, each time.
pub fn read(id: &str, name: &str, cx: &App) -> Task<Result<Option<String>>> {
    match super::config::find(id).and_then(|c| c.password_ref) {
        Some(reference) => refs::read(reference, cx),
        None => read_keyring(id, name, cx),
    }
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
/// read by the reference `connection` has, a form's not saved yet too.
pub fn read_for(connection: &super::config::Connection, cx: &App) -> Task<Result<Option<String>>> {
    if let Err(locked) = super::guard::may_run(connection) {
        return Task::ready(Err(anyhow::anyhow!(locked)));
    }
    match connection.password_ref.clone() {
        Some(reference) => refs::read(reference, cx),
        None => read_keyring(&connection.id, &connection.name, cx),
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

/// How a KeePass file's master password is asked of the user, for the passwords of so many connections read from it
/// now: the window's dialog (`task::ask_master_password`), set at the start. None: not given.
pub type AskMaster = fn(std::path::PathBuf, usize, &mut App) -> futures::channel::oneshot::Receiver<Option<String>>;

static ASK_MASTER: std::sync::OnceLock<AskMaster> = std::sync::OnceLock::new();

/// Sets how master passwords are asked: once, at the start.
pub fn ask_master_with(ask: AskMaster) {
    let _ = ASK_MASTER.set(ask);
}

/// References read at the same moment (an agent's query on many connections), read together: 1Password's in one
/// call of its CLI, so its question comes once; each KeePass file's master password asked once. Nothing is kept: the
/// next read asks again.
mod refs {
    use std::cell::RefCell;

    use anyhow::Result;
    use futures::channel::oneshot;
    use gpui_kit::{App, Task};

    /// Those that join the read about to start.
    #[derive(Default)]
    struct Batch {
        references: Vec<String>,
        waiting: Vec<oneshot::Sender<Result<String, String>>>,
    }

    thread_local! {
        static BATCH: RefCell<Option<Batch>> = const { RefCell::new(None) };
    }

    /// Debug builds only: a KeePass file's master password without asking (tests, the headless driver).
    fn master_stand_in() -> Option<String> {
        if cfg!(debug_assertions) { std::env::var("IDEAE_KDBX_MASTER").ok() } else { None }
    }

    /// How long reads asked together are gathered before they go.
    const GATHER: std::time::Duration = std::time::Duration::from_millis(20);

    pub fn read(reference: String, cx: &App) -> Task<Result<Option<String>>> {
        let (tx, rx) = oneshot::channel();
        let first = BATCH.with(|batch| {
            let mut batch = batch.borrow_mut();
            let first = batch.is_none();
            let batch = batch.get_or_insert_with(Batch::default);
            batch.references.push(reference);
            batch.waiting.push(tx);
            first
        });
        if first {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(GATHER).await;
                let Some(Batch { references, waiting }) = BATCH.with(|batch| batch.borrow_mut().take()) else { return };
                // Each KeePass file's master password, asked once for all its entries read now; given only to this read.
                let mut masters = std::collections::HashMap::new();
                for (file, n) in crate::db::secret_ref::kdbx_files(&references) {
                    let given = match (master_stand_in(), super::ASK_MASTER.get()) {
                        (Some(master), _) => Some(master),
                        (None, Some(ask)) => {
                            let asked = cx.update(|cx| ask(file.clone(), n, cx));
                            asked.await.ok().flatten()
                        }
                        (None, None) => None,
                    };
                    if let Some(master) = given {
                        masters.insert(file, master);
                    }
                }
                // Blocks while a store answers (1Password may ask first): on a thread of its own.
                let read = crate::procs::on_thread(move || crate::db::secret_ref::read_all(&references, &masters)).await;
                for (tx, value) in waiting.into_iter().zip(read) {
                    let _ = tx.send(value);
                }
            })
            .detach();
        }
        cx.background_executor().spawn(async move {
            match rx.await {
                Ok(Ok(password)) => Ok(Some(password)),
                Ok(Err(e)) => Err(anyhow::anyhow!(e)),
                Err(_) => Err(anyhow::anyhow!("Not read: the app was closing")),
            }
        })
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
