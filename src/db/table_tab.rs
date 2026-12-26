//! The tabs that show a table's rows, opened from the Database panel: each is
//! a file of its own statement beside the app's state, so opening the table
//! again finds its tab, and a restart brings it back. Not a scratch file: it
//! is not listed, and nothing is typed in it.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Left unopened for so long, one is made again when it is next asked for.
const KEPT: Duration = Duration::from_secs(90 * 24 * 60 * 60);
/// Rows read at a time.
pub const PAGE: usize = 500;

fn dir() -> PathBuf {
    crate::state::state_dir().join("tables")
}

pub fn is_table(path: &Path) -> bool {
    path.starts_with(dir())
}

/// The tab of a Redis key: not rows, but its value (`task/key_tab.rs`).
pub fn is_key(path: &Path) -> bool {
    is_table(path) && path.extension().is_some_and(|e| e == "redis")
}

fn of_connection(connection: &str) -> PathBuf {
    dir().join(format!("{:016x}", ideae_core::paths::stable_hash(connection.as_bytes())))
}

/// Where the tab of this table is. Its name is the file's, but for what a file system does not take.
pub fn path(connection: &str, database: &str, table: &str, redis: bool) -> PathBuf {
    let name: String = table.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c }).take(60).collect();
    let place = ideae_core::paths::stable_hash(format!("{database}\0{table}").as_bytes());
    of_connection(connection).join(format!("{place:016x}")).join(format!("{name}.{}", if redis { "redis" } else { "sql" }))
}

/// What the file of a key's tab holds: its name alone, whatever it is made of.
pub fn of_key(name: &str) -> String {
    super::redis_keys::escaped(&super::redis_keys::raw(name))
}

/// The key (as shown) of a tab whose file holds `text`.
pub fn key_in(text: &str) -> String {
    super::redis_keys::shown(&super::redis_keys::raw(text.trim()))
}

pub fn write(path: &Path, statement: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    super::config::write_private(path, statement.as_bytes())
}

/// With its connection.
pub fn forget(connection: &str) {
    let _ = std::fs::remove_dir_all(of_connection(connection));
}

/// Those of tables not opened for long.
pub fn sweep() {
    for connection in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        for table in std::fs::read_dir(connection.path()).into_iter().flatten().flatten() {
            if table.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEPT)) {
                let _ = std::fs::remove_dir_all(table.path());
            }
        }
        // Only one with nothing left in it.
        let _ = std::fs::remove_dir(connection.path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_has_one_tab_whatever_its_name() {
        let one = path("c", "shop", "public.заказы", false);
        assert_eq!(one, path("c", "shop", "public.заказы", false));
        assert!(is_table(&one) && one.ends_with("public.заказы.sql"), "{}", one.display());
        assert_ne!(one, path("c", "other", "public.заказы", false));
        assert_ne!(path("c", "0", "a/b", true), path("c", "0", "a:b", true), "told apart though both are a_b");
        assert_eq!(path("c", "0", "../../x", true).file_name().unwrap(), ".._.._x.redis");
        for name in ["user:1", "два слова", r#""\xac\x01""#, r#"a"b\c"#] {
            assert_eq!(key_in(&of_key(name)), name);
        }
        assert!(path("c", "0", &"ключ:".repeat(100), true).file_name().unwrap().len() < 255);
    }
}
