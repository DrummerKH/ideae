//! A connection's password read from a store of secrets the user keeps, by a reference in place of a password kept
//! by ideae, each connection its own: the store, the vault or file, the item are the user's to choose (one a
//! project, a space, a connection: as fine-grained as they keep them). No password is kept: each connecting reads
//! it again; references read at once (an agent's query on many connections) are read together, each store asking
//! once (`db/password.rs`). A KeePass file may stay open a while, its master password held (`unlocked.rs`).
//!
//! - `op://vault/item/field`: 1Password's (`onepassword.rs`).
//! - `kdbx:///path/to/file.kdbx#Group/Entry`: an entry of a KeePass file (`keepass.rs`).

mod keepass;
mod onepassword;
pub mod unlocked;

use std::path::Path;

pub use keepass::{Kdbx, NotOpened};

/// The stores a reference can be in, by its scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    OnePassword,
    KeePass,
}

impl Store {
    pub fn of(reference: &str) -> Option<Store> {
        let reference = reference.trim();
        if reference.starts_with("op://") {
            Some(Store::OnePassword)
        } else if reference.starts_with("kdbx://") {
            Some(Store::KeePass)
        } else {
            None
        }
    }
}

/// Whether `reference` is one this build reads, and why not: what the form says of it.
pub fn check(reference: &str) -> Result<Store, String> {
    let reference = reference.trim();
    match Store::of(reference) {
        None => Err("A secret's reference is op://vault/item/field (1Password) or kdbx:///file.kdbx#Group/Entry (KeePass)".into()),
        Some(Store::OnePassword) => onepassword::check(reference).map(|()| Store::OnePassword),
        Some(Store::KeePass) => keepass::check(reference).map(|()| Store::KeePass),
    }
}

/// 1Password's references (checked already), each one's value or why not: all in one call of its CLI. Blocks.
pub fn read_onepassword(references: &[String]) -> Vec<Result<String, String>> {
    onepassword::read(&references.iter().map(|r| r.trim()).collect::<Vec<_>>())
}

/// These entries' passwords from a KeePass file opened once with its master password, or why it was not. Blocks.
pub fn read_keepass(file: &Path, master: &str, entries: &[String]) -> Result<Vec<Result<String, String>>, NotOpened> {
    keepass::read_file(file, master, &entries.iter().map(String::as_str).collect::<Vec<_>>())
}

#[cfg(all(test, unix))]
mod tests;
