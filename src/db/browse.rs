//! What the Database panel shows of a connection: its databases and their
//! tables, each read on a connection of its own that is closed after.

use std::collections::HashMap;

use super::{
    backend::{self, Backend, DbError, DbResult},
    config::Connection,
    guard,
    redis_keys::{self, Change, Told},
    schema_cache, tunnel,
};

fn with<T>(connection: &Connection, password: Option<String>, database: Option<String>, read: impl FnOnce(&mut dyn Backend) -> DbResult<T>) -> Result<T, String> {
    let tunnel = connection.ssh.as_ref().map(|hop| tunnel::open(hop, &connection.host, connection.port)).transpose().map_err(|e| format!("{e:#}"))?;
    let mut db = backend::connect(connection, tunnel.as_deref(), password, database).map_err(|e| format!("{e:#}"))?;
    read(db.as_mut()).map_err(|e| e.to_string())
}

/// The databases by name, and how many keys each of Redis's holds that has any (none where it does not tell).
pub fn databases(connection: &Connection, password: Option<String>) -> Result<(Vec<String>, Option<HashMap<String, u64>>), String> {
    let (mut names, counts) = with(connection, password, None, |db| Ok((db.databases()?, db.redis().and_then(redis_keys::counts))))?;
    // One past what the server says it has (sixteen, where it is not asked).
    for there in counts.iter().flat_map(HashMap::keys) {
        if !names.contains(there) {
            names.push(there.clone());
        }
    }
    // Redis numbers its databases: 2 before 10.
    names.sort_by_key(|n| (n.parse::<u64>().unwrap_or(u64::MAX), n.to_lowercase()));
    Ok((names, counts))
}

fn with_redis<T>(connection: &Connection, password: Option<String>, database: &str, read: impl FnOnce(&mut redis::Connection) -> DbResult<T>) -> Result<T, String> {
    with(connection, password, Some(database.to_string()), |db| read(db.redis().ok_or_else(|| DbError::Refused("Not a Redis connection".into()))?))
}

/// The next portion of a database's keys (`redis_keys::portion`).
pub fn keys(connection: &Connection, password: Option<String>, database: &str, pattern: Option<&[u8]>, from: u64) -> Result<redis_keys::Portion, String> {
    with_redis(connection, password, database, |conn| redis_keys::portion(conn, pattern, from))
}

/// The keys like `pattern` in each of the databases, a portion of each.
pub fn find_keys(connection: &Connection, password: Option<String>, databases: &[String], pattern: &[u8]) -> Result<Vec<(String, redis_keys::Portion)>, String> {
    with(connection, password, databases.first().cloned(), |db| {
        let mut found = Vec::with_capacity(databases.len());
        for database in databases {
            db.use_database(database)?;
            if let Some(conn) = db.redis() {
                found.push((database.clone(), redis_keys::portion(conn, Some(pattern), 0)?));
            }
        }
        Ok(found)
    })
}

/// A key and `most` of its entries; none when there is no such key.
pub fn key(connection: &Connection, password: Option<String>, database: &str, key: &[u8], most: usize) -> Result<Option<Told>, String> {
    with_redis(connection, password, database, |conn| redis_keys::read(conn, key, most))
}

/// More of its entries.
pub fn key_page(connection: &Connection, password: Option<String>, database: &str, key: &[u8], kind: &str, after: redis_keys::After) -> Result<(Vec<redis_keys::Entry>, Option<redis_keys::After>), String> {
    with_redis(connection, password, database, |conn| redis_keys::page(conn, key, kind, Some(after)))
}

/// Changes a key; production only while it is unlocked.
pub fn change_key(connection: &Connection, password: Option<String>, database: &str, key: &[u8], change: &Change) -> Result<(), String> {
    guard::may_write(connection)?;
    with_redis(connection, password, database, |conn| {
        // Unlocked when it was asked for; connecting may have taken until it was locked again.
        guard::may_write(connection).and_then(|()| redis_keys::change(conn, key, change)).map_err(DbError::Refused)
    })
}

/// A database's schema for a file not connected yet: as kept, else read
/// from the server and kept.
pub fn schema(connection: &Connection, password: Option<String>, database: &str) -> Result<super::schema::Schema, String> {
    if let Some((_, schema)) = schema_cache::read(&connection.id, database) {
        return Ok(schema);
    }
    fresh_schema(connection, password, database)
}

/// The same, always from the server; kept for what asks next.
pub fn fresh_schema(connection: &Connection, password: Option<String>, database: &str) -> Result<super::schema::Schema, String> {
    with(connection, password, Some(database.to_string()), |db| {
        let stamp = db.schema_stamp(database)?;
        let schema = db.schema(database)?;
        if let Some(stamp) = stamp {
            schema_cache::write(&connection.id, database, &stamp, &schema);
        }
        Ok(schema)
    })
}

/// What creates a table.
pub fn definition(connection: &Connection, password: Option<String>, database: &str, table: &str) -> Result<String, String> {
    with(connection, password, Some(database.to_string()), |db| db.definition(table))
}
