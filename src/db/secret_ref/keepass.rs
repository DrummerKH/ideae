//! KeePass's: `kdbx:///path/to/file.kdbx#Group/Entry`, an entry's password in a `.kdbx` file opened with its master
//! password, which the user gives (held a while or not at all: `unlocked.rs`); a file opened once for its entries read
//! together.

use std::path::{Path, PathBuf};

/// An entry of a KeePass file: the file, and the entry's path in it (its groups, then its title).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kdbx {
    pub file: PathBuf,
    pub entry: String,
}

impl Kdbx {
    pub fn reference(&self) -> String {
        format!("kdbx://{}#{}", self.file.display(), self.entry.trim().trim_matches('/'))
    }

    /// Its parts: the file is what comes before the first `#` after `.kdbx`, so either may have a `#` in it.
    pub fn parse(reference: &str) -> Option<Kdbx> {
        let rest = reference.trim().strip_prefix("kdbx://")?;
        let mut parts = rest.split('#');
        let mut file = String::new();
        for part in parts.by_ref() {
            if !file.is_empty() {
                file.push('#');
            }
            file.push_str(part);
            if file.to_ascii_lowercase().ends_with(".kdbx") {
                break;
            }
        }
        let entry = parts.collect::<Vec<_>>().join("#");
        Some(Kdbx { file: PathBuf::from(file), entry })
    }

    /// A file's name, as the user is told it.
    pub fn file_name(file: &Path) -> String {
        file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned())
    }
}

/// What the form says of a reference that is not one: why.
pub(super) fn check(reference: &str) -> Result<(), String> {
    match Kdbx::parse(reference) {
        Some(k) if !k.file.is_absolute() || !k.file.to_string_lossy().to_ascii_lowercase().ends_with(".kdbx") => Err("A KeePass file is a .kdbx file, by its whole path".into()),
        Some(k) if k.entry.trim().trim_matches('/').is_empty() => Err("Name the KeePass entry: its groups and its title, Group/Entry".into()),
        Some(_) => Ok(()),
        None => Err("A KeePass reference is kdbx:///path/to/file.kdbx#Group/Entry".into()),
    }
}

/// Why a file was not opened, in words: its master password is not right, or anything else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotOpened {
    WrongMaster(String),
    Failed(String),
}

impl NotOpened {
    pub fn said(&self) -> &str {
        match self {
            NotOpened::WrongMaster(said) | NotOpened::Failed(said) => said,
        }
    }
}

/// These entries' passwords from a KeePass file opened once with its master password, or why it was not opened.
pub(super) fn read_file(file: &Path, master: &str, entries: &[&str]) -> Result<Vec<Result<String, String>>, NotOpened> {
    let name = Kdbx::file_name(file);
    let mut opened = std::fs::File::open(file).map_err(|e| NotOpened::Failed(format!("KeePass: {name} could not be opened: {e}")))?;
    let db = keepass::Database::open(&mut opened, keepass::DatabaseKey::new().with_password(master)).map_err(|e| match e {
        keepass::error::DatabaseOpenError::Key(_) => NotOpened::WrongMaster(format!("KeePass: the master password of {name} is not right")),
        e => NotOpened::Failed(format!("KeePass: {name} could not be read: {e}")),
    })?;
    let root = db.root();
    Ok(entries
        .iter()
        .map(|entry| {
            let parts: Vec<&str> = entry.split('/').map(str::trim).filter(|p| !p.is_empty()).collect();
            let (title, groups) = parts.split_last().ok_or_else(|| "Name the KeePass entry: Group/Entry".to_string())?;
            // Its groups from the file's root, the root's own name there or not.
            let group = root.group_by_path(groups).or_else(|| groups.split_first().filter(|(first, _)| first.eq_ignore_ascii_case(&root.name)).and_then(|(_, rest)| root.group_by_path(rest)));
            let found = group.as_ref().and_then(|g| g.entry_by_name(title)).ok_or_else(|| format!("KeePass: no entry {} in {name}", parts.join("/")))?;
            found.get_password().map(str::to_string).ok_or_else(|| format!("KeePass: {} in {name} has no password", parts.join("/")))
        })
        .collect())
}
