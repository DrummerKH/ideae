//! KeePass's: `kdbx:///path/to/file.kdbx#Group/Entry`, an entry's password in a `.kdbx` file opened with its master
//! password, which the user gives each time (never kept); a file opened once for its entries read together.

use std::collections::HashMap;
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

/// These references' passwords, each file opened once with its master password in `masters` (none there: not
/// given, not read). Blocks.
pub(super) fn read(references: &[&str], masters: &HashMap<PathBuf, String>) -> Vec<Result<String, String>> {
    let mut read: Vec<Result<String, String>> = vec![Err("Not read".into()); references.len()];
    for (file, of_it) in by_file(references) {
        let entries: Vec<String> = of_it.iter().filter_map(|&n| Kdbx::parse(references[n])).map(|k| k.entry).collect();
        let values = match masters.get(&file) {
            Some(master) => read_file(&file, master, &entries.iter().map(String::as_str).collect::<Vec<_>>()),
            None => vec![Err(format!("Not read: the master password of {} was not given", Kdbx::file_name(&file))); of_it.len()],
        };
        for (n, value) in of_it.into_iter().zip(values) {
            read[n] = value;
        }
    }
    read
}

/// These references by their file, each file once, in their order: which of them are of it.
pub(super) fn by_file(references: &[&str]) -> Vec<(PathBuf, Vec<usize>)> {
    let mut files: Vec<(PathBuf, Vec<usize>)> = Vec::new();
    for (n, k) in references.iter().enumerate().filter_map(|(n, r)| Kdbx::parse(r).map(|k| (n, k))) {
        match files.iter_mut().find(|(file, _)| *file == k.file) {
            Some((_, of_it)) => of_it.push(n),
            None => files.push((k.file, vec![n])),
        }
    }
    files
}

/// These entries' passwords from a KeePass file opened once with its master password.
pub(super) fn read_file(file: &Path, master: &str, entries: &[&str]) -> Vec<Result<String, String>> {
    let name = Kdbx::file_name(file);
    let opened = std::fs::File::open(file).map_err(|e| format!("KeePass: {name} could not be opened: {e}")).and_then(|mut f| {
        keepass::Database::open(&mut f, keepass::DatabaseKey::new().with_password(master)).map_err(|e| match e {
            keepass::error::DatabaseOpenError::Key(_) => format!("KeePass: the master password of {name} is not right"),
            e => format!("KeePass: {name} could not be read: {e}"),
        })
    });
    let db = match opened {
        Ok(db) => db,
        Err(e) => return vec![Err(e); entries.len()],
    };
    let root = db.root();
    entries
        .iter()
        .map(|entry| {
            let parts: Vec<&str> = entry.split('/').map(str::trim).filter(|p| !p.is_empty()).collect();
            let (title, groups) = parts.split_last().ok_or_else(|| "Name the KeePass entry: Group/Entry".to_string())?;
            // Its groups from the file's root, the root's own name there or not.
            let group = root.group_by_path(groups).or_else(|| groups.split_first().filter(|(first, _)| first.eq_ignore_ascii_case(&root.name)).and_then(|(_, rest)| root.group_by_path(rest)));
            let found = group.as_ref().and_then(|g| g.entry_by_name(title)).ok_or_else(|| format!("KeePass: no entry {} in {name}", parts.join("/")))?;
            found.get_password().map(str::to_string).ok_or_else(|| format!("KeePass: {} in {name} has no password", parts.join("/")))
        })
        .collect()
}
