//! Redis: a `.redis` file holds a command a line, its answer a small table.
//! Keys stand where a SQL database has tables, read with `SCAN`, never `KEYS`,
//! which holds the whole server up.

use std::{sync::Arc, time::Duration};

use anyhow::{Result, anyhow};
use redis::Value;

use super::{
    backend::{Backend, ColumnInfo, DbError, DbResult, Flow, Sink, Stop, address},
    config::{Connection, TlsMode},
    redis_keys,
    schema::{ColumnMeta, Schema, TableMeta},
    tunnel::Tunnel,
    value::{Cell, Kind, Row},
};

const CONNECT_WITHIN: Duration = Duration::from_secs(15);
/// A server far away, through a bastion, still answers a `PING` in this.
const ANSWERS_WITHIN: Duration = Duration::from_secs(3);
/// Keys a `.redis` file's completions have; the Database panel reads all, a portion at a time.
const KEYS_LISTED: usize = 2000;

/// Whether this server answers what is not encrypted. One that does leaves a TLS greeting without an answer, and
/// finding that out by waiting takes all of `CONNECT_WITHIN`. Nothing secret is sent: a `PING`.
pub fn speaks_plain(host: &str, port: u16) -> bool {
    use std::{io::{Read as _, Write as _}, net::ToSocketAddrs as _};
    let ask = |address: &std::net::SocketAddr| -> std::io::Result<u8> {
        let mut stream = std::net::TcpStream::connect_timeout(address, CONNECT_WITHIN)?;
        stream.set_read_timeout(Some(ANSWERS_WITHIN))?;
        stream.write_all(b"PING\r\n")?;
        let mut first = [0];
        stream.read_exact(&mut first)?;
        Ok(first[0])
    };
    // `+PONG`, or `-NOAUTH`; a TLS server says an alert, or closes.
    (host, port).to_socket_addrs().ok().into_iter().flatten().find_map(|address| ask(&address).ok()).is_some_and(|first| matches!(first, b'+' | b'-'))
}

pub struct Redis {
    conn: redis::Connection,
    stopper: Arc<Unblocker>,
    encrypted: bool,
}

/// What can be stopped of Redis is a command that waits (`BLPOP`, `XREAD`
/// and the like), from a second connection; one that works is over at once.
struct Unblocker {
    client: redis::Client,
    id: Option<i64>,
}

impl Stop for Unblocker {
    fn stop(&self) -> Result<()> {
        let Some(id) = self.id else { return Ok(()) };
        let mut conn = self.client.get_connection_with_timeout(CONNECT_WITHIN)?;
        redis::cmd("CLIENT").arg("UNBLOCK").arg(id).arg("ERROR").query::<i64>(&mut conn)?;
        Ok(())
    }
}

pub(super) fn error(e: redis::RedisError) -> DbError {
    if e.to_string().contains("UNBLOCKED") {
        return DbError::Interrupted;
    }
    if e.is_connection_dropped() || e.is_io_error() || e.is_timeout() { DbError::Gone(e.to_string()) } else { DbError::Refused(e.to_string()) }
}

/// A line's words, as a shell or `redis-cli` parts them.
pub fn words(line: &str) -> Result<Vec<Vec<u8>>, String> {
    let (mut out, mut word, mut chars) = (Vec::new(), None::<Vec<u8>>, line.chars().peekable());
    let push = |word: &mut Vec<u8>, c: char| word.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => out.extend(word.take()),
            '\'' => {
                let current = word.get_or_insert_with(Vec::new);
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some('\\') if chars.peek() == Some(&'\'') => {
                            chars.next();
                            current.push(b'\'');
                        }
                        Some(c) => push(current, c),
                        None => return Err("A quote is not closed".into()),
                    }
                }
            }
            '"' => {
                let current = word.get_or_insert_with(Vec::new);
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some('n') => current.push(b'\n'),
                            Some('r') => current.push(b'\r'),
                            Some('t') => current.push(b'\t'),
                            Some('x') => {
                                let hex: String = chars.by_ref().take(2).collect();
                                current.push(u8::from_str_radix(&hex, 16).map_err(|_| "A \\x escape needs two hex digits".to_string())?);
                            }
                            Some(c) => push(current, c),
                            None => return Err("A quote is not closed".into()),
                        },
                        Some(c) => push(current, c),
                        None => return Err("A quote is not closed".into()),
                    }
                }
            }
            c => push(word.get_or_insert_with(Vec::new), c),
        }
    }
    out.extend(word);
    Ok(out)
}

/// Commands that only read. Redis has no session that cannot write: on locked production nothing else is sent.
const READING: &[&str] = &[
    "GET", "MGET", "GETRANGE", "SUBSTR", "STRLEN", "EXISTS", "TYPE", "TTL", "PTTL", "EXPIRETIME", "PEXPIRETIME", "KEYS", "SCAN", "RANDOMKEY", "DBSIZE", "HGET", "HMGET", "HGETALL", "HKEYS", "HVALS", "HLEN",
    "HEXISTS", "HSTRLEN", "HSCAN", "HRANDFIELD", "LRANGE", "LLEN", "LINDEX", "LPOS", "SMEMBERS", "SCARD", "SISMEMBER", "SMISMEMBER", "SRANDMEMBER", "SSCAN", "SINTER", "SUNION", "SDIFF", "SINTERCARD", "ZRANGE",
    "ZREVRANGE", "ZRANGEBYSCORE", "ZREVRANGEBYSCORE", "ZRANGEBYLEX", "ZREVRANGEBYLEX", "ZCARD", "ZCOUNT", "ZLEXCOUNT", "ZSCORE", "ZMSCORE", "ZRANK", "ZREVRANK", "ZSCAN", "ZRANDMEMBER", "ZINTER", "ZUNION", "ZDIFF",
    "ZINTERCARD", "XRANGE", "XREVRANGE", "XLEN", "XREAD", "XPENDING", "BITCOUNT", "BITPOS", "GETBIT", "BITFIELD_RO", "GEOPOS", "GEODIST", "GEOHASH", "GEOSEARCH", "SORT_RO", "DUMP", "INFO", "TIME", "PING", "ECHO",
    "LASTSAVE", "SELECT",
];
/// And those of a family.
const READING_OF: &[(&str, &[&str])] = &[
    ("CONFIG", &["GET"]),
    ("CLIENT", &["LIST", "INFO", "ID", "GETNAME"]),
    ("MEMORY", &["USAGE", "STATS", "DOCTOR"]),
    ("OBJECT", &["ENCODING", "FREQ", "IDLETIME", "REFCOUNT"]),
    ("XINFO", &["STREAM", "GROUPS", "CONSUMERS"]),
    ("SLOWLOG", &["GET", "LEN"]),
    ("CLUSTER", &["INFO", "NODES", "SLOTS", "SHARDS", "KEYSLOT", "COUNTKEYSINSLOT"]),
    ("COMMAND", &["COUNT", "DOCS", "INFO", "LIST"]),
    ("ACL", &["WHOAMI", "LIST", "CAT", "USERS"]),
];

/// Whether a command only reads: one not in these lists is not known to.
pub fn reads(line: &str) -> bool {
    let Ok(words) = words(line) else { return false };
    let word = |ix: usize| words.get(ix).map(|w| String::from_utf8_lossy(w).to_ascii_uppercase()).unwrap_or_default();
    let name = word(0);
    READING.contains(&name.as_str()) || READING_OF.iter().any(|(of, kinds)| *of == name && kinds.contains(&word(1).as_str()))
}

fn cell(value: &Value) -> Cell {
    match value {
        Value::Nil => Cell::Null,
        Value::Int(n) => Cell::Int(*n),
        Value::BulkString(bytes) => Kind::Text.cell(mysql::Value::Bytes(bytes.clone())),
        Value::SimpleString(text) => Cell::Text(text.as_str().into()),
        Value::Okay => Cell::Text("OK".into()),
        Value::Double(n) => Cell::Float(n.to_string().into()),
        Value::Boolean(b) => Cell::Int(i64::from(*b)),
        Value::BigNumber(n) => Cell::Decimal(String::from_utf8_lossy(n).as_ref().into()),
        Value::VerbatimString { text, .. } => Cell::Text(text.as_str().into()),
        other => Cell::Text(format!("{other:?}").into()),
    }
}

/// An answer as columns and rows: a list has an index, a map its fields.
fn table(value: &Value, paired: Option<[&'static str; 2]>) -> (Vec<&'static str>, Vec<Vec<Cell>>) {
    match value {
        // RESP2 has no map: these commands answer with a flat list of pairs.
        Value::Array(items) if paired.is_some() && items.len() % 2 == 0 => {
            let names = paired.unwrap_or(["field", "value"]);
            (names.to_vec(), items.chunks_exact(2).map(|pair| vec![cell(&pair[0]), cell(&pair[1])]).collect())
        }
        Value::Array(items) | Value::Set(items) => (vec!["#", "value"], items.iter().enumerate().map(|(i, v)| vec![Cell::Int(i as i64 + 1), cell(v)]).collect()),
        Value::Map(pairs) => (vec!["field", "value"], pairs.iter().map(|(k, v)| vec![cell(k), cell(v)]).collect()),
        other => (vec!["value"], vec![vec![cell(other)]]),
    }
}

impl Redis {
    pub fn connect(connection: &Connection, tunnel: Option<&Tunnel>, password: Option<String>, database: Option<String>) -> Result<Self> {
        let (host, port) = address(connection, tunnel);
        let mut settings = redis::RedisConnectionInfo::default().set_db(database.as_deref().and_then(|d| d.parse().ok()).unwrap_or(0));
        if !connection.user.is_empty() {
            settings = settings.set_username(&connection.user);
        }
        if let Some(password) = password.filter(|p| !p.is_empty()) {
            settings = settings.set_password(password);
        }
        let addr = match connection.tls.mode {
            TlsMode::Off => redis::ConnectionAddr::Tcp(host, port),
            // Through a tunnel its name would be compared with this machine's.
            TlsMode::Verify if tunnel.is_some() => anyhow::bail!("Redis: Verify cannot check a certificate's name through a tunnel. Use Require: the tunnel is what is trusted"),
            mode => redis::ConnectionAddr::TcpTls { host, port, insecure: mode != TlsMode::Verify, tls_params: None },
        };
        let info = redis::IntoConnectionInfo::into_connection_info(addr).map_err(|e| anyhow!("Redis: {e}"))?.set_redis_settings(settings);
        let client = match connection.tls.ca.as_ref().filter(|_| connection.tls.mode == TlsMode::Verify) {
            Some(ca) => {
                let root_cert = Some(std::fs::read(ca).map_err(|e| anyhow!("The CA file {}: {e}", ca.display()))?);
                redis::Client::build_with_tls(info, redis::TlsCertificates { client_tls: None, root_cert })
            }
            None => redis::Client::open(info),
        }
        .map_err(|e| anyhow!("Redis: {e}"))?;
        let mut conn = client.get_connection_with_timeout(CONNECT_WITHIN).map_err(|e| anyhow!("Redis: {e}"))?;
        // Older servers have no client ids: their waiting commands cannot be stopped.
        let id = redis::cmd("CLIENT").arg("ID").query::<i64>(&mut conn).ok();
        let stopper = Arc::new(Unblocker { client, id });
        Ok(Redis { conn, stopper, encrypted: connection.tls.mode != TlsMode::Off })
    }
}

impl Backend for Redis {
    fn version(&mut self) -> String {
        let info: String = redis::cmd("INFO").arg("server").query(&mut self.conn).unwrap_or_default();
        info.lines().find_map(|l| l.strip_prefix("redis_version:")).unwrap_or_default().trim().to_string()
    }

    fn databases(&mut self) -> DbResult<Vec<String>> {
        // `CONFIG` is often not allowed: then the default sixteen.
        let count = redis::cmd("CONFIG").arg("GET").arg("databases").query::<Vec<String>>(&mut self.conn).ok().and_then(|v| v.get(1).and_then(|n| n.parse::<u32>().ok())).unwrap_or(16);
        Ok((0..count).map(|n| n.to_string()).collect())
    }

    fn use_database(&mut self, name: &str) -> DbResult<()> {
        redis::cmd("SELECT").arg(name).query::<()>(&mut self.conn).map_err(error)
    }

    fn schema(&mut self, database: &str) -> DbResult<Schema> {
        let (mut keys, mut next) = (Vec::new(), Some(0));
        while let Some(from) = next.filter(|_| keys.len() < KEYS_LISTED) {
            let portion = redis_keys::portion(&mut self.conn, None, from)?;
            keys = redis_keys::merged(&keys, portion.keys);
            next = portion.next;
        }
        keys.truncate(KEYS_LISTED);
        let tables = keys.into_iter().map(|key| TableMeta { columns: vec![ColumnMeta { name: "type".into(), kind: key.kind, nullable: true, key: String::new() }], name: key.name, view: false }).collect();
        Ok(Schema { database: database.to_string(), tables, ..Default::default() })
    }

    fn schema_stamp(&mut self, _: &str) -> DbResult<Option<String>> {
        Ok(None)
    }

    fn definition(&mut self, key: &str) -> DbResult<String> {
        let kind: String = redis::cmd("TYPE").arg(key).query(&mut self.conn).map_err(error)?;
        let ttl: i64 = redis::cmd("TTL").arg(key).query(&mut self.conn).map_err(error)?;
        let memory: Option<i64> = redis::cmd("MEMORY").arg("USAGE").arg(key).query(&mut self.conn).ok().flatten();
        let ttl = if ttl < 0 { "none".to_string() } else { format!("{ttl} s") };
        let memory = memory.map(|m| format!(" · {m} bytes")).unwrap_or_default();
        Ok(format!("{key}: {kind} · TTL {ttl}{memory}"))
    }

    fn set_manual(&mut self, manual: bool) -> DbResult<()> {
        if manual { Err(DbError::Refused("Redis has no transactions to keep open: use MULTI and EXEC".into())) } else { Ok(()) }
    }

    fn commit(&mut self) -> DbResult<()> {
        Ok(())
    }

    fn rollback(&mut self) -> DbResult<()> {
        Ok(())
    }

    fn begin(&mut self) -> DbResult<()> {
        Err(DbError::Refused("Redis has no transactions to keep open: use MULTI and EXEC".into()))
    }

    /// None to set: what is sent is known to read (`reads`).
    fn set_read_only(&mut self, _: bool) -> DbResult<()> {
        Ok(())
    }

    fn ping(&mut self) -> bool {
        redis::cmd("PING").query::<String>(&mut self.conn).is_ok()
    }

    fn run(&mut self, line: &str, sink: &mut dyn Sink) -> DbResult<()> {
        let words = words(line).map_err(DbError::Refused)?;
        let Some((name, args)) = words.split_first() else { return Ok(()) };
        // Would take the connection over, and every answer after it.
        let upper = String::from_utf8_lossy(name).to_ascii_uppercase();
        if matches!(upper.as_str(), "SUBSCRIBE" | "PSUBSCRIBE" | "SSUBSCRIBE" | "MONITOR") {
            return Err(DbError::Refused(format!("{upper} streams without end: use redis-cli in a terminal")));
        }
        let mut command = redis::cmd(&upper);
        for arg in args {
            command.arg(arg.as_slice());
        }
        let value: Value = command.query(&mut self.conn).map_err(error)?;
        let with_scores = args.iter().any(|a| a.eq_ignore_ascii_case(b"WITHSCORES"));
        let paired = match upper.as_str() {
            "HGETALL" => Some(["field", "value"]),
            "CONFIG" if args.first().is_some_and(|a| a.eq_ignore_ascii_case(b"GET")) => Some(["name", "value"]),
            "ZRANGE" | "ZREVRANGE" | "ZRANGEBYSCORE" | "ZREVRANGEBYSCORE" if with_scores => Some(["member", "score"]),
            _ => None,
        };
        let (columns, rows) = table(&value, paired);
        let info = columns.iter().map(|name| ColumnInfo { name: (*name).to_string(), kind: Kind::Text, source: None }).collect();
        if sink.columns(info) == Flow::Go {
            for row in rows {
                let bytes = row.iter().map(|c| c.shown().len()).sum();
                if sink.row(row.into_boxed_slice() as Row, bytes) == Flow::Stop {
                    break;
                }
            }
        }
        sink.done(0);
        Ok(())
    }

    fn redis(&mut self) -> Option<&mut redis::Connection> {
        Some(&mut self.conn)
    }

    fn stopper(&self) -> Arc<dyn Stop> {
        self.stopper.clone()
    }

    fn encrypted(&self) -> bool {
        self.encrypted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_server_is_told_from_one_that_wants_tls() {
        use std::io::{Read as _, Write as _};
        let server = |answer: &'static [u8]| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 16]);
                let _ = stream.write_all(answer);
            });
            port
        };
        assert!(speaks_plain("127.0.0.1", server(b"+PONG\r\n")));
        assert!(speaks_plain("127.0.0.1", server(b"-NOAUTH Authentication required.\r\n")));
        assert!(!speaks_plain("127.0.0.1", server(&[0x15, 3, 1, 0, 2, 2, 70])), "a TLS alert");
        assert!(!speaks_plain("127.0.0.1", server(b"")), "closed");
    }

    fn parsed(line: &str) -> Vec<String> {
        words(line).unwrap().into_iter().map(|w| String::from_utf8(w).unwrap()).collect()
    }

    #[test]
    fn a_line_parts_as_redis_cli_parts_it() {
        assert_eq!(parsed("SET key \"a b\\n\" 'it\\'s'"), ["SET", "key", "a b\n", "it's"]);
        assert_eq!(parsed("  GET   k  "), ["GET", "k"]);
        assert_eq!(parsed("SET k \"\""), ["SET", "k", ""]);
        assert!(words("GET \"open").is_err());
    }

    #[test]
    fn a_command_not_known_to_read_counts_as_a_write() {
        for line in ["get k", "HGETALL h", "config get maxmemory", "SCAN 0"] {
            assert!(reads(line), "{line}");
        }
        for line in ["SET k v", "DEL k", "CONFIG SET a b", "EVAL 'return 1' 0", "FLUSHALL", "GETDEL k", "GET \"open", ""] {
            assert!(!reads(line), "{line}");
        }
    }

    #[test]
    fn an_answer_is_a_table() {
        let (columns, rows) = table(&Value::Array(vec![Value::Int(5), Value::Nil]), None);
        assert_eq!(columns, ["#", "value"]);
        assert_eq!(rows[1][1], Cell::Null);
        assert_eq!(table(&Value::Okay, None).1[0][0], Cell::Text("OK".into()));
        let (columns, rows) = table(&Value::Array(vec![Value::Int(1), Value::Int(2), Value::Int(3), Value::Int(4)]), Some(["field", "value"]));
        assert_eq!((columns, rows.len()), (vec!["field", "value"], 2));
    }
}
