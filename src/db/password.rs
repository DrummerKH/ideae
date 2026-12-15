//! A connection's password, in the system's keyring. Asked for only when a
//! connection is made or saved: the keyring may show its own dialog, which
//! nobody expects at the start of the app or from a page of Settings.
//!
//! On Linux an item is named after its connection (`ideae: Stage`), which the
//! window library's own credentials cannot do: it calls all of them
//! `zed-github-account`. One saved that way moves over when next read.
//!
//! On macOS two items hold them all, production's and the others' (`vault`):
//! the Keychain asks a build of ideae once for each item it reads, not once
//! for each connection.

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

/// A connection's password, whatever its lock: [`read_for`] to connect as the user.
pub fn read(id: &str, name: &str, cx: &App) -> Task<Result<Option<String>>> {
    if let Some(password) = stand_in() {
        return Task::ready(Ok(Some(password)));
    }
    #[cfg(target_os = "macos")]
    {
        let _ = name;
        // Its item is the one of the profile it was saved with, not of a form's change not yet saved.
        let known: Vec<(String, bool)> = super::config::list().into_iter().map(|c| (c.id, c.production)).collect();
        let production = known.iter().any(|(known, production)| known == id && *production);
        let (vaults, id) = (keychain::vaults(cx), id.to_string());
        cx.spawn(async move |_| vaults.read(&id, production, &known).await.map_err(|e| anyhow::anyhow!(e)))
    }
    #[cfg(target_os = "linux")]
    {
        let (id, name) = (id.to_string(), name.to_string());
        cx.background_executor().spawn(async move { service::read(&id, &name).await })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = name;
        ITEM.read(id, cx)
    }
}

/// Why a password was not read, in words: a production one locked as it says; macOS's codes for a question of its
/// Keychain declined or cancelled (a build signed anew is asked again), what to do.
pub fn told(e: &anyhow::Error) -> String {
    let said = e.to_string();
    if said == super::guard::LOCKED {
        said
    } else if said.contains("-25293") {
        format!("macOS did not let ideae read this password from {}: its question was answered Deny, or your login password was not taken. Open it again to be asked again, and choose Always Allow.", keyring_name())
    } else if said.contains("-128") || said.contains("access was cancelled") {
        format!("The question of {} was cancelled. Open it again to be asked again, and choose Always Allow.", keyring_name())
    } else {
        format!("The keyring: {said}")
    }
}

/// A connection's password to connect with: a production one only while unlocked.
pub fn read_for(connection: &super::config::Connection, cx: &App) -> Task<Result<Option<String>>> {
    if let Err(locked) = super::guard::may_run(connection) {
        return Task::ready(Err(anyhow::anyhow!(locked)));
    }
    read(&connection.id, &connection.name, cx)
}

/// `production`: of which item it is on macOS.
pub fn write(id: &str, name: &str, production: bool, password: &str, cx: &App) -> Task<Result<()>> {
    if stand_in().is_some() {
        return Task::ready(Ok(()));
    }
    #[cfg(target_os = "macos")]
    {
        let _ = name;
        let (vaults, id, password) = (keychain::vaults(cx), id.to_string(), password.to_string());
        cx.spawn(async move |_| vaults.write(&id, production, &password).await.map_err(|e| anyhow::anyhow!(e)))
    }
    #[cfg(target_os = "linux")]
    {
        let _ = production;
        let (id, name, password) = (id.to_string(), name.to_string(), password.to_string());
        cx.background_executor().spawn(async move { service::write(&id, &name, &password).await })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = production;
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

/// After the connection was made production, or not, with its password left as it was: on macOS it goes to the item
/// of that profile, where it is read.
pub fn profile(id: &str, production: bool, cx: &App) -> Task<Result<()>> {
    if stand_in().is_some() {
        return Task::ready(Ok(()));
    }
    #[cfg(target_os = "macos")]
    {
        let (vaults, id) = (keychain::vaults(cx), id.to_string());
        cx.spawn(async move |_| vaults.profile(&id, production).await.map_err(|e| anyhow::anyhow!(e)))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (id, production, cx);
        Task::ready(Ok(()))
    }
}

pub fn delete(id: &str, cx: &App) -> Task<Result<()>> {
    if stand_in().is_some() {
        return Task::ready(Ok(()));
    }
    #[cfg(target_os = "macos")]
    {
        let (vaults, id) = (keychain::vaults(cx), id.to_string());
        cx.spawn(async move |_| vaults.delete(&id).await.map_err(|e| anyhow::anyhow!(e)))
    }
    #[cfg(target_os = "linux")]
    {
        let id = id.to_string();
        cx.background_executor().spawn(async move { service::delete(&id).await })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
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

/// The Keychain as the vault reads it: the window library's credentials.
#[cfg(target_os = "macos")]
mod keychain {
    use std::rc::Rc;

    use futures::{FutureExt as _, future::LocalBoxFuture};
    use gpui_kit::{App, AsyncApp};

    use super::vault::{Store, Vaults};

    pub struct AppStore(AsyncApp);

    impl Store for AppStore {
        fn read(&self, url: &str) -> LocalBoxFuture<'static, Result<Option<Vec<u8>>, String>> {
            let task = self.0.update(|cx| cx.read_credentials(url));
            async move { task.await.map(|found| found.map(|(_, bytes)| bytes)).map_err(|e| e.to_string()) }.boxed_local()
        }

        fn write(&self, url: &str, bytes: Vec<u8>) -> LocalBoxFuture<'static, Result<(), String>> {
            let task = self.0.update(|cx| cx.write_credentials(url, "connections", &bytes));
            async move { task.await.map_err(|e| e.to_string()) }.boxed_local()
        }

        fn delete(&self, url: &str) -> LocalBoxFuture<'static, Result<(), String>> {
            let task = self.0.update(|cx| cx.delete_credentials(url));
            async move { task.await.map_err(|e| e.to_string()) }.boxed_local()
        }
    }

    thread_local! {
        static VAULTS: std::cell::OnceCell<Rc<Vaults<AppStore>>> = const { std::cell::OnceCell::new() };
    }

    /// The window's vaults: on its thread, as its credentials are.
    pub fn vaults(cx: &App) -> Rc<Vaults<AppStore>> {
        VAULTS.with(|vaults| vaults.get_or_init(|| Rc::new(Vaults::new(AppStore(cx.to_async()), crate::state::APP_ID))).clone())
    }
}

/// Every connection's password in two items of a keychain, production's and the others', each a JSON map of the
/// connection's id to its password: a keychain that asks a program once for each item it reads asks once for many
/// connections. Nothing is kept in memory: reads under way at once share one read, the next reads again. A change
/// reads its item afresh and writes it whole, one change of an item at a time. A read looks in its connection's
/// item alone; a connection made production, or not, takes its password over when saved (`profile`). The items of
/// before (one a connection) move in, all at once, the first time a password is missing.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod vault {
    use std::{
        cell::{Cell, RefCell},
        collections::BTreeMap,
        rc::Rc,
    };

    use futures::{
        FutureExt as _,
        future::{LocalBoxFuture, Shared, WeakShared},
        lock::{Mutex, MutexGuard},
    };

    pub trait Store {
        fn read(&self, url: &str) -> LocalBoxFuture<'static, Result<Option<Vec<u8>>, String>>;
        fn write(&self, url: &str, bytes: Vec<u8>) -> LocalBoxFuture<'static, Result<(), String>>;
        fn delete(&self, url: &str) -> LocalBoxFuture<'static, Result<(), String>>;
    }

    type Map = BTreeMap<String, String>;
    type Reading = LocalBoxFuture<'static, Result<Map, String>>;
    /// The items of before moving in: whether they could be written, and why not.
    type Move = Shared<LocalBoxFuture<'static, Result<(), String>>>;

    #[derive(Default)]
    struct Item {
        /// One change of it at a time.
        changing: Mutex<()>,
        /// A read under way, which a read now shares while anyone waits for it, and its number.
        reading: RefCell<Option<(u64, WeakShared<Reading>)>>,
        reads: Cell<u64>,
    }

    /// The items of before, moving in.
    #[derive(Default)]
    struct Moving {
        /// All of them tried in this run.
        tried: bool,
        /// Those that could not be read, by connection, and why: tried again when that one is missing.
        refused: BTreeMap<String, String>,
        /// The move under way, which a read that misses meanwhile waits for, and goes on with if the read that began
        /// it went away.
        under_way: Option<Move>,
    }

    pub struct Vaults<S: Store> {
        store: S,
        app: String,
        production: Item,
        others: Item,
        moving: RefCell<Moving>,
    }

    impl<S: Store + 'static> Vaults<S> {
        pub fn new(store: S, app: &str) -> Self {
            Self { store, app: app.to_string(), production: Item::default(), others: Item::default(), moving: Default::default() }
        }

        fn url(&self, production: bool) -> String {
            format!("{}://mysql-passwords/{}", self.app, if production { "production" } else { "others" })
        }

        /// A connection's item of before.
        fn old_url(&self, id: &str) -> String {
            format!("{}://mysql/{id}", self.app)
        }

        fn item(&self, production: bool) -> &Item {
            if production { &self.production } else { &self.others }
        }

        /// Both items held, always production's first: two that hold both wait for each other, never deadlock.
        async fn both(&self) -> (MutexGuard<'_, ()>, MutexGuard<'_, ()>) {
            let first = self.production.changing.lock().await;
            (first, self.others.changing.lock().await)
        }

        fn parse(found: Option<Vec<u8>>) -> Result<Map, String> {
            match found {
                None => Ok(Map::new()),
                Some(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("the passwords' item is not readable: {e}")),
            }
        }

        async fn put(&self, production: bool, map: &Map) -> Result<(), String> {
            let bytes = serde_json::to_vec(map).map_err(|e| e.to_string())?;
            let written = self.store.write(&self.url(production), bytes).await;
            // A read begun before is not shared by those that come after.
            *self.item(production).reading.borrow_mut() = None;
            written
        }

        /// The item's map, read once for all who ask while it is read.
        async fn map(&self, production: bool) -> Result<Map, String> {
            let item = self.item(production);
            let (number, reading) = {
                let mut slot = item.reading.borrow_mut();
                // One whose readers all went away is gone with them, not found later with what it read then.
                match slot.as_ref().and_then(|(number, weak)| Some((*number, weak.upgrade()?))) {
                    Some(shared) => shared,
                    None => {
                        let number = item.reads.get() + 1;
                        item.reads.set(number);
                        let shared = self.store.read(&self.url(production)).map(|found| found.and_then(Self::parse)).boxed_local().shared();
                        *slot = shared.downgrade().map(|weak| (number, weak));
                        (number, shared)
                    }
                }
            };
            let map = reading.await;
            // Read: the next one reads again, nothing is kept.
            let mut slot = item.reading.borrow_mut();
            if slot.as_ref().is_some_and(|(n, _)| *n == number) {
                *slot = None;
            }
            map
        }

        /// Changes an item: read afresh, `change` told its map, written whole when it says it changed.
        async fn change(&self, production: bool, change: impl FnOnce(&mut Map) -> bool) -> Result<(), String> {
            let _one = self.item(production).changing.lock().await;
            let mut map = Self::parse(self.store.read(&self.url(production)).await?)?;
            if change(&mut map) {
                self.put(production, &map).await?;
            }
            Ok(())
        }

        /// A connection's password, in the item of its profile; `known`: every connection, with whether it is
        /// production, for the items of before to move in at once.
        pub async fn read(self: &Rc<Self>, id: &str, production: bool, known: &[(String, bool)]) -> Result<Option<String>, String> {
            if let Some(password) = self.map(production).await?.get(id) {
                return Ok(Some(password.clone()));
            }
            let refused = self.move_in(id, known).await?;
            if let Some(password) = self.map(production).await?.get(id) {
                return Ok(Some(password.clone()));
            }
            refused.map_or(Ok(None), Err)
        }

        /// The items of before, moved in at a miss: all of them the first time in a run, later the missing one's
        /// alone if it could not be read. A read that misses while they move waits for that move and takes what
        /// it came to. Why this one's could not be read, if so.
        async fn move_in(self: &Rc<Self>, id: &str, known: &[(String, bool)]) -> Result<Option<String>, String> {
            let under_way = self.moving.borrow().under_way.clone();
            let moving = match under_way {
                Some(moving) => moving,
                None => {
                    let of: Vec<(String, bool)> = {
                        let moving = self.moving.borrow();
                        if moving.tried { known.iter().filter(|(of, _)| of == id && moving.refused.contains_key(id)).cloned().collect() } else { known.to_vec() }
                    };
                    if of.is_empty() {
                        return Ok(self.moving.borrow().refused.get(id).cloned());
                    }
                    self.start_move(of)
                }
            };
            moving.await?;
            Ok(self.moving.borrow().refused.get(id).cloned())
        }

        fn start_move(self: &Rc<Self>, of: Vec<(String, bool)>) -> Move {
            let this = self.clone();
            let moving = async move {
                let outcome = this.move_old(&of).await;
                let mut moving = this.moving.borrow_mut();
                moving.under_way = None;
                let refused = outcome?;
                moving.tried = true;
                for (tried, _) in &of {
                    moving.refused.remove(tried);
                }
                moving.refused.extend(refused);
                Ok(())
            }
            .boxed_local()
            .shared();
            self.moving.borrow_mut().under_way = Some(moving.clone());
            moving
        }

        /// The items of before into the two: each read (asked for, once ever), each item written once, the old ones
        /// then deleted. A password already in its item stays (written since). Those that could not be read, and why.
        async fn move_old(&self, of: &[(String, bool)]) -> Result<BTreeMap<String, String>, String> {
            let (mut found, mut refused) = (Vec::new(), BTreeMap::new());
            for (id, production) in of {
                match self.store.read(&self.old_url(id)).await {
                    Ok(Some(bytes)) => found.push((id.clone(), *production, String::from_utf8_lossy(&bytes).into_owned())),
                    Ok(None) => {}
                    Err(e) => {
                        refused.insert(id.clone(), e);
                    }
                }
            }
            for production in [true, false] {
                let of: Vec<&(String, bool, String)> = found.iter().filter(|(_, p, _)| *p == production).collect();
                if of.is_empty() {
                    continue;
                }
                self.change(production, |map| {
                    for (id, _, password) in &of {
                        map.entry(id.clone()).or_insert_with(|| password.clone());
                    }
                    true
                })
                .await?;
            }
            for (id, _, _) in &found {
                let _ = self.store.delete(&self.old_url(id)).await;
            }
            Ok(refused)
        }

        /// Into the item of its profile, out of the other: both held, so no move of it comes between.
        pub async fn write(&self, id: &str, production: bool, password: &str) -> Result<(), String> {
            let _both = self.both().await;
            let mut map = Self::parse(self.store.read(&self.url(production)).await?)?;
            if map.insert(id.to_string(), password.to_string()).as_deref() != Some(password) {
                self.put(production, &map).await?;
            }
            // Not left in the other item, nor in one of before; saved all the same when they cannot be read.
            if let Ok(mut other) = self.store.read(&self.url(!production)).await.and_then(Self::parse)
                && other.remove(id).is_some()
            {
                let _ = self.put(!production, &other).await;
            }
            let _ = self.store.delete(&self.old_url(id)).await;
            Ok(())
        }

        /// Its connection made production, or not, its password not typed again: into that item, out of the other.
        pub async fn profile(&self, id: &str, production: bool) -> Result<(), String> {
            let _both = self.both().await;
            let mut source = Self::parse(self.store.read(&self.url(!production)).await?)?;
            let Some(password) = source.remove(id) else { return Ok(()) };
            let mut target = Self::parse(self.store.read(&self.url(production)).await?)?;
            // The old profile's item has the latest: what was typed went there.
            if target.insert(id.to_string(), password.clone()).as_ref() != Some(&password) {
                self.put(production, &target).await?;
            }
            self.put(!production, &source).await
        }

        /// Out of both items, and one of before: as much as can be, the first failure told.
        pub async fn delete(&self, id: &str) -> Result<(), String> {
            let mut failed = None;
            for production in [true, false] {
                if let Err(e) = self.change(production, |map| map.remove(id).is_some()).await {
                    failed.get_or_insert(e);
                }
            }
            let _ = self.store.delete(&self.old_url(id)).await;
            failed.map_or(Ok(()), Err)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use futures::{channel::oneshot, executor::LocalPool, task::LocalSpawnExt as _};
        use std::collections::HashMap;

        /// A keychain in memory that counts its reads and writes; reads held until let go, to have several asked at
        /// once; items that refuse to be read, as one whose question was answered Deny.
        #[derive(Default)]
        struct Fake {
            items: Rc<RefCell<HashMap<String, Vec<u8>>>>,
            reads: Rc<RefCell<Vec<String>>>,
            writes: Rc<Cell<usize>>,
            held: Rc<RefCell<Vec<oneshot::Sender<()>>>>,
            hold: Rc<Cell<bool>>,
            refuse: Rc<RefCell<Vec<String>>>,
        }

        impl Fake {
            fn let_go(&self) {
                for tx in self.held.borrow_mut().drain(..) {
                    let _ = tx.send(());
                }
            }

            fn old(&self, id: &str, password: &str) {
                self.items.borrow_mut().insert(format!("ideae://mysql/{id}"), password.as_bytes().to_vec());
            }
        }

        impl Store for Rc<Fake> {
            fn read(&self, url: &str) -> LocalBoxFuture<'static, Result<Option<Vec<u8>>, String>> {
                self.reads.borrow_mut().push(url.to_string());
                // Read as it is asked, as the Keychain does, told when let go.
                let found = if self.refuse.borrow().iter().any(|refused| refused == url) { Err("keychain Read failed with OSStatus -25293".to_string()) } else { Ok(self.items.borrow().get(url).cloned()) };
                let wait = self.hold.get().then(|| {
                    let (tx, rx) = oneshot::channel();
                    self.held.borrow_mut().push(tx);
                    rx
                });
                async move {
                    if let Some(wait) = wait {
                        let _ = wait.await;
                    }
                    found
                }
                .boxed_local()
            }

            fn write(&self, url: &str, bytes: Vec<u8>) -> LocalBoxFuture<'static, Result<(), String>> {
                self.writes.set(self.writes.get() + 1);
                self.items.borrow_mut().insert(url.to_string(), bytes);
                async { Ok(()) }.boxed_local()
            }

            fn delete(&self, url: &str) -> LocalBoxFuture<'static, Result<(), String>> {
                self.items.borrow_mut().remove(url);
                async { Ok(()) }.boxed_local()
            }
        }

        fn run<T>(future: impl std::future::Future<Output = T>) -> T {
            LocalPool::new().run_until(future)
        }

        /// Reads of these ids started at once, the store held until all have asked; what each got.
        fn at_once(fake: &Rc<Fake>, vaults: &Rc<Vaults<Rc<Fake>>>, ids: &[&str], known: &[(String, bool)]) -> Vec<Result<Option<String>, String>> {
            fake.hold.set(true);
            let mut pool = LocalPool::new();
            let answers: Rc<RefCell<Vec<(usize, Result<Option<String>, String>)>>> = Rc::default();
            for (n, id) in ids.iter().enumerate() {
                let (vaults, answers, id, known) = (vaults.clone(), answers.clone(), id.to_string(), known.to_vec());
                pool.spawner()
                    .spawn_local(async move {
                        let answer = vaults.read(&id, false, &known).await;
                        answers.borrow_mut().push((n, answer));
                    })
                    .unwrap();
            }
            while answers.borrow().len() < ids.len() {
                pool.run_until_stalled();
                fake.let_go();
            }
            fake.hold.set(false);
            let mut answers = answers.take();
            answers.sort_by_key(|(n, _)| *n);
            answers.into_iter().map(|(_, answer)| answer).collect()
        }

        #[test]
        fn many_reads_at_once_read_the_item_once() {
            let fake = Rc::new(Fake::default());
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            run(vaults.write("a", true, "pa")).unwrap();
            run(vaults.write("b", true, "pb")).unwrap();
            fake.reads.borrow_mut().clear();
            fake.hold.set(true);
            let mut pool = LocalPool::new();
            let answers: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
            for id in ["a", "b", "a", "b", "a", "b", "a", "b", "a", "b"] {
                let (vaults, answers) = (vaults.clone(), answers.clone());
                pool.spawner()
                    .spawn_local(async move {
                        let answer = vaults.read(id, true, &[]).await.unwrap();
                        answers.borrow_mut().push(answer);
                    })
                    .unwrap();
            }
            pool.run_until_stalled();
            assert_eq!(fake.reads.borrow().len(), 1, "ten asked while it is read: one read, one question");
            fake.let_go();
            pool.run_until_stalled();
            assert_eq!(answers.borrow().iter().filter(|a| a.is_some()).count(), 10);
            fake.hold.set(false);
            fake.reads.borrow_mut().clear();
            assert_eq!(run(vaults.read("a", true, &[])).unwrap().as_deref(), Some("pa"));
            assert_eq!(fake.reads.borrow().len(), 1, "read again: nothing kept in memory");
        }

        #[test]
        fn a_read_nobody_waits_for_any_more_is_not_shared_later() {
            let fake = Rc::new(Fake::default());
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            run(vaults.write("a", false, "before")).unwrap();
            fake.hold.set(true);
            let mut pool = LocalPool::new();
            let reading = pool
                .spawner()
                .spawn_local_with_handle({
                    let vaults = vaults.clone();
                    async move { vaults.read("a", false, &[]).await }
                })
                .unwrap();
            pool.run_until_stalled();
            // Whoever asked went away (a file's connection changed, its view closed).
            drop(reading);
            pool.run_until_stalled();
            fake.hold.set(false);
            fake.let_go();
            run(vaults.write("a", false, "after")).unwrap();
            assert_eq!(run(vaults.read("a", false, &[])).unwrap().as_deref(), Some("after"));
        }

        #[test]
        fn the_items_of_before_move_in_once_and_are_gone() {
            let fake = Rc::new(Fake::default());
            for (id, password) in [("p1", "x1"), ("p2", "x2"), ("d1", "y1")] {
                fake.old(id, password);
            }
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            let known = [("p1".to_string(), true), ("p2".to_string(), true), ("d1".to_string(), false), ("none".to_string(), false)];
            assert_eq!(run(vaults.read("p1", true, &known)).unwrap().as_deref(), Some("x1"));
            assert_eq!(fake.writes.get(), 2, "each item written once, all its passwords in it");
            assert!(fake.items.borrow().keys().all(|url| url.contains("mysql-passwords")), "the old ones gone: {:?}", fake.items.borrow().keys());
            assert_eq!(run(vaults.read("p2", true, &known)).unwrap().as_deref(), Some("x2"));
            assert_eq!(run(vaults.read("d1", false, &known)).unwrap().as_deref(), Some("y1"));
            fake.reads.borrow_mut().clear();
            assert_eq!(run(vaults.read("none", false, &known)).unwrap(), None);
            assert!(!fake.reads.borrow().iter().any(|url| url.contains("mysql/")), "moved once: {:?}", fake.reads.borrow());
        }

        #[test]
        fn reads_that_miss_while_the_old_items_move_in_wait_for_them() {
            let fake = Rc::new(Fake::default());
            let ids: Vec<String> = (0..20).map(|n| format!("t{n}")).collect();
            for id in &ids {
                fake.old(id, &format!("p-{id}"));
            }
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            let known: Vec<(String, bool)> = ids.iter().map(|id| (id.clone(), false)).collect();
            let asked: Vec<&str> = ids.iter().map(String::as_str).collect();
            let answers = at_once(&fake, &vaults, &asked, &known);
            for (id, answer) in ids.iter().zip(answers) {
                assert_eq!(answer.unwrap(), Some(format!("p-{id}")), "a query on twenty tenants, the first run of a new build");
            }
            assert_eq!(fake.reads.borrow().iter().filter(|url| url.contains("mysql/")).count(), 20, "each old item read once");
        }

        #[test]
        fn an_old_item_that_cannot_be_read_is_told_and_tried_again_alone() {
            let fake = Rc::new(Fake::default());
            fake.old("denied", "d");
            fake.old("fine", "f");
            fake.refuse.borrow_mut().push("ideae://mysql/denied".to_string());
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            let known = [("denied".to_string(), false), ("fine".to_string(), false), ("none".to_string(), false)];
            let answers = at_once(&fake, &vaults, &["fine", "denied", "denied"], &known);
            assert_eq!(answers[0].as_ref().unwrap().as_deref(), Some("f"));
            for answer in &answers[1..] {
                assert!(answer.as_ref().is_err_and(|e| e.contains("-25293")), "told why, not taken for no password: {answer:?}");
            }
            assert_eq!(fake.reads.borrow().iter().filter(|url| url.ends_with("mysql/denied")).count(), 1, "asked once while they waited");
            // Another connection missing its password asks nothing more.
            fake.reads.borrow_mut().clear();
            assert_eq!(run(vaults.read("none", false, &known)).unwrap(), None);
            assert!(!fake.reads.borrow().iter().any(|url| url.contains("mysql/")));
            // Its own, opened again, is asked again.
            fake.refuse.borrow_mut().clear();
            assert_eq!(run(vaults.read("denied", false, &known)).unwrap().as_deref(), Some("d"));
            assert!(!fake.items.borrow().contains_key("ideae://mysql/denied"));
        }

        #[test]
        fn a_password_follows_its_connection_s_profile_and_goes_with_it() {
            let fake = Rc::new(Fake::default());
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            let of = |production: bool| run(vaults.map(production)).unwrap();
            run(vaults.write("c", false, "secret")).unwrap();
            // Made production, its password not typed again: taken over when saved.
            run(vaults.profile("c", true)).unwrap();
            assert!(of(true).get("c").is_some_and(|p| p == "secret") && !of(false).contains_key("c"));
            assert_eq!(run(vaults.read("c", true, &[])).unwrap().as_deref(), Some("secret"));
            // A read looks in its own item alone: a development connection with no password asks nothing of production's.
            fake.reads.borrow_mut().clear();
            assert_eq!(run(vaults.read("d", false, &[("d".to_string(), false)])).unwrap(), None);
            assert!(fake.reads.borrow().iter().all(|url| !url.ends_with("/production")), "{:?}", fake.reads.borrow());
            // Typed again as development: in the others' alone.
            run(vaults.write("c", false, "new")).unwrap();
            assert_eq!(of(false).get("c").map(String::as_str), Some("new"));
            assert!(!of(true).contains_key("c"));
            // Saved where the other item cannot be read: saved all the same.
            fake.refuse.borrow_mut().push("ideae://mysql-passwords/production".to_string());
            run(vaults.write("c", false, "newer")).unwrap();
            fake.refuse.borrow_mut().clear();
            assert_eq!(of(false).get("c").map(String::as_str), Some("newer"));
            // Moved over a copy left behind: the latest wins.
            run(vaults.change(true, |map| map.insert("c".to_string(), "stale".to_string()).is_none())).unwrap();
            run(vaults.profile("c", true)).unwrap();
            assert_eq!(of(true).get("c").map(String::as_str), Some("newer"));
            run(vaults.delete("c")).unwrap();
            assert!(of(true).is_empty() && of(false).is_empty());
        }

        #[test]
        fn a_delete_takes_it_out_of_what_it_can() {
            let fake = Rc::new(Fake::default());
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            run(vaults.write("c", false, "secret")).unwrap();
            fake.refuse.borrow_mut().push("ideae://mysql-passwords/production".to_string());
            assert!(run(vaults.delete("c")).is_err(), "told");
            fake.refuse.borrow_mut().clear();
            assert!(!run(vaults.map(false)).unwrap().contains_key("c"), "out of the item it could read");
        }

        #[test]
        fn a_move_goes_on_when_the_read_that_began_it_goes_away() {
            let fake = Rc::new(Fake::default());
            fake.old("a", "pa");
            fake.old("b", "pb");
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            let known = vec![("a".to_string(), false), ("b".to_string(), false)];
            fake.hold.set(true);
            let mut pool = LocalPool::new();
            let first = pool
                .spawner()
                .spawn_local_with_handle({
                    let (vaults, known) = (vaults.clone(), known.clone());
                    async move { vaults.read("a", false, &known).await }
                })
                .unwrap();
            // Until it reads the items of before.
            while !fake.reads.borrow().iter().any(|url| url.contains("mysql/")) {
                pool.run_until_stalled();
                fake.let_go();
            }
            // Its file closed.
            drop(first);
            pool.run_until_stalled();
            let answer: Rc<RefCell<Option<Result<Option<String>, String>>>> = Rc::default();
            pool.spawner()
                .spawn_local({
                    let (vaults, answer) = (vaults.clone(), answer.clone());
                    async move { *answer.borrow_mut() = Some(vaults.read("b", false, &known).await) }
                })
                .unwrap();
            while answer.borrow().is_none() {
                pool.run_until_stalled();
                fake.let_go();
            }
            assert_eq!(answer.take().unwrap().unwrap().as_deref(), Some("pb"));
            assert_eq!(fake.reads.borrow().iter().filter(|url| url.contains("mysql/")).count(), 2, "each asked once: the move went on");
        }

        #[test]
        fn a_read_after_a_write_reads_what_was_written() {
            let fake = Rc::new(Fake::default());
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            run(vaults.write("c", false, "old")).unwrap();
            let mut pool = LocalPool::new();
            let (early, late): (Rc<RefCell<Option<Option<String>>>>, Rc<RefCell<Option<Option<String>>>>) = Default::default();
            // A read waits on the Keychain...
            fake.hold.set(true);
            pool.spawner()
                .spawn_local({
                    let (vaults, early) = (vaults.clone(), early.clone());
                    async move { *early.borrow_mut() = Some(vaults.read("c", false, &[]).await.unwrap()) }
                })
                .unwrap();
            pool.run_until_stalled();
            // ...while the password is saved anew; a read begun after the save takes what it wrote, not that one's.
            fake.hold.set(false);
            pool.spawner()
                .spawn_local({
                    let vaults = vaults.clone();
                    async move { vaults.write("c", false, "new").await.unwrap() }
                })
                .unwrap();
            pool.run_until_stalled();
            pool.spawner()
                .spawn_local({
                    let (vaults, late) = (vaults.clone(), late.clone());
                    async move { *late.borrow_mut() = Some(vaults.read("c", false, &[]).await.unwrap()) }
                })
                .unwrap();
            pool.run_until_stalled();
            assert_eq!(late.take().flatten().as_deref(), Some("new"));
            fake.let_go();
            pool.run_until_stalled();
            assert!(early.borrow().is_some());
        }

        #[test]
        fn changes_at_once_lose_none() {
            let fake = Rc::new(Fake::default());
            let vaults = Rc::new(Vaults::new(fake.clone(), "ideae"));
            // Every read of the Keychain waits until let go, so the changes come between each other.
            fake.hold.set(true);
            let mut pool = LocalPool::new();
            let done = Rc::new(Cell::new(0));
            for n in 0..20 {
                let (vaults, done) = (vaults.clone(), done.clone());
                pool.spawner()
                    .spawn_local(async move {
                        let id = format!("c{n}");
                        vaults.write(&id, n % 2 == 0, &format!("p{n}")).await.unwrap();
                        if n % 3 == 0 {
                            vaults.profile(&id, n % 2 != 0).await.unwrap();
                        }
                        done.set(done.get() + 1);
                    })
                    .unwrap();
            }
            // One connection saved, and saved again made production with its password not typed, at once.
            for made_production in [false, true] {
                let (vaults, done) = (vaults.clone(), done.clone());
                pool.spawner()
                    .spawn_local(async move {
                        if made_production { vaults.profile("same", true).await.unwrap() } else { vaults.write("same", false, "typed").await.unwrap() }
                        done.set(done.get() + 1);
                    })
                    .unwrap();
            }
            while done.get() < 22 {
                pool.run_until_stalled();
                fake.let_go();
            }
            fake.hold.set(false);
            let (production, others) = (run(vaults.map(true)).unwrap(), run(vaults.map(false)).unwrap());
            for n in 0..20 {
                let id = format!("c{n}");
                let now_production = if n % 3 == 0 { n % 2 != 0 } else { n % 2 == 0 };
                let (here, there) = if now_production { (&production, &others) } else { (&others, &production) };
                assert_eq!(here.get(&id), Some(&format!("p{n}")), "{id}");
                assert!(!there.contains_key(&id), "{id}");
            }
            assert_eq!(production.get("same").or(others.get("same")).map(String::as_str), Some("typed"), "in one item or the other, never neither");
            assert!(!(production.contains_key("same") && others.contains_key("same")));
        }
    }
}

#[cfg(test)]
mod told_tests {
    #[test]
    fn a_keychain_s_refusal_is_told_in_words() {
        let declined = super::told(&anyhow::anyhow!("keychain Read failed with OSStatus -25293"));
        assert!(declined.contains("Always Allow") && !declined.contains("OSStatus"), "{declined}");
        let locked = super::told(&anyhow::anyhow!(crate::db::guard::LOCKED));
        assert_eq!(locked, crate::db::guard::LOCKED);
        assert!(super::told(&anyhow::anyhow!("Keychain access was cancelled.")).contains("was cancelled. Open it again"));
        assert!(super::told(&anyhow::anyhow!("no keyring")).starts_with("The keyring: "));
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
