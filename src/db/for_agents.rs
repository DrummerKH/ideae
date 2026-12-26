//! A query an agent asks for, through ideae's MCP server: only on
//! connections the user opened to agents (one, or several tenants at once),
//! one statement that reads, run once the user has seen it and said so
//! (`task/db_ask.rs`), on each in a transaction that cannot write, on a
//! connection of its own; its first rows told as text, personal data masked
//! where the connection says so (`mask`): what an agent is told goes on to
//! its model's servers.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::{
    backend::{self, ColumnInfo, ColumnSource, Flow, Sink},
    config::{self, Connection, Driver},
    mask::{self, Masker},
    statement,
    value::{Cell, Row},
};

/// Rows told; past them the statement is stopped.
pub const MOST_ROWS: usize = 200;
/// Characters of one value told.
const MOST_CELL: usize = 300;
/// Characters of the whole answer, shared by the targets.
pub const MOST_TEXT: usize = 60_000;
/// Targets of one question.
pub const MOST_TARGETS: usize = 20;
/// How long it may run before it is stopped.
const MOST_TIME: Duration = Duration::from_secs(120);
/// Characters of a statement an agent may ask for.
const MOST_SQL: usize = 20_000;

/// The first words a statement that only reads starts with.
const READING: [&str; 8] = ["select", "with", "show", "explain", "describe", "desc", "values", "table"];

/// Words of a statement that changes data or writes somewhere, at any depth: Postgres's write in a `WITH`, `FOR
/// UPDATE`, `EXPLAIN ANALYZE DELETE …`, `SELECT … INTO`.
const WRITING: [&str; 6] = ["insert", "update", "delete", "merge", "call", "into"];

/// Functions that do more than read whatever the transaction: they end sessions, reach other servers or the server's
/// own files, take locks that outlive it, write what no rollback undoes, or run a statement given as text (which no
/// word of this one shows). No such list is whole: a login that can only read is the wall (docs/databases.md).
const ACTING: &[&str] = &[
    "pg_terminate_backend",
    "pg_cancel_backend",
    "pg_reload_conf",
    "pg_rotate_logfile",
    "pg_switch_wal",
    "pg_promote",
    "pg_start_backup",
    "pg_stop_backup",
    "pg_stat_file",
    "pg_current_logfile",
    "pg_wal_replay_pause",
    "pg_wal_replay_resume",
    "pg_replication_slot_advance",
    "pg_replication_origin_create",
    "pg_replication_origin_drop",
    "pg_replication_origin_advance",
    "pg_replication_origin_session_setup",
    "pg_replication_origin_session_reset",
    "pg_replication_origin_xact_setup",
    "pg_stat_statements_reset",
    "pg_truncate_visibility_map",
    "pg_background_launch",
    "query_to_xml",
    "query_to_xmlschema",
    "query_to_xml_and_xmlschema",
    "cursor_to_xml",
    "ts_stat",
    "ts_rewrite",
    "http",
    "http_get",
    "http_post",
    "http_put",
    "http_patch",
    "http_delete",
    "http_head",
    "aws_lambda",
    "aws_s3",
    "setval",
    "nextval",
    "load_file",
    "get_lock",
    "release_lock",
    "release_all_locks",
    "sys_exec",
    "sys_eval",
    "lambda_sync",
    "lambda_async",
    "audit_log_rotate",
];

/// Families of them, by how their names start.
const ACTING_KINDS: &[&str] = &[
    "pg_stat_reset",
    "pg_ls_",
    "pg_logical_",
    "pg_create_",
    "pg_copy_",
    "pg_drop_",
    "pg_backup_",
    "pg_file_",
    "pg_read_",
    "pg_advisory_",
    "pg_try_advisory_",
    "lo_",
    "dblink",
    "heap_force_",
    "asynchronous_connection_failover_",
    "group_replication_",
    "keyring_",
    "version_tokens_",
    "audit_log_filter_",
    "audit_log_encryption_",
];

/// The connections agents may ask for, as an agent is told of them: no address, no login.
pub fn listed() -> Result<String, String> {
    let open: Vec<Connection> = config::list().into_iter().filter(|c| c.agents && c.driver != Driver::Redis).collect();
    if open.is_empty() {
        return Err("No database connection is open to agents: the user allows one in its form in ideae (Agents: May ask).".into());
    }
    let mut text = String::from("Connections you may ask run_sql for (each query is shown to the user first):\n");
    for c in open {
        text.push_str(&format!("- {} ({}", c.name, c.driver.name()));
        if let Some(database) = &c.database {
            text.push_str(&format!(", database {database}"));
        }
        if c.production {
            text.push_str(", production");
        }
        if c.masks() {
            text.push_str(", personal data masked");
        }
        text.push_str(")\n");
    }
    Ok(text)
}

/// The connection of that name an agent may ask for: among those open to agents, by its name as written, else in
/// another case; one alone (names are not unique: an import keeps them as they were).
pub fn open_to_agents(name: &str) -> Result<Connection, String> {
    let all = config::list();
    let open: Vec<&Connection> = all.iter().filter(|c| c.agents && c.driver != Driver::Redis).collect();
    let exact: Vec<&&Connection> = open.iter().filter(|c| c.name == name).collect();
    let found = if exact.is_empty() { open.iter().filter(|c| c.name.eq_ignore_ascii_case(name)).collect() } else { exact };
    match found.as_slice() {
        [one] => Ok((**one).clone()),
        [] if all.iter().any(|c| c.name.eq_ignore_ascii_case(name) && c.driver == Driver::Redis) => Err("Redis is not open to agents: only MySQL and PostgreSQL.".into()),
        [] if all.iter().any(|c| c.name.eq_ignore_ascii_case(name)) => Err(format!("{name} is not open to agents: the user allows that in its form in ideae.")),
        [] => Err(format!("No connection is named {name}: the databases tool lists those you may ask for.")),
        _ => Err(format!("Several connections open to agents are named {name}: the user tells them apart by their names in ideae.")),
    }
}

/// Where a statement is to run: a connection, and a database of it or its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub connection: Connection,
    pub database: Option<String>,
}

impl Target {
    /// As a notice names it: the connection, and the database when it is not the connection's own.
    pub fn label(&self) -> String {
        match &self.database {
            Some(database) if self.connection.database.as_ref() != Some(database) => format!("{} · {database}", self.connection.name),
            _ => self.connection.name.clone(),
        }
    }

    /// The database it runs in.
    pub fn database(&self) -> Option<&str> {
        self.database.as_deref().or(self.connection.database.as_deref())
    }

    /// Its kind and the database it runs in: `PostgreSQL · database core`.
    pub fn kind(&self) -> String {
        match self.database() {
            Some(database) => format!("{} · database {database}", self.connection.driver.name()),
            None => self.connection.driver.name().to_string(),
        }
    }

    /// Where it ran, as the agent is told: its name and kind, no address.
    pub fn place(&self) -> String {
        format!("{} · {}", self.connection.name, self.kind())
    }
}

/// What an agent asks to run (`run_sql`'s arguments), checked before the user is asked: its targets, each open to
/// agents, and its statement, one that reads as each one's server reads it.
pub fn checked(args: &serde_json::Value) -> Result<(Vec<Target>, String), String> {
    let sql = args.get("sql").and_then(serde_json::Value::as_str).unwrap_or("");
    if sql.trim().is_empty() {
        return Err("A statement is needed.".into());
    }
    let (mut targets, mut statement) = (Vec::new(), String::new());
    for (name, database) in named_targets(args)? {
        let connection = open_to_agents(&name)?;
        statement = reading_statement(sql, connection.driver).map_err(|e| format!("{}: {e}", connection.name))?;
        let target = Target { connection, database };
        // Two names of one connection (`EU`, `eu`).
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    Ok((targets, statement))
}

/// The targets an agent names: `targets` (a list of `{connection, database}`), or `connection` and `database`;
/// each once, at most [`MOST_TARGETS`].
pub fn named_targets(args: &serde_json::Value) -> Result<Vec<(String, Option<String>)>, String> {
    let text = |value: &serde_json::Value, key: &str| value.get(key).and_then(serde_json::Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let mut once: Vec<(String, Option<String>)> = Vec::new();
    // Each once; bounded as they are read: a list of thousands is not read through.
    let mut add = |target: (String, Option<String>)| {
        if once.contains(&target) {
            return Ok(());
        }
        if once.len() == MOST_TARGETS {
            return Err(format!("At most {MOST_TARGETS} targets at once."));
        }
        once.push(target);
        Ok(())
    };
    match args.get("targets").and_then(serde_json::Value::as_array) {
        Some(targets) => {
            for target in targets {
                let Some(connection) = text(target, "connection") else { return Err("Each target needs a connection.".into()) };
                add((connection, text(target, "database")))?;
            }
        }
        None => {
            if let Some(connection) = text(args, "connection") {
                add((connection, text(args, "database")))?;
            }
        }
    }
    match once.is_empty() {
        true => Err("A connection (or targets) is needed: the databases tool lists those you may ask for.".into()),
        false => Ok(once),
    }
}

/// The one statement of `sql` an agent may have run, or why not. What a server could read as more than one
/// statement, or otherwise than it is read here, is refused whole, not read as that server would: a second one could
/// end the read-only transaction (`…; COMMIT; DELETE …`), and quotes, backslashes and comments read otherwise by
/// server and setting (Postgres's `$$`, MySQL's `/*! … */`) could hide it.
pub fn reading_statement(sql: &str, driver: Driver) -> Result<String, String> {
    if sql.trim().chars().count() > MOST_SQL {
        return Err(format!("At most {MOST_SQL} characters."));
    }
    only_reads(sql, driver)
}

/// The same of a statement of any length: production's lock asks it of the user's own too (`guard::reads`).
pub fn only_reads(sql: &str, driver: Driver) -> Result<String, String> {
    let trimmed = sql.trim();
    // Lines end with `\n` alone, as every server reads them: MySQL's comment goes on past a `\r`, Postgres's does not.
    let text = &trimmed.strip_suffix(';').map_or(trimmed, str::trim_end).replace("\r\n", "\n");
    if text.contains('\r') {
        return Err("A carriage return alone ends a line for one server and not another: lines with \\n, please.".into());
    }
    if text.is_empty() {
        return Err("No statement given.".into());
    }
    if text.contains(';') {
        return Err("One statement at a time: a `;` only at its end (in a string, chr(59), or char(59) on MySQL).".into());
    }
    // Invisible and direction-changing characters too: what the user reads would not be what runs.
    let unseen = |c: char| matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    if text.chars().any(|c| (c.is_control() && !matches!(c, '\t' | '\n')) || unseen(c)) {
        return Err("A control or invisible character is in it: the statement in plain text, please.".into());
    }
    // A backslash before a quote ends a string or not by a server's settings; anywhere else it is the string's.
    if ["\\'", "\\\"", "\\`"].iter().any(|q| text.contains(q)) {
        return Err("A backslash before a quote reads otherwise by a server's settings: chr(39), or char(39) on MySQL.".into());
    }
    // MySQL's and MariaDB's comments that run.
    if ["/*!", "/*M!", "/*m!"].iter().any(|c| text.contains(c)) {
        return Err("MySQL runs what is in /*! … */: without it, please.".into());
    }
    if driver == Driver::Postgres && dollar_quoted(text) {
        return Err("A string in dollars ($$ … $$) is not read for an agent: in single quotes, please.".into());
    }
    let words = words(text, driver);
    // Postgres's escapes in a name or a string (`U&"…"`) can spell any word.
    if words.iter().any(|w| w.text == "u&") {
        return Err("Unicode escapes (U&\"…\") are not read for an agent: the name as it is, please.".into());
    }
    // Its own words, not what is quoted (`action = "delete"`, MySQL's string): those name nothing it does but a call.
    let own: Vec<&Word> = words.iter().filter(|w| !w.quoted).collect();
    // In brackets as a whole (`(SELECT 1) UNION ALL (SELECT 2)`), by its first word wherever it is.
    let first = match text.starts_with('(') {
        true => own.iter().find(|w| w.text != ","),
        false => own.iter().find(|w| w.depth == 0 && w.text != ","),
    };
    if !first.is_some_and(|w| READING.contains(&w.text.as_str())) {
        return Err("Only a statement that reads runs for an agent: SELECT, WITH, SHOW, EXPLAIN, DESCRIBE.".into());
    }
    // Locking reads (`FOR SHARE`, `LOCK IN SHARE MODE`, `FOR KEY SHARE`): MySQL takes them in a read-only transaction
    // too, and holds writers off till it ends. Not `key, share` of a list.
    let locks = own.windows(2).any(|pair| matches!(pair[0].text.as_str(), "for" | "in" | "key") && pair[1].text == "share" && pair[0].depth == pair[1].depth);
    if locks || own.iter().any(|w| WRITING.contains(&w.text.as_str())) {
        return Err("Only a statement that reads runs for an agent: this one changes data, writes somewhere or locks rows.".into());
    }
    if let Some(w) = words.iter().find(|w| ACTING.contains(&w.text.as_str()) || ACTING_KINDS.iter().any(|kind| w.text.starts_with(kind))) {
        return Err(format!("{} does more than read: it is not run for an agent.", w.text));
    }
    Ok(text.to_string())
}

/// A word of a statement as [`words`] reads it.
struct Word {
    /// In lower case; `,` and Postgres's `u&` are words too.
    text: String,
    /// How deep in brackets.
    depth: usize,
    /// Quoted (`"…"`, `` `…` ``): a name, or MySQL's string.
    quoted: bool,
}

/// A statement's words outside its strings and comments, in lower case, each with how deep in brackets it is; as its
/// server reads them: `#` a comment on MySQL (an operator on Postgres), `--` one on MySQL only before a space (always on
/// Postgres), Postgres's comments nested, backticks MySQL's quotes. A name in quotes (`"pg_terminate_backend"(…)`,
/// `` `get_lock`(…) ``) is a word too, marked so, and so is what follows a number it runs into (`1.0into`,
/// `1.e5into`). What reads otherwise by a setting is refused before ([`reading_statement`]): a `\r` alone among them.
fn words(sql: &str, driver: Driver) -> Vec<Word> {
    let bytes = sql.as_bytes();
    let mysql = driver == Driver::MySql;
    let line_end = |from: usize| bytes.get(from..).and_then(|rest| rest.iter().position(|b| *b == b'\n')).map_or(bytes.len(), |at| from + at);
    let word_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80;
    let (mut out, mut depth, mut at) = (Vec::new(), 0usize, 0);
    while at < bytes.len() {
        match bytes[at] {
            quote @ (b'\'' | b'"' | b'`') if quote != b'`' || mysql => {
                // Past its closing quote, a doubled one being of its text.
                let start = at + 1;
                at = start;
                while at < bytes.len() && !(bytes[at] == quote && bytes.get(at + 1) != Some(&quote)) {
                    at += if bytes[at] == quote { 2 } else { 1 };
                }
                // A name, or MySQL's string under ANSI_QUOTES: whatever it says, a word of it.
                if quote != b'\'' {
                    let (one, two) = if quote == b'"' { ("\"", "\"\"") } else { ("`", "``") };
                    let name = sql.get(start..at.min(bytes.len())).unwrap_or("").replace(two, one);
                    out.push(Word { text: name.to_ascii_lowercase(), depth, quoted: true });
                }
                at += 1;
            }
            b'#' if mysql => at = line_end(at),
            b'-' if bytes.get(at + 1) == Some(&b'-') && (!mysql || bytes.get(at + 2).is_none_or(u8::is_ascii_whitespace)) => at = line_end(at),
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                let mut open = 1usize;
                at += 2;
                while at < bytes.len() && open > 0 {
                    if bytes.get(at..at + 2) == Some(b"*/") {
                        open -= 1;
                        at += 2;
                    } else if !mysql && bytes.get(at..at + 2) == Some(b"/*") {
                        open += 1;
                        at += 2;
                    } else {
                        at += 1;
                    }
                }
            }
            b'(' => {
                depth += 1;
                at += 1;
            }
            b',' => {
                out.push(Word { text: ",".into(), depth, quoted: false });
                at += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                at += 1;
            }
            b if word_byte(b) => {
                let start = at;
                // A number goes on through its dot (`1.e5`).
                let number = b.is_ascii_digit();
                while at < bytes.len() && (word_byte(bytes[at]) || (number && bytes[at] == b'.')) {
                    at += 1;
                }
                let word = sql.get(start..at).unwrap_or("").to_ascii_lowercase();
                // A number runs into the word after it (`1.0into`, `1e0into`, `0x1into`): each word that could start in it.
                if number {
                    for (i, c) in word.char_indices().skip(1) {
                        if c.is_ascii_alphabetic()
                            && let Some(rest) = word.get(i..)
                        {
                            out.push(Word { text: rest.to_string(), depth, quoted: false });
                        }
                    }
                }
                // Postgres's `U&'…'`, `U&"…"`.
                if !mysql && word == "u" && bytes.get(at) == Some(&b'&') {
                    out.push(Word { text: "u&".into(), depth, quoted: false });
                }
                out.push(Word { text: word, depth, quoted: false });
            }
            _ => at += 1,
        }
    }
    out
}

/// Whether Postgres would read a string in dollars in it (`$$…$$`, `$tag$…$tag$`): a `$` not after a word's
/// character, then another or a tag and one. Not a parameter (`$1`).
fn dollar_quoted(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    let word_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
    (0..bytes.len()).any(|at| {
        if bytes[at] != b'$' || (at > 0 && (word_byte(bytes[at - 1]) || bytes[at - 1] == b'$')) {
            return false;
        }
        let mut end = at + 1;
        if bytes.get(end).is_some_and(|b| b.is_ascii_digit()) {
            return false;
        }
        while bytes.get(end).is_some_and(|b| word_byte(*b)) {
            end += 1;
        }
        bytes.get(end) == Some(&b'$')
    })
}

/// Told of a target stopped by its task's end or a lock of production, or left before it ran.
pub const STOPPED: &str = "Not run to its end: stopped in ideae (the task paused or closed, or production locked again for it).";

/// An error on the way to the server as the agent is told it: the addresses and logins of the connection and its
/// bastion, and any IPv4 address, left out (the agent is told no address, no login).
fn unnamed(said: &str, connection: &Connection) -> String {
    let mut names: Vec<&str> = vec![connection.host.as_str(), connection.user.as_str()];
    if let Some(hop) = &connection.ssh {
        names.extend([hop.host.as_str(), hop.user.as_str()]);
    }
    names.retain(|name| !name.is_empty());
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    let mut told = said.to_string();
    for name in names {
        told = whole_word_replaced(&told, name, "…");
    }
    ipv4_replaced(&told)
}

/// `text` with `word` replaced where it is whole: not part of a longer name (`me` in `message`).
pub(crate) fn whole_word_replaced(text: &str, word: &str, by: &str) -> String {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, _) in text.match_indices(word) {
        if at < from {
            continue;
        }
        let end = at + word.len();
        // A dot is a name's only between its letters (`db.example`), not a sentence's end.
        let mut back = text.get(..at).unwrap_or("").chars().rev();
        let before = match back.next() {
            Some('.') => back.next().is_some_and(part),
            c => c.is_some_and(part),
        };
        let mut ahead = text.get(end..).unwrap_or("").chars();
        let after = match ahead.next() {
            Some('.') => ahead.next().is_some_and(part),
            c => c.is_some_and(part),
        };
        if before || after {
            continue;
        }
        out.push_str(text.get(from..at).unwrap_or(""));
        out.push_str(by);
        from = end;
    }
    out.push_str(text.get(from..).unwrap_or(""));
    out
}

/// IPv4 addresses (four numbers of up to three digits, dotted) as `…`.
pub(crate) fn ipv4_replaced(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut at, mut from) = (0, 0);
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() || (at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'.')) {
            at += 1;
            continue;
        }
        let mut end = at;
        let mut parts = 0;
        loop {
            let digits = bytes.get(end..).map_or(0, |rest| rest.iter().take_while(|b| b.is_ascii_digit()).count());
            if digits == 0 || digits > 3 {
                break;
            }
            end += digits;
            parts += 1;
            if parts == 4 || bytes.get(end) != Some(&b'.') || !bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
                break;
            }
            end += 1;
        }
        if parts == 4 && !bytes.get(end).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'.') {
            out.push_str(text.get(from..at).unwrap_or(""));
            out.push('…');
            from = end;
            at = end;
        } else {
            at = end.max(at + 1);
        }
    }
    out.push_str(text.get(from..).unwrap_or(""));
    out
}

struct Collect {
    /// Each column's name, and the table's column it reads where the server says.
    columns: Vec<(String, Option<ColumnSource>)>,
    rows: Vec<Row>,
    /// More rows were there than are told.
    cut: bool,
}

impl Sink for Collect {
    fn columns(&mut self, columns: Vec<ColumnInfo>) -> Flow {
        // The first result only: one statement has one.
        if self.columns.is_empty() {
            self.columns = columns.into_iter().map(|c| (c.name, c.source)).collect();
        }
        Flow::Go
    }

    fn row(&mut self, row: Row, _: usize) -> Flow {
        if self.rows.len() >= MOST_ROWS {
            self.cut = true;
            return Flow::Stop;
        }
        self.rows.push(row);
        Flow::Go
    }

    fn done(&mut self, _: u64) {}
}

/// Runs `sql` (one statement that reads, as [`reading_statement`] gave it) on
/// a connection of its own, in a transaction that cannot write, rolled back
/// after; blocks, so off the UI thread.
/// `most_text`: characters the rows may take of the answer. `stop`: set, its task was paused or closed: the
/// statement is stopped where it is.
pub fn run(connection: &Connection, password: Option<String>, database: Option<String>, sql: &str, most_text: usize, stop: Arc<AtomicBool>) -> Result<String, String> {
    if stop.load(Ordering::Acquire) {
        return Err(STOPPED.into());
    }
    // Its key first: masked, nothing runs that could not be told so.
    let masker = match connection.masks() {
        true => Some(Masker::new(&mask::key().map_err(|e| format!("Not run: {e}"))?, &mask::columns_of(connection.driver, connection.masked_columns.as_deref()))),
        false => None,
    };
    let tunnel = connection.ssh.as_ref().map(|hop| super::tunnel::open(hop, &connection.host, connection.port)).transpose().map_err(|e| format!("The bastion: {}", unnamed(&e.to_string(), connection)))?;
    let mut db = backend::connect(connection, tunnel.as_deref(), password, database).map_err(|e| format!("Could not connect: {}", unnamed(&e.to_string(), connection)))?;
    let mut nothing = Collect { columns: Vec::new(), rows: Vec::new(), cut: false };
    // Both servers say it so; neither then writes a table, whatever the statement turns out to be.
    db.run("START TRANSACTION READ ONLY", &mut nothing).map_err(|e| format!("Could not begin a read-only transaction: {}", unnamed(&e.to_string(), connection)))?;
    // The server's own limit too: a cancel from here cannot reach it once this machine has gone (quit, asleep).
    let limits = match connection.driver {
        Driver::Postgres => vec![format!("SET LOCAL statement_timeout = {}", MOST_TIME.as_millis())],
        // MySQL's in milliseconds, MariaDB's in seconds: each refuses the other's.
        _ => vec![format!("SET SESSION max_execution_time = {}", MOST_TIME.as_millis()), format!("SET SESSION max_statement_time = {}", MOST_TIME.as_secs())],
    };
    for limit in limits {
        let _ = db.run(&limit, &mut nothing);
    }
    // Stopped while it connected: a cancel sent before the statement would stop nothing.
    if stop.load(Ordering::Acquire) {
        let _ = db.run("ROLLBACK", &mut nothing);
        return Err(STOPPED.into());
    }
    let done = Arc::new(AtomicBool::new(false));
    {
        let (done, stopper, stop) = (done.clone(), db.stopper(), stop.clone());
        std::thread::spawn(move || {
            let until = Instant::now() + MOST_TIME;
            // Past its time or its task's end, stopped again until it has (one sent as it began may miss it), less
            // often each time: each is a connection of its own to the server.
            let (mut next, mut every) = (Instant::now(), Duration::from_millis(500));
            while !done.load(Ordering::Acquire) {
                if (Instant::now() >= until || stop.load(Ordering::Acquire)) && Instant::now() >= next {
                    let _ = stopper.stop();
                    next = Instant::now() + every;
                    every = (every * 2).min(Duration::from_secs(10));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
    }
    let started = Instant::now();
    let mut result = Collect { columns: Vec::new(), rows: Vec::new(), cut: false };
    let ran = db.run(sql, &mut result);
    let took = started.elapsed();
    done.store(true, Ordering::Release);
    let _ = db.run("ROLLBACK", &mut nothing);
    match ran {
        Ok(()) => Ok(told(&result, took, most_text, masker.as_ref(), sql, connection.driver)),
        Err(backend::DbError::Interrupted) if stop.load(Ordering::Acquire) => Err(STOPPED.into()),
        Err(backend::DbError::Interrupted) => Err(format!("Stopped after {} s: it ran too long.", MOST_TIME.as_secs())),
        // A server's error can quote a value, and name the login and the machine (`denied to user 'me'@'10.…'`).
        Err(e) => {
            let said = format!("The server said: {}", unnamed(&e.to_string(), connection));
            Err(masker.map_or(said.clone(), |m| m.error(&said)))
        }
    }
}

/// The rows as an agent reads them: a line of column names, then a line per row, tab-separated; personal data
/// masked by `masker`, before a long value is cut (a cut could leave half an email unseen). Masked: a person's
/// column whole; a column of an expression (no table's column) whole where its text is text and the statement names
/// a person's column (`first_name || ' ' || last_name AS client`); bytes whole; a statement's text (another
/// session's query) by its quoted values; numbers as they are (an id is no card); the rest as text.
fn told(result: &Collect, took: Duration, most_text: usize, masker: Option<&Masker>, sql: &str, driver: Driver) -> String {
    let masked = if masker.is_some() { " · personal data masked" } else { "" };
    let mut text = match (result.columns.is_empty(), result.cut) {
        (true, _) => format!("Done, no rows · {} ms\n", took.as_millis()),
        (false, true) => format!("The first {} rows (there are more) · {} ms{masked}\n", result.rows.len(), took.as_millis()),
        (false, false) => format!("{} row{} · {} ms{masked}\n", result.rows.len(), if result.rows.len() == 1 { "" } else { "s" }, took.as_millis()),
    };
    if result.columns.is_empty() {
        return text;
    }
    text.push_str(&result.columns.iter().map(|(name, _)| cell_text(name)).collect::<Vec<_>>().join("\t"));
    text.push('\n');
    let words = statement::top_words(sql);
    let first = words.first().map_or("", String::as_str);
    // MySQL's `SHOW CREATE USER` writes the password's hash in its text, which `authentication_string` masks.
    let creates_user = first == "show" && words.get(1).is_some_and(|w| w == "create") && words.get(2).is_some_and(|w| w == "user");
    let whole: Vec<bool> = result.columns.iter().map(|(name, source)| masker.is_some_and(|m| creates_user || m.masks_column(name, source.as_ref()))).collect();
    // A plan, a server's settings: no row's values.
    let tells_rows = !matches!(first, "explain" | "show" | "describe" | "desc");
    // Each column of an expression by its own item of the list where the list is read (`max(created_at)` is not
    // masked for a `WHERE email = …`); else by the list as a whole.
    let items = select_items(sql).filter(|items| items.len() == result.columns.len());
    let item = |column: usize| items.as_ref().and_then(|items| items.get(column).copied());
    let list = select_list(sql).unwrap_or(sql);
    // A column read through a CTE, a subquery or another branch of a union has no item of its own in the top list
    // (`WITH x AS (SELECT first_name || … AS client …) SELECT client FROM x`): where the statement names a person's
    // column anywhere, unsure of it.
    let all = self::words(sql, driver);
    let nested = all.iter().any(|w| !w.quoted && ((w.depth > 0 && w.text == "select") || (w.depth == 0 && matches!(w.text.as_str(), "union" | "intersect" | "except"))));
    let anywhere = nested && masker.is_some_and(|m| m.names_a_person(sql));
    let expression: Vec<Expression> = result
        .columns
        .iter()
        .enumerate()
        .map(|(column, (_, source))| match (masker, source) {
            (Some(m), None) if tells_rows => match item(column) {
                Some(item) if counts(item) => Expression::Plain,
                Some(item) if m.names_a_person(item) => Expression::Masked,
                Some(_) if anywhere => Expression::Unsure,
                Some(_) => Expression::Plain,
                None if anywhere || m.names_a_person(list) => Expression::Unsure,
                None => Expression::Plain,
            },
            _ => Expression::Plain,
        })
        .collect();
    // Another session's statements: in their columns, read through an expression (`left(query, 200)`) too, and all
    // of `SHOW ENGINE … STATUS`.
    let engine = first == "show" && words.get(1).is_some_and(|w| w == "engine");
    let statement: Vec<bool> = result
        .columns
        .iter()
        .enumerate()
        .map(|(column, (name, source))| masker.is_some_and(|m| engine || m.is_statement(name, source.as_ref()) || (source.is_none() && item(column).is_some_and(|item| m.names_a_statement(item)))))
        .collect();
    // Read through a nested select with no item of its own: a statement where the statement names one and no person's
    // column (`WITH a AS (SELECT left(query, 200) q …) SELECT q FROM a`); where it names a person's, unsure.
    let statement_through = nested && !anywhere && masker.is_some_and(|m| m.names_a_statement(sql));
    let of = |flags: &[bool], column: usize| flags.get(column).copied().unwrap_or(false);
    let source_of = |column: usize| result.columns.get(column).and_then(|(_, source)| source.as_ref());
    let mut length = text.chars().count();
    for (ix, row) in result.rows.iter().enumerate() {
        let line = row
            .iter()
            .enumerate()
            .map(|(column, cell)| {
                let shown = cell.shown();
                let told = match (masker, cell) {
                    (None, _) | (Some(_), Cell::Null) => shown,
                    (Some(_), _) if shown.is_empty() => shown,
                    // A flag of a person's data is not it (`email IS NULL AS no_email`).
                    (Some(_), _) if matches!(&*shown, "t" | "f" | "true" | "false") => shown,
                    (Some(m), _) if of(&whole, column) => m.whole(&shown).into(),
                    // A user's password hash in a grant's text (`SHOW GRANTS` of MariaDB, of MySQL before 5.7).
                    (Some(m), Cell::Text(_)) if first == "show" && shown.to_ascii_lowercase().contains("identified") => m.text(&m.secrets(&shown)).into(),
                    (Some(m), Cell::Bytes(_)) => m.token(&shown).into(),
                    (Some(m), _) if expression.get(column) == Some(&Expression::Masked) => m.whole(&shown).into(),
                    // Unsure of which item it is: what is no person's (a status, a time of a day, an amount, a uuid, a
                    // count of up to six digits) as it is; a date alone, digits alone (a code, a phone) and the rest
                    // masked. A statement's text by its own item, as a statement.
                    (Some(m), _) if expression.get(column) == Some(&Expression::Unsure) && !(of(&statement, column) && matches!(cell, Cell::Text(_))) => {
                        let small = matches!(cell, Cell::Int(_) | Cell::UInt(_)) && shown.trim_start_matches('-').len() <= 6;
                        if small || mask::no_person_s(&shown) { shown } else { m.whole(&shown).into() }
                    }
                    (Some(_), Cell::Int(_) | Cell::UInt(_) | Cell::Decimal(_) | Cell::Float(_)) => shown,
                    (Some(m), Cell::Text(_)) if of(&statement, column) || (statement_through && source_of(column).is_none()) => m.statement(&shown, driver).into(),
                    // A row of a table whole (`SELECT c FROM clients c`): its columns told apart by no name.
                    (Some(m), Cell::Text(_)) if source_of(column).is_none() && is_row(&shown) => m.whole(&shown).into(),
                    (Some(m), Cell::Text(_)) => m.text(&shown).into(),
                };
                cell_text(&told)
            })
            .collect::<Vec<_>>()
            .join("\t");
        length += line.chars().count() + 1;
        if length > most_text {
            text.push_str(&format!("… {} more rows not told: ask for fewer columns or rows\n", result.rows.len() - ix));
            break;
        }
        text.push_str(&line);
        text.push('\n');
    }
    text
}

/// How a column of an expression (no table's column) is masked.
#[derive(Clone, Copy, PartialEq)]
enum Expression {
    /// Its item names no person's column.
    Plain,
    /// Its item names one: whole, whatever its kind.
    Masked,
    /// Its item is not told apart (`*` in the list) and the list names one: whole where it is text of a person's kind.
    Unsure,
}

/// The top `SELECT`'s list as written, up to its `FROM` (or the end).
fn select_list(sql: &str) -> Option<&str> {
    let (start, end, _) = select_parts(sql)?;
    sql.get(start..end)
}

/// The items of the top `SELECT`'s list, as written; none where one is `*` (its columns are not told apart).
pub(crate) fn select_items(sql: &str) -> Option<Vec<&str>> {
    let (start, end, commas) = select_parts(sql)?;
    let mut items = Vec::new();
    let mut from = start;
    for at in commas.into_iter().chain([end]) {
        items.push(sql.get(from..at)?.trim());
        from = at + 1;
    }
    let first = items.first_mut()?;
    for word in ["distinct", "all"] {
        if first.len() > word.len() && first.get(..word.len()).is_some_and(|w| w.eq_ignore_ascii_case(word)) && first.get(word.len()..).is_some_and(|rest| rest.starts_with(char::is_whitespace)) {
            *first = first.get(word.len()..).unwrap_or("").trim_start();
        }
    }
    (!items.iter().any(|item| item.is_empty() || *item == "*" || item.ends_with(".*"))).then_some(items)
}

/// Where the top `SELECT`'s list starts and ends, and its commas: outside strings, comments and parentheses.
fn select_parts(sql: &str) -> Option<(usize, usize, Vec<usize>)> {
    let bytes = sql.as_bytes();
    let (mut at, mut depth, mut start, mut commas) = (0, 0usize, None, Vec::new());
    while at < bytes.len() {
        match bytes[at] {
            quote @ (b'\'' | b'"' | b'`') => {
                at += 1;
                while at < bytes.len() && !(bytes[at] == quote && bytes.get(at + 1) != Some(&quote)) {
                    at += if bytes[at] == quote { 2 } else { 1 };
                }
            }
            b'-' if bytes.get(at + 1) == Some(&b'-') => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at += 2;
                while at < bytes.len() && !(bytes[at] == b'*' && bytes.get(at + 1) == Some(&b'/')) {
                    at += 1;
                }
                at += 1;
            }
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 && start.is_some() => commas.push(at),
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let word_start = at;
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                if depth == 0 {
                    let word = sql.get(word_start..at).unwrap_or("").to_ascii_lowercase();
                    match (start, word.as_str()) {
                        (None, "select") => start = Some(at),
                        (Some(start), "from" | "into" | "where" | "group" | "order" | "limit" | "union" | "intersect" | "except" | "having" | "window" | "fetch" | "offset" | "for") => {
                            return Some((start, word_start, commas));
                        }
                        _ => {}
                    }
                }
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    start.map(|start| (start, bytes.len(), commas))
}

/// An item that counts or measures as a whole (`count(email)`, `length(name)::int AS n`): no person's data in what it
/// gives. Not one that only counts inside (`substr(iban, 1, length(iban) - 4)`).
pub(crate) fn counts(item: &str) -> bool {
    // Not `sum`, `avg` and the like: of one row they are its value (`sum(phone::bigint) … WHERE id = 5`).
    const COUNTING: [&str; 10] = ["count", "length", "char_length", "character_length", "octet_length", "bit_length", "array_length", "cardinality", "exists", "json_array_length"];
    let item = item.trim_start();
    let name_end = item.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(item.len());
    if !item.get(..name_end).is_some_and(|name| COUNTING.iter().any(|c| name.eq_ignore_ascii_case(c))) {
        return false;
    }
    let call = item.get(name_end..).unwrap_or("").trim_start();
    if !call.starts_with('(') {
        return false;
    }
    let mut depth = 0usize;
    let Some(close) = call.char_indices().find_map(|(at, c)| {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
        None
    }) else {
        return false;
    };
    // Then a cast and an alias at most.
    let mut rest = call.get(close + 1..).unwrap_or("").trim();
    while let Some(cast) = rest.strip_prefix("::") {
        let end = cast.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(cast.len());
        rest = cast.get(end..).unwrap_or("").trim_start();
    }
    let alias = rest.get(..2).filter(|a| a.eq_ignore_ascii_case("as") && rest.get(2..).is_some_and(|r| r.starts_with(char::is_whitespace))).map_or(rest, |_| rest.get(2..).unwrap_or("").trim_start());
    alias.is_empty() || alias.chars().all(|c| c.is_alphanumeric() || c == '_') || (alias.len() >= 2 && alias.starts_with('"') && alias.ends_with('"'))
}

/// A row of a table as Postgres writes it: `(1,Ann,Lee)`.
fn is_row(value: &str) -> bool {
    value.starts_with('(') && value.ends_with(')') && value.contains(',')
}

/// What the agent is told of its targets: one's own text, or of several a block each, headed by where it ran;
/// and whether any ran.
pub fn told_each(outcomes: Vec<(String, Result<String, String>)>) -> (String, bool) {
    let ran = outcomes.iter().any(|(_, outcome)| outcome.is_ok());
    let several = outcomes.len() > 1;
    let blocks: Vec<String> = outcomes
        .into_iter()
        .map(|(place, outcome)| match (several, outcome) {
            (false, Ok(text) | Err(text)) => text,
            (true, Ok(text)) => format!("== {place} ==\n{text}"),
            (true, Err(e)) => format!("== {place} ==\n{e}\n"),
        })
        .collect();
    (blocks.join("\n"), ran)
}

/// A value on one line of its row: tabs and line breaks written out, cut at [`MOST_CELL`] characters.
pub fn cell_text(value: &str) -> String {
    let mut out = String::new();
    for (count, c) in value.chars().enumerate() {
        if count == MOST_CELL {
            out.push('…');
            break;
        }
        match c {
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_statement_that_reads_runs() {
        let ok = |sql: &str| reading_statement(sql, Driver::Postgres);
        let my = |sql: &str| reading_statement(sql, Driver::MySql);
        assert_eq!(ok("  SELECT * FROM t WHERE a = 'x'  ;").unwrap(), "SELECT * FROM t WHERE a = 'x'");
        assert!(ok("with x as (select 1) select * from x").is_ok());
        assert!(ok("SHOW TABLES").is_ok() && ok("explain select 1").is_ok() && ok("DESCRIBE t").is_ok());
        assert!(ok("select 1; delete from t").unwrap_err().contains("One statement"), "a second statement could end the read-only transaction");
        assert!(ok("").unwrap_err().contains("No statement"));
        for writes in ["DELETE FROM t", "update t set a = 1", "insert into t values (1)", "with d as (select 1) delete from t", "COMMIT", "SET TRANSACTION READ WRITE", "drop table t", "call p()"] {
            assert!(ok(writes).is_err(), "{writes}");
        }
        assert!(ok("SELECT * INTO OUTFILE '/tmp/x' FROM t").is_err(), "it writes a file on the server");
        assert!(ok("select 'insert into' from t").is_ok(), "words in a string are not its words");
        // A `;` anywhere but at the end, whatever a server would read around it: what it hides could COMMIT and write.
        for hidden in [
            "EXPLAIN SELECT $$'$$; COMMIT; DELETE FROM t; --'",
            "EXPLAIN SELECT '\\'; COMMIT; DELETE FROM t; --'",
            "EXPLAIN SELECT 1 # 1; COMMIT; DELETE FROM t; SELECT 1\n+ 1",
            "EXPLAIN SELECT 1 --x'\n; COMMIT; DELETE FROM t; --'",
            "SELECT * FROM t WHERE a = ';'",
        ] {
            assert!(ok(hidden).is_err() && my(hidden).is_err(), "{hidden}");
        }
        assert!(my("SELECT 1 --\u{1}'\n; COMMIT; DELETE FROM t; SELECT 1 -- '").is_err(), "a control character after `--`");
        assert!(my("SELECT * FROM clients /*! INTO OUTFILE '/var/lib/mysql-files/c.csv' */").is_err(), "MySQL runs a versioned comment");
        assert!(ok("SELECT $tag$x$tag$").is_err() && ok("SELECT $1").is_ok(), "a string in dollars, not a parameter");
        assert!(ok(r"SELECT '\\'").is_err() && my(r"SELECT 'it\'s'").is_err(), "a backslash before a quote reads by a setting");
        assert!(ok(r"SELECT email ~ '\.ru$' FROM c").is_ok() && my(r"SELECT note LIKE '%\_%' FROM c").is_ok(), "one elsewhere is the string's");
        // Writes at any depth, a write under EXPLAIN ANALYZE, a locking read, functions that act.
        for nested in ["WITH d AS (DELETE FROM clients RETURNING *) SELECT * FROM d", "EXPLAIN ANALYZE DELETE FROM clients", "SELECT * FROM t FOR UPDATE", "SELECT dblink_exec('db', 'delete from t')", "SELECT pg_terminate_backend(42)", "SELECT LOAD_FILE('/etc/passwd')"] {
            assert!(ok(nested).is_err() && my(nested).is_err(), "{nested}");
        }
        // Comments as each server reads them: `#` is Postgres's operator, `--` without a space MySQL's minus twice.
        assert!(ok("SELECT 1 # 2").is_ok() && my("SELECT 1 # delete").is_ok());
        assert!(my("SELECT 1 --2, (select update)").is_err(), "on MySQL that is no comment");
        assert!(ok("SELECT 1 /* a /* nested */ delete */").is_ok() && my("SELECT 1 /* a /* nested */ delete */").is_err(), "Postgres nests comments, MySQL does not");
        assert!(ok(&format!("SELECT '{}'", "x".repeat(MOST_SQL))).is_err(), "bounded");
        // Found by a second look: a line's comment ending at `\r` on Postgres, a number running into a word, MariaDB's
        // comments that run, names in quotes, a statement given as text, a locking read.
        for hidden in [
            "SELECT --\rpg_terminate_backend(pid) FROM pg_stat_activity",
            "SELECT 1 AS x -- note\r, dblink_exec('dbname=core', 'DELETE FROM clients') AS y",
            "SELECT * FROM t WHERE id > 1.0into OUTFILE '/tmp/x'",
            "SELECT * FROM t WHERE id > 1e0into OUTFILE '/tmp/x'",
            "SELECT * FROM t WHERE id > .5into OUTFILE '/tmp/x'",
            "SELECT * FROM clients /*M! INTO OUTFILE '/tmp/c.csv' */",
            "SELECT \"pg_terminate_backend\"(pid) FROM pg_stat_activity",
            "SELECT query_to_xml('select pg_termin' || 'ate_backend(1)', true, false, '')",
            "SELECT * FROM t FOR SHARE",
            "SELECT * FROM t LOCK IN SHARE MODE",
        ] {
            assert!(ok(hidden).is_err() && my(hidden).is_err(), "{hidden}");
        }
        assert!(my("SELECT `get_lock`('x', 0)").is_err() && my("SELECT \"get_lock\"('x', 0)").is_err(), "a name in MySQL's quotes");
        assert!(ok(r#"SELECT U&"d\0061ta" FROM t"#).is_err() && ok("SELECT U&'x' FROM t").is_err(), "Postgres's escapes");
        assert!(ok("(SELECT 1) UNION ALL (SELECT 2)").is_ok() && ok("(DELETE FROM t)").is_err(), "in brackets as a whole");
        assert!(ok("SELECT market_share, share FROM t").is_ok(), "a column named share");
        assert!(ok("SELECT payload #>> '{a,b}', id::text FROM t WHERE note ILIKE '%x%' LIMIT 5").is_ok(), "Postgres's operators");
        // A third look: MySQL's comment goes on past a `\r`; a number through its dot; functions that write anyway (a
        // slot copied outlives the rollback, holding the server's WAL).
        for hidden in ["SELECT 1 #\r'\nDROP TABLE t -- '", "SELECT 1 -- \r'\nDROP TABLE t -- '", "SELECT 1.e5into OUTFILE '/tmp/z'", "SELECT asynchronous_connection_failover_add_source('ch', 'h', 3306, '', 50)", "SELECT pg_logical_emit_message(false, 'p', 'x')", "SELECT pg_background_launch('delete from t')", "SELECT * FROM pg_ls_waldir()", "SELECT pg_create_restore_point('x')", "SELECT setval('s', 1)", "SELECT pg_copy_physical_replication_slot('a', 'b')", "SELECT pg_copy_logical_replication_slot('a', 'b')"] {
            assert!(ok(hidden).is_err() && my(hidden).is_err(), "{hidden:?}");
        }
        assert_eq!(ok("SELECT 1\r\nFROM t").unwrap(), "SELECT 1\nFROM t", "a line's end as \\n");
        assert!(ok("SELECT 1 \u{202e} FROM t").is_err() && ok("SELECT\u{200b}1").is_err(), "invisible and direction-changing characters");
        // Not refused: MySQL's strings in double quotes, `U&` in a string, `key` and `share` of a list, a read of a view
        // of the server's.
        assert!(my("SELECT * FROM log WHERE action = \"delete\"").is_ok());
        assert!(ok("SELECT url FROM t WHERE url LIKE '%lang=ru&p=1%'").is_ok() && ok("SELECT key, share FROM kv").is_ok());
        assert!(ok("SELECT * FROM pg_replication_slots").is_ok() && ok("SELECT http_status FROM requests").is_ok());
    }

    #[test]
    fn targets_are_named_once_and_bounded() {
        use serde_json::json;
        assert_eq!(named_targets(&json!({ "connection": "eu", "database": "core" })).unwrap(), [("eu".to_string(), Some("core".to_string()))]);
        let many = named_targets(&json!({ "targets": [{ "connection": "eu" }, { "connection": "us", "database": "b" }, { "connection": "eu" }] })).unwrap();
        assert_eq!(many, [("eu".to_string(), None), ("us".to_string(), Some("b".to_string()))], "each once, in order");
        assert!(named_targets(&json!({ "targets": [{ "database": "x" }] })).is_err());
        assert!(named_targets(&json!({})).is_err());
        let too_many: Vec<_> = (0..=MOST_TARGETS).map(|n| json!({ "connection": format!("c{n}") })).collect();
        assert!(named_targets(&json!({ "targets": too_many })).is_err());
        // Not read past the bound: what comes after it is not looked at.
        let mut past: Vec<_> = (0..=MOST_TARGETS).map(|n| json!({ "connection": format!("c{n}") })).collect();
        past.push(json!({ "database": "no connection" }));
        assert!(named_targets(&json!({ "targets": past })).unwrap_err().starts_with("At most"));
    }

    /// The agent is told no address and no login, an error of the way there included.
    #[test]
    fn an_error_on_the_way_names_no_address() {
        let connection = Connection {
            id: "c".into(),
            name: "eu".into(),
            driver: Driver::MySql,
            host: "db.internal.example".into(),
            port: 3306,
            user: "me".into(),
            database: None,
            ssh: Some(config::SshHop { host: "bastion.example".into(), port: 22, user: "jump".into(), key: None }),
            bastion: None,
            tls: Default::default(),
            color: None,
            production: false,
            agents: true,
            mask: None,
            masked_columns: None,
            password_ref: None,
            keyring_left: false,
            seen: Default::default(),
        };
        let said = unnamed("SSH: jump@bastion.example was refused; Access denied for user 'me'@'85.12.3.4' to db.internal.example: message", &connection);
        assert_eq!(said, "SSH: …@… was refused; Access denied for user '…'@'…' to …: message", "{said}");
        assert_eq!(unnamed("Could not reach db.internal.example.", &connection), "Could not reach ….", "a sentence's end");
    }

    #[test]
    fn several_targets_are_told_a_block_each() {
        let (text, ran) = told_each(vec![("eu".into(), Ok("1 row · 3 ms\nn\n4\n".into())), ("us".into(), Err("The server said: no".into())), ("asia".into(), Err("Not run: the user left it out.".into()))]);
        assert!(ran);
        assert_eq!(text, "== eu ==\n1 row · 3 ms\nn\n4\n\n== us ==\nThe server said: no\n\n== asia ==\nNot run: the user left it out.\n");
        assert_eq!(told_each(vec![("eu".into(), Ok("Done, no rows · 1 ms\n".into()))]), ("Done, no rows · 1 ms\n".to_string(), true), "one: no heading");
        assert!(!told_each(vec![("eu".into(), Err("x".into())), ("us".into(), Err("y".into()))]).1);
    }

    #[test]
    fn a_value_is_one_line_and_bounded() {
        assert_eq!(cell_text("a\tb\nc\r"), "a\\tb\\nc\\r");
        let long: String = "й".repeat(MOST_CELL + 5);
        let cut = cell_text(&long);
        assert_eq!(cut.chars().count(), MOST_CELL + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn rows_are_told_with_their_columns() {
        let result = Collect {
            columns: vec![("id".into(), None), ("name".into(), None)],
            rows: vec![vec![Cell::Int(1), Cell::Text("Ann".into())].into(), vec![Cell::Int(2), Cell::Null].into()],
            cut: false,
        };
        assert_eq!(told(&result, Duration::from_millis(5), MOST_TEXT, None, "", Driver::Postgres), "2 rows · 5 ms\nid\tname\n1\tAnn\n2\tNULL\n");
        assert!(told(&result, Duration::from_millis(5), 20, None, "", Driver::Postgres).ends_with("… 2 more rows not told: ask for fewer columns or rows\n"), "past its share of the answer");
        let none = Collect { columns: Vec::new(), rows: Vec::new(), cut: false };
        assert!(told(&none, Duration::ZERO, MOST_TEXT, None, "", Driver::Postgres).starts_with("Done, no rows"));
    }

    /// Masked: a person's column whole (by its alias or the column it reads), an email in any other before a long
    /// value is cut; NULL and empty as they are.
    #[test]
    fn rows_are_told_with_a_person_s_data_masked() {
        let m = Masker::new(b"k", &mask::columns_of(Driver::Postgres, None));
        let source = |column: &str| Some(ColumnSource { database: None, table: "clients".into(), column: column.into() });
        let note = format!("{}write to ann@example.com", "x".repeat(MOST_CELL - 10));
        let result = Collect {
            columns: vec![("id".into(), source("id")), ("name".into(), source("name")), ("who".into(), source("email")), ("note".into(), source("note"))],
            rows: vec![
                vec![Cell::Int(1), Cell::Text("Ann Lee".into()), Cell::Text("ann@example.com".into()), Cell::Text(note.as_str().into())].into(),
                vec![Cell::Int(2), Cell::Null, Cell::Text("".into()), Cell::Null].into(),
            ],
            cut: false,
        };
        let text = told(&result, Duration::from_millis(5), MOST_TEXT, Some(&m), "SELECT id, name, email AS who, note FROM clients", Driver::Postgres);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "2 rows · 5 ms · personal data masked");
        let token = m.token("ann@example.com");
        assert_eq!(lines[2], format!("1\t{}\t{token}\t{}", m.token("Ann Lee"), cell_text(&format!("{}write to {token}", "x".repeat(MOST_CELL - 10)))));
        assert!(!text.contains("ann@") && !text.contains("Ann"), "{text}");
        assert_eq!(lines[3], "2\tNULL\t\tNULL");
    }

    /// A column of an expression over a person's column, whole; a number as it is (no card); bytes whole; another
    /// session's statement by its quoted values.
    #[test]
    fn expressions_numbers_bytes_and_statements_masked_as_they_are() {
        let m = Masker::new(b"k", &mask::columns_of(Driver::Postgres, None));
        let result = Collect {
            columns: vec![("client".into(), None), ("n".into(), None), ("raw".into(), None), ("query".into(), None)],
            rows: vec![vec![Cell::Text("Ann Lee".into()), Cell::Decimal("4111111111111111".into()), Cell::Bytes(b"Ann".to_vec().into()), Cell::Text("SELECT * FROM clients WHERE name = 'Ann'".into())].into()],
            cut: false,
        };
        let text = told(&result, Duration::from_millis(5), MOST_TEXT, Some(&m), "SELECT first_name || ' ' || last_name AS client, 4111111111111111 AS n, convert_to(first_name, 'UTF8') AS raw, query FROM clients, pg_stat_activity", Driver::Postgres);
        let line = text.lines().nth(2).unwrap_or_default();
        let raw = Cell::Bytes(b"Ann".to_vec().into()).shown().into_owned();
        assert_eq!(line, format!("{}\t4111111111111111\t{}\tSELECT * FROM clients WHERE name = '{}'", m.token("Ann Lee"), m.token(&raw), m.token("Ann")));
        let plain = told(&result, Duration::from_millis(5), MOST_TEXT, Some(&m), "SELECT label AS client, 1 AS n, data AS raw, query FROM things", Driver::Postgres);
        // By its own item: a status, a time and a flag of a query that filters by email are not masked.
        let by_item = Collect {
            columns: vec![("status".into(), None), ("max".into(), None), ("no_email".into(), None), ("phone".into(), None), ("n".into(), None)],
            rows: vec![vec![Cell::Text("COMPLETED".into()), Cell::Text("2026-12-11 10:00:00".into()), Cell::Text("t".into()), Cell::Int(37060012345), Cell::Int(3)].into()],
            cut: false,
        };
        let sql = "SELECT t.status::text, max(t.created_at), c.email IS NULL AS no_email, c.phone::bigint, count(c.email) FROM transactions t JOIN clients c ON c.id = t.client_id WHERE c.email = 'x' GROUP BY 1, 3, 4";
        let line = told(&by_item, Duration::from_millis(5), MOST_TEXT, Some(&m), sql, Driver::Postgres);
        assert_eq!(line.lines().nth(2).unwrap_or_default(), format!("COMPLETED\t2026-12-11 10:00:00\tt\t{}\t3", m.token("37060012345")));
        // A plan: no row's values.
        let plan = Collect { columns: vec![("QUERY PLAN".into(), None)], rows: vec![vec![Cell::Text("Seq Scan on clients".into())].into()], cut: false };
        assert!(told(&plan, Duration::ZERO, MOST_TEXT, Some(&m), "EXPLAIN ANALYZE SELECT * FROM clients WHERE email = 'x'", Driver::Postgres).contains("Seq Scan on clients"));
        // A row whole.
        let row = Collect { columns: vec![("c".into(), None)], rows: vec![vec![Cell::Text("(1,Ann,Lee)".into())].into()], cut: false };
        assert!(told(&row, Duration::ZERO, MOST_TEXT, Some(&m), "SELECT c FROM clients c", Driver::Postgres).contains(&m.token("(1,Ann,Lee)")));
        assert_eq!(select_items("SELECT DISTINCT a, f(b, c) AS d, 'x,y' FROM t"), Some(vec!["a", "f(b, c) AS d", "'x,y'"]));
        assert_eq!(select_items("WITH x AS (SELECT 1, 2) SELECT * FROM x"), None, "a star: not told apart");
        assert!(plain.lines().nth(2).unwrap_or_default().starts_with("Ann Lee\t"), "a statement that names no person's column: an expression as it is");
    }

    /// Read through a CTE, a subquery or a union's other branch, a column has no item of its own: where the statement
    /// names a person's column, its text is masked unless it is a time, a number or a uuid.
    /// As it comes from MySQL 8: the hash's bytes as they are, a quote among them escaped.
    #[test]
    fn a_user_s_password_hash_is_masked() {
        let m = Masker::new(b"k", &mask::columns_of(Driver::MySql, None));
        let value = "CREATE USER `ro`@`%` IDENTIFIED WITH 'caching_sha2_password' AS '$A$005$X\\\"<<8&d`\u{7}\t\u{8}\u{1f}cYs\u{1d}YL<,nSYiuH3lYSQkuYdOEEKM4kHz42KDHYNc/NfOvRaKooC' REQUIRE NONE";
        let result = Collect { columns: vec![("CREATE USER for ro@%".into(), None)], rows: vec![vec![Cell::Text(value.into())].into()], cut: false };
        let masked = told(&result, Duration::ZERO, MOST_TEXT, Some(&m), "SHOW CREATE USER 'ro'@'%'", Driver::MySql);
        assert!(!masked.contains("NfOvRaKooC") && masked.lines().nth(2).is_some_and(|line| line.starts_with("MASKED:")), "{masked}");
        let plain = told(&result, Duration::ZERO, MOST_TEXT, None, "SHOW CREATE USER 'ro'@'%'", Driver::MySql);
        assert!(plain.contains("NfOvRaKooC"), "as it is where the connection says so");
    }

    #[test]
    fn a_grant_s_password_hash_is_masked() {
        let m = Masker::new(b"k", &mask::columns_of(Driver::MySql, None));
        let grants = |value: &str| {
            let result = Collect { columns: vec![("Grants for app@%".into(), None)], rows: vec![vec![Cell::Text(value.into())].into()], cut: false };
            told(&result, Duration::ZERO, MOST_TEXT, Some(&m), "SHOW GRANTS FOR 'app'@'%'", Driver::MySql).lines().nth(2).unwrap_or_default().to_string()
        };
        let hash = "*94BDCEBE19083CE2A1F959FD02F964C7AF4CFC29";
        let old = grants(&format!("GRANT USAGE ON *.* TO `app`@`%` IDENTIFIED BY PASSWORD '{hash}'"));
        assert_eq!(old, format!("GRANT USAGE ON *.* TO `app`@`%` IDENTIFIED BY PASSWORD '{}'", m.token(hash)));
        let maria = grants(&format!("GRANT USAGE ON *.* TO `app`@`%` IDENTIFIED VIA mysql_native_password USING '{hash}' OR unix_socket"));
        assert!(!maria.contains(hash) && maria.contains("OR unix_socket"), "{maria}");
        let none = "GRANT SELECT ON `app`.* TO `app`@`%`";
        assert_eq!(grants(none), none, "a grant without one as it is");
    }

    #[test]
    fn a_column_read_through_another_select_is_masked() {
        let m = Masker::new(b"k", &mask::columns_of(Driver::Postgres, None));
        let one = |name: &str, value: &str, sql: &str| {
            let result = Collect { columns: vec![(name.into(), None)], rows: vec![vec![Cell::Text(value.into())].into()], cut: false };
            told(&result, Duration::ZERO, MOST_TEXT, Some(&m), sql, Driver::Postgres).lines().nth(2).unwrap_or_default().to_string()
        };
        assert_eq!(one("client", "Ann Lee", "WITH x AS (SELECT first_name || ' ' || last_name AS client FROM clients) SELECT client FROM x"), m.token("Ann Lee"));
        assert_eq!(one("client", "Ann Lee", "SELECT * FROM (SELECT first_name || ' ' || last_name AS client FROM clients) s"), m.token("Ann Lee"));
        assert_eq!(one("label", "Ann", "SELECT label FROM things UNION SELECT first_name FROM clients"), m.token("Ann"));
        assert_eq!(one("day", "2026-12-11 10:00:00", "WITH x AS (SELECT created_at AS day, email FROM clients) SELECT max(day) AS day FROM x"), "2026-12-11 10:00:00", "a time as it is");
        let nested = "SELECT * FROM (SELECT to_char(date_of_birth, 'YYYY-MM-DD') b, status::text s FROM clients) x";
        assert_eq!(one("b", "1990-01-01", nested), m.token("1990-01-01"), "a date alone could be a birth");
        assert_eq!(one("s", "COMPLETED", nested), "COMPLETED", "a status as it is");
        let number = Collect { columns: vec![("p".into(), None)], rows: vec![vec![Cell::Int(37060012345)].into()], cut: false };
        let told_number = told(&number, Duration::ZERO, MOST_TEXT, Some(&m), "SELECT * FROM (SELECT phone::bigint p FROM clients) x", Driver::Postgres);
        assert_eq!(told_number.lines().nth(2).unwrap_or_default(), m.token("37060012345"), "digits alone too");
        // A statement that names a column `info` or `query` is no statement's text where it names a person's too.
        assert_eq!(one("client", "Ann Lee", "WITH x AS (SELECT first_name || ' ' || last_name AS client, info FROM clients) SELECT client FROM x"), m.token("Ann Lee"));
        // A count of a few digits through a CTE is a count.
        let count = Collect { columns: vec![("n".into(), None)], rows: vec![vec![Cell::Int(42)].into()], cut: false };
        let counted = told(&count, Duration::ZERO, MOST_TEXT, Some(&m), "WITH x AS (SELECT status, count(*) n FROM t WHERE email LIKE '%x%' GROUP BY 1) SELECT * FROM x", Driver::Postgres);
        assert_eq!(counted.lines().nth(2).unwrap_or_default(), "42");
        // Another session's statement through a CTE.
        assert_eq!(one("q", "SELECT 1 FROM c WHERE name = 'Ann'", "WITH a AS (SELECT left(query, 200) q FROM pg_stat_activity) SELECT q FROM a"), format!("SELECT 1 FROM c WHERE name = '{}'", m.token("Ann")));
        // Another session's statement through an expression: its quoted values masked.
        assert_eq!(one("left", "INSERT INTO c VALUES ('Ann')", "SELECT left(query, 200) FROM pg_stat_activity"), format!("INSERT INTO c VALUES ('{}')", m.token("Ann")));
        // A count inside is no count of the whole.
        assert_eq!(one("acc", "LT12100001110100", "SELECT substr(iban, 1, length(iban) - 4) AS acc FROM accounts"), m.token("LT12100001110100"));
        assert!(counts("count(email)") && counts("length(name)::int AS n") && counts("COUNT(DISTINCT email) emails"));
        assert!(!counts("sum(phone::bigint)") && !counts("avg(birth_year)"), "of one row, its value");
        assert!(!counts("substr(iban, 1, length(iban) - 4)") && !counts("count(email) || first_name"));
    }
}
