//! A connection's password read from a store of secrets the user keeps, by a reference in place of a password kept
//! by ideae, each connection its own: the store, the vault or file, the item are the user's to choose (one a
//! project, a space, a connection: as fine-grained as they keep them). Nothing is kept: each connecting reads it
//! again; references read at once (an agent's query on many connections) are read together, each store asking once.
//!
//! - `op://vault/item/field`: 1Password's (`onepassword.rs`).
//! - `kdbx:///path/to/file.kdbx#Group/Entry`: an entry of a KeePass file (`keepass.rs`).

mod keepass;
mod onepassword;

use std::collections::HashMap;
use std::path::PathBuf;

pub use keepass::Kdbx;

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

/// The KeePass files of these references, each once, in their order, with how many connections' passwords are read
/// from each (one read twice counts once): whose master passwords are asked.
pub fn kdbx_files(references: &[String]) -> Vec<(PathBuf, usize)> {
    let kept: Vec<&str> = references.iter().filter(|r| check(r) == Ok(Store::KeePass)).map(|r| r.trim()).collect();
    keepass::by_file(&kept)
        .into_iter()
        .map(|(file, of_it)| {
            let mut entries: Vec<&str> = of_it.iter().map(|&n| kept[n]).collect();
            entries.sort_unstable();
            entries.dedup();
            (file, entries.len())
        })
        .collect()
}

/// Reads these references, each one's value or why not: 1Password's in one call of its CLI, KeePass's a file at a
/// time with its master password in `masters`. Blocks.
pub fn read_all(references: &[String], masters: &HashMap<PathBuf, String>) -> Vec<Result<String, String>> {
    let checked: Vec<Result<Store, String>> = references.iter().map(|r| check(r)).collect();
    let of = |store: Store| -> Vec<usize> { (0..references.len()).filter(|&n| checked[n] == Ok(store)).collect() };
    let mut read: Vec<Result<String, String>> = checked.iter().map(|c| c.clone().and(Err("Not read".to_string()))).collect();
    let onepassword = of(Store::OnePassword);
    let values = onepassword::read(&onepassword.iter().map(|&n| references[n].trim()).collect::<Vec<_>>());
    for (n, value) in onepassword.into_iter().zip(values) {
        read[n] = value;
    }
    let keepass = of(Store::KeePass);
    let values = keepass::read(&keepass.iter().map(|&n| references[n].trim()).collect::<Vec<_>>(), masters);
    for (n, value) in keepass.into_iter().zip(values) {
        read[n] = value;
    }
    read
}

#[cfg(all(test, unix))]
mod tests;
