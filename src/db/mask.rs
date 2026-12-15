//! Personal data kept out of what an agent is told of a database (`for_agents`), where its connection masks it
//! (on production unless the user says otherwise). Against what reaches the model's servers by the way, in queries as
//! they are written; not against an agent set on getting round it (a function over a column, an encoding), which the
//! user sees in the statement before it runs.
//!
//! A column named like a person's data, by the name the query gives it or the table's column it reads, is told whole
//! as a token; so is a column of an expression, when the statement names such a column. Anywhere else: what is under
//! such a key in JSON (escaped in a string too, or a Python or Ruby hash), in an element of such a name in XML (or
//! its escaped `&lt;…&gt;`) and in all within it, after such a key in `key=value` or `key: value`; and an email, an
//! IBAN, a card's number, a phone written with its `+`. JSON and XML are read as they come, in other text too and cut
//! short: nothing is parsed whole, and each reader goes through a value once.
//!
//! A token is `MASKED:` and a keyed hash of the value, the same for the same value on this machine (an email's case
//! aside); the key never leaves it, so a guess hashed elsewhere matches nothing. An IBAN keeps its country and check
//! digits, a card its first six and last four digits.

use std::{cell::RefCell, collections::HashMap, ops::Range};

use hmac::Mac as _;

use super::{backend::ColumnSource, config::Driver};

type Hmac = hmac::Hmac<sha2::Sha256>;

/// Columns of a person's data, masked whole unless the connection lists its own: a name, or a pattern with `*` for
/// any characters, compared with case and all but letters and digits left aside (`first_name`, `firstName`);
/// `table.column` for one table's, `!` before one to leave it out.
pub const PERSONAL: &[&str] = &[
    "name",
    "*firstname*",
    "*lastname*",
    "*middlename*",
    "*fullname*",
    "*givenname*",
    "*familyname*",
    "*maidenname*",
    "*surname*",
    "*username*",
    "*nickname*",
    "*displayname*",
    "*personname*",
    "*holdername*",
    "*cardholder*",
    "*accountholder*",
    "*customername*",
    "*clientname*",
    "*debtorname*",
    "*creditorname*",
    "*payername*",
    "*payeename*",
    "*beneficiaryname*",
    "*recipientname*",
    "*sendername*",
    "*counterpartyname*",
    "*ownername*",
    "*contactname*",
    "*email*",
    "*phone*",
    "mobile",
    "*mobilenumber*",
    "msisdn",
    "*birth*",
    "dob",
    "*address*",
    "*street*",
    "*zipcode*",
    "*postcode*",
    "*postalcode*",
    "*passport*",
    "*documentnumber*",
    "*documentno*",
    "*docnumber*",
    "*idnumber*",
    "*personalcode*",
    "*personalnumber*",
    "*personalid*",
    "*nationalid*",
    "*taxid*",
    "*taxnumber*",
    "*taxcode*",
    "ssn",
    "tin",
    "*iban*",
    "*accountnumber*",
    "*cardnumber*",
    "pan",
    "cvv",
    "cvc",
    "ip",
    "*clientip*",
    "*remoteip*",
    "*userip*",
    "*loginip*",
    "*ipaddr*",
    "*remoteaddr*",
    "*ipv4*",
    "*ipv6*",
    "lastip",
    "*registrationip*",
    "*signupip*",
    "*password*",
    "*passwd*",
    "*secret*",
    "*token*",
    "*apikey*",
    "*privatekey*",
    // ISO 20022 (SEPA and the like): a party's name, its postal address and contact, a person's identification, a
    // proxy (a phone or an email for an account), the debtor's and creditor's accounts.
    "nm",
    "pstladr",
    "adrline",
    "strtnm",
    "bldgnb",
    "bldgnm",
    "pstcd",
    "twnnm",
    "ctctdtls",
    "emailadr",
    "phnenb",
    "mobnb",
    "faxnb",
    "prvtid",
    "prxy",
    "birthdt",
    "dtandplcofbirth",
    "dbtracct",
    "cdtracct",
];

/// Last words of a name that make it no person's data where the pattern does not end so too: `address_id` (a key),
/// `email_verified_at` (a time), `phone_verified`, `token_type`. A word of the name as written (`_id`, `Id`), not
/// any ending (`email_account`, `address_lat`).
const NEUTRAL: &[&str] = &["id", "ids", "at", "count", "verified", "enabled", "confirmed", "type", "status", "template", "version", "flag"];

/// Columns whose text is a statement (another session's, a log of them): its quoted values masked, its words kept.
const STATEMENTS: &[&str] = &["query", "info", "sqltext", "argument", "lastquery", "currentquery", "trxquery", "currentstatement", "laststatement"];

/// How long a key is read back from its closing quote.
const MOST_KEY: usize = 128;

/// A server's own tables that hold values of its tables, or its users' passwords: Postgres's statistics (`pg_stats`)
/// and its `pg_shadow` (`passwd`, among those of every server).
const POSTGRES: &[&str] = &["mostcommonvals", "mostcommonelems", "histogrambounds"];
/// MySQL's: the histograms of `information_schema.COLUMN_STATISTICS`, and `mysql.user`'s passwords.
const MYSQL: &[&str] = &["histogram", "authenticationstring"];

/// The patterns a connection masks: its own, or [`PERSONAL`] and its server's own ([`POSTGRES`], [`MYSQL`]). None kept
/// as its own until changed: a connection made another kind has that kind's.
pub fn columns_of(driver: Driver, own: Option<&[String]>) -> Vec<String> {
    match own {
        Some(own) => own.to_vec(),
        None => {
            let server: &[&str] = match driver {
                Driver::Postgres => POSTGRES,
                Driver::MySql => MYSQL,
                Driver::Redis => &[],
            };
            PERSONAL.iter().chain(server).map(|p| p.to_string()).collect()
        }
    }
}

/// Patterns as typed: parted by commas or lines, empty ones left out.
pub fn parse_columns(text: &str) -> Vec<String> {
    text.split([',', '\n']).map(str::trim).filter(|p| !p.is_empty()).map(str::to_string).collect()
}

/// A pattern: its table's parts, if it is of one table, and its column's, each between its `*`s.
struct Pattern {
    /// The schema (Postgres) or database (MySQL) of `schema.table.column`.
    schema: Option<Vec<String>>,
    table: Option<Vec<String>>,
    column: Vec<String>,
}

impl Pattern {
    fn parse(text: &str) -> Option<Self> {
        let parts = |text: &str| -> Option<Vec<String>> {
            let plain = plain(text, true);
            (!plain.is_empty()).then(|| plain.split('*').map(str::to_string).collect())
        };
        let mut words = text.rsplitn(3, '.');
        let column = parts(words.next()?)?;
        let table = match words.next() {
            Some(table) => Some(parts(table)?),
            None => None,
        };
        let schema = match words.next() {
            Some(schema) => Some(parts(schema)?),
            None => None,
        };
        Some(Self { schema, table, column })
    }

    /// Against a column as written: a name whose last word is neutral only by a pattern that ends so too.
    fn column_matches(&self, name: &str) -> bool {
        let plain = plain(name, false);
        let end = self.column.iter().rev().find(|part| !part.is_empty()).map_or("", String::as_str);
        let last = last_word(name);
        if plain.len() > last.len() && NEUTRAL.contains(&last.as_str()) && !end.ends_with(last.as_str()) {
            return false;
        }
        matches(&self.column, &plain)
    }

    /// `clients.note` is that table's of any schema or database, `crm.clients.note` that schema's (Postgres names one
    /// outside the search path with it, `crm.clients`) or that database's (MySQL's own); where the server tells none
    /// (Postgres's search path), of any.
    fn source_matches(&self, source: &ColumnSource, unknown_schema: bool) -> bool {
        let (schema, table) = match source.table.rsplit_once('.') {
            Some((schema, table)) => (Some(schema), table),
            None => (source.database.as_deref(), source.table.as_str()),
        };
        self.table.as_ref().is_none_or(|pattern| matches(pattern, &plain(table, false)))
            && self.schema.as_ref().is_none_or(|pattern| schema.map_or(unknown_schema, |schema| matches(pattern, &plain(schema, false))))
            && self.column_matches(&source.column)
    }
}

pub struct Masker {
    key: Vec<u8>,
    masked: Vec<Pattern>,
    /// `!` ones: columns left out.
    except: Vec<Pattern>,
    /// Names already compared (a JSON's keys, an XML's elements come again and again), bounded.
    seen: RefCell<HashMap<String, bool>>,
}

/// Names [`Masker::seen`] keeps before it starts again.
const SEEN: usize = 4096;

/// A name's last word, lower case: after its last `_`, `-`, `.`, space, or a capital after a small letter.
fn last_word(name: &str) -> String {
    let mut word = String::new();
    let mut before_small = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            word.clear();
            before_small = false;
            continue;
        }
        if c.is_uppercase() && before_small {
            word.clear();
        }
        before_small = c.is_lowercase() || c.is_ascii_digit();
        word.extend(c.to_lowercase());
    }
    word
}

/// A name as patterns compare it: lower case, letters and digits alone (`*` too, in a pattern).
fn plain(name: &str, star: bool) -> String {
    name.chars().filter(|c| c.is_alphanumeric() || (star && *c == '*')).flat_map(char::to_lowercase).collect()
}

/// A pattern's parts (`*` between each two) against a name, both already [`plain`].
fn matches(parts: &[String], name: &str) -> bool {
    let [first, middle @ .., last] = parts else { return parts.first().is_some_and(|only| only == name) };
    let Some(mut rest) = name.strip_prefix(first.as_str()) else { return false };
    for part in middle {
        let Some(at) = rest.find(part.as_str()) else { return false };
        rest = rest.get(at + part.len()..).unwrap_or("");
    }
    rest.ends_with(last.as_str())
}

/// A piece of a text masked, and what is told in its place.
type Told = (Range<usize>, String);

impl Masker {
    pub fn new(key: &[u8], columns: &[String]) -> Self {
        let (mut masked, mut except) = (Vec::new(), Vec::new());
        for pattern in columns {
            match pattern.trim().strip_prefix('!') {
                Some(left_out) => except.extend(Pattern::parse(left_out)),
                None => masked.extend(Pattern::parse(pattern)),
            }
        }
        Self { key: key.to_vec(), masked, except, seen: Default::default() }
    }

    /// Whether a column is masked whole: the table's column it reads (unless left out), or the name the query gives
    /// it where that is another.
    pub fn masks_column(&self, name: &str, source: Option<&ColumnSource>) -> bool {
        match source {
            None => self.masks_name(name),
            Some(source) => {
                // Left out only where it is surely that one: of a schema not told (Postgres's search path), not.
                let by_source = !self.except.iter().any(|p| p.source_matches(source, false)) && self.masked.iter().any(|p| p.source_matches(source, true));
                by_source || (plain(name, false) != plain(&source.column, false) && self.masks_name(name))
            }
        }
    }

    /// Whether the statement names a person's column anywhere (a column, a key in a path, a word in a string): then a
    /// column of an expression in its answer is masked whole.
    pub fn names_a_person(&self, sql: &str) -> bool {
        sql.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty() && !w.starts_with(|c: char| c.is_ascii_digit())).any(|w| self.masks_name(w))
    }

    /// Whether a column's text is a statement ([`STATEMENTS`]).
    pub fn is_statement(&self, name: &str, source: Option<&ColumnSource>) -> bool {
        let name = plain(source.map_or(name, |s| s.column.as_str()), false);
        STATEMENTS.contains(&name.as_str())
    }

    /// Whether an item of a list reads a statement's column (`left(query, 200)`, `SUBSTRING(INFO, 1, 100)`).
    pub fn names_a_statement(&self, item: &str) -> bool {
        item.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| STATEMENTS.contains(&plain(w, false).as_str()))
    }

    /// A key, an element, a column without its table: by the patterns not of one table.
    fn masks_name(&self, name: &str) -> bool {
        if let Some(&known) = self.seen.borrow().get(name) {
            return known;
        }
        let masks = !plain(name, false).is_empty() && !self.except.iter().any(|p| p.table.is_none() && p.column_matches(name)) && self.masked.iter().any(|p| p.table.is_none() && p.column_matches(name));
        let mut seen = self.seen.borrow_mut();
        if seen.len() >= SEEN {
            seen.clear();
        }
        seen.insert(name.to_string(), masks);
        masks
    }

    /// `MASKED:` and the value's keyed hash, sixteen hex digits: two values of a table of millions do not meet.
    pub fn token(&self, value: &str) -> String {
        let mut mac = Hmac::new_from_slice(&self.key).expect("HMAC takes a key of any length");
        mac.update(value.as_bytes());
        let hash = mac.finalize().into_bytes();
        format!("MASKED:{}", hash.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>())
    }

    /// A value masked whole: as its shape is told if it is an email, an IBAN, a card's number or a phone, else a
    /// token. Spaces around it aside; empty, as it is.
    pub fn whole(&self, value: &str) -> String {
        let value = value.trim();
        if value.is_empty() {
            return String::new();
        }
        match self.shapes_in(value).as_slice() {
            [(range, told)] if range.start == 0 && range.end == value.len() => told.clone(),
            _ => self.token(value),
        }
    }

    /// A value of a column told as it is, its person's data masked where it is found.
    pub fn text(&self, value: &str) -> String {
        self.told(value, self.ranges(value))
    }

    /// A statement as text: its words kept, its quoted values (`'…'`, and MySQL's `"…"`; Postgres's `"…"` are names)
    /// masked but for what is no person's: a word in capitals (`'COMPLETED'`), a uuid, a hex of 16 and more, an
    /// amount, a time of a day.
    pub fn statement(&self, sql: &str, driver: Driver) -> String {
        let mut found = self.ranges(sql);
        let bytes = sql.as_bytes();
        let quotes: &[u8] = if driver == Driver::Postgres { b"'" } else { b"'\"" };
        let mut at = 0;
        while let Some(open) = bytes.get(at..).and_then(|rest| rest.iter().position(|b| quotes.contains(b))).map(|p| at + p) {
            let quote = bytes[open];
            // Postgres's strings take a backslash as it is (`'C:\'`), but for its `E'…'`.
            let escapes = driver != Driver::Postgres || (open > 0 && matches!(bytes[open - 1], b'E' | b'e'));
            let close = if escapes { quoted_end(bytes, quote, open + 1) } else { standard_end(bytes, quote, open + 1) };
            if let Some(raw) = sql.get(open + 1..close).filter(|raw| !raw.is_empty() && !no_person_s(raw)) {
                found.push((open + 1..close, self.whole(raw)));
            }
            at = close + 1;
        }
        self.told(sql, found)
    }

    /// A user's definition as a server shows it (`SHOW GRANTS` of MariaDB and MySQL before 5.7): the literal after each
    /// `IDENTIFIED` (`BY PASSWORD '*…'`, `VIA plugin USING '…'`, `WITH plugin AS '…'`), the password's hash, masked
    /// whole; the rest as it is.
    pub fn secrets(&self, value: &str) -> String {
        let lower = value.to_ascii_lowercase();
        let bytes = value.as_bytes();
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(word) = lower.get(at..).and_then(|rest| rest.find("identified")).map(|p| at + p) {
            let after = word + "identified".len();
            let Some(open) = bytes.get(after..).and_then(|rest| rest.iter().position(|b| *b == b'\'')).map(|p| after + p) else { break };
            let close = quoted_end(bytes, b'\'', open + 1);
            if let Some(raw) = value.get(open + 1..close).filter(|raw| !raw.is_empty()) {
                found.push((open + 1..close, self.token(raw)));
            }
            at = close.max(after);
        }
        self.told(value, found)
    }

    /// A server's error: as text, and the value it quotes after `: "`, `value "`, `: '`, `entry '` (a cast that
    /// failed, a number out of range), its names of columns and tables kept.
    pub fn error(&self, said: &str) -> String {
        let mut found = self.ranges(said);
        for marker in [": \"", "value \"", ": '", "entry '"] {
            let quote = marker.as_bytes()[marker.len() - 1];
            for (at, _) in said.match_indices(marker) {
                let from = at + marker.len();
                let to = quoted_end(said.as_bytes(), quote, from);
                if let Some(raw) = said.get(from..to).filter(|raw| !raw.is_empty()) {
                    found.push((from..to, self.whole(raw)));
                }
            }
        }
        self.told(said, found)
    }

    /// Where a text has a person's data, each with what is told in its place; overlapping still.
    fn ranges(&self, value: &str) -> Vec<Told> {
        let mut found = Vec::new();
        if value.contains(['"', '\'']) {
            self.json_in(value, &mut found);
        }
        if value.contains('<') || value.contains("&lt;") || value.contains("\\u003c") {
            self.xml_in(value, &mut found);
        }
        if value.contains(['=', ':']) {
            self.pairs_in(value, &mut found);
        }
        found.extend(self.shapes_in(value));
        found
    }

    /// The text with its pieces told in their place. Two that overlap are one piece, told as a token of all it holds
    /// (an IBAN that runs into an email); one inside another is the other's.
    fn told(&self, text: &str, mut found: Vec<Told>) -> String {
        if found.is_empty() {
            return text.to_string();
        }
        found.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
        let mut kept: Vec<(Range<usize>, Option<String>)> = Vec::new();
        for (range, told) in found {
            match kept.last_mut() {
                Some((last, last_told)) if range.start < last.end => {
                    if range.end > last.end {
                        last.end = range.end;
                        *last_told = None;
                    }
                }
                _ => kept.push((range, Some(told))),
            }
        }
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        for (range, told) in kept {
            out.push_str(text.get(from..range.start).unwrap_or(""));
            out.push_str(&told.unwrap_or_else(|| self.token(text.get(range.clone()).unwrap_or(""))));
            from = range.end;
        }
        out.push_str(text.get(from..).unwrap_or(""));
        out
    }

    /// The text with every email, IBAN, card's number and phone in it told as masked.
    #[cfg(test)]
    fn shapes(&self, text: &str) -> String {
        self.told(text, self.shapes_in(text))
    }

    fn shapes_in(&self, text: &str) -> Vec<Told> {
        let mut found: Vec<Told> = Vec::new();
        for range in emails(text) {
            let email = text.get(range.clone()).unwrap_or("").replace("%40", "@").to_lowercase();
            found.push((range, self.token(&email)));
        }
        for (range, compact) in ibans(text) {
            found.push((range, format!("{}-{}", compact.get(..4).unwrap_or(""), self.token(&compact))));
        }
        for (range, digits) in cards(text) {
            found.push((range, format!("{}…{}", digits.get(..6).unwrap_or(""), digits.get(digits.len() - 4..).unwrap_or(""))));
        }
        for (range, number) in phones(text) {
            found.push((range, self.token(&number)));
        }
        found
    }

    /// Keys of a person's data in JSON, wherever one is: a closing quote, then `:` (or Ruby's `=>`), its opening
    /// quote read back. In JSON as it is, escaped in a string of other JSON (`\"`), and in single quotes (a Python
    /// dict, a PHP or Ruby hash).
    fn json_in(&self, text: &str, found: &mut Vec<Told>) {
        if text.contains('"') {
            self.json_keys(text, "\"", found);
        }
        if text.contains("\\\"") {
            self.json_keys(text, "\\\"", found);
        }
        if text.contains('\'') {
            self.json_keys(text, "'", found);
        }
    }

    fn json_keys(&self, text: &str, q: &str, found: &mut Vec<Told>) {
        let bytes = text.as_bytes();
        let (mut search, mut masked_until) = (0, 0);
        while let Some(close) = find_str(text, q, search) {
            search = close + q.len();
            // A plain quote escaped belongs to the escaped reading.
            if q != "\\\"" && escaped(bytes, close) {
                continue;
            }
            let after = skip_space(bytes, close + q.len());
            let separator = match bytes.get(after) {
                Some(b':') => 1,
                Some(b'=') if bytes.get(after + 1) == Some(&b'>') => 2,
                _ => continue,
            };
            if close < masked_until {
                continue;
            }
            let Some(open) = opening(text, q, close) else { continue };
            let key = text.get(open + q.len()..close).unwrap_or("");
            if !self.masks_name(&unescaped(key)) {
                continue;
            }
            let end = self.json_value(text, skip_space(bytes, after + separator), q, found);
            masked_until = end;
            search = search.max(end);
        }
    }

    /// The value at `start` masked whole into `found`, every scalar in it (a number told as a string), the keys in it
    /// kept; where it ends (the text's end, cut short).
    fn json_value(&self, text: &str, start: usize, q: &str, found: &mut Vec<Told>) -> usize {
        let bytes = text.as_bytes();
        let (mut at, mut depth) = (start, 0usize);
        while at < bytes.len() {
            // Its own quote, or (a Python dict, `{'name': "O'Brien"}`) the other.
            let quote = match bytes[at] {
                b'"' | b'\'' if q != "\\\"" => Some(if bytes[at] == b'"' { "\"" } else { "'" }),
                _ => text.get(at..).filter(|rest| rest.starts_with(q)).map(|_| q),
            };
            if let Some(quote) = quote {
                let close = closing(text, quote, at).unwrap_or(bytes.len());
                let after = skip_space(bytes, (close + quote.len()).min(bytes.len()));
                let is_key = depth > 0 && (bytes.get(after) == Some(&b':') || (bytes.get(after) == Some(&b'=') && bytes.get(after + 1) == Some(&b'>')));
                let content = at + quote.len()..close;
                if !is_key && let Some(raw) = text.get(content.clone()).filter(|raw| !raw.is_empty()) {
                    found.push((content, self.whole(&unescaped(raw))));
                }
                at = (close + quote.len()).min(bytes.len());
                if depth == 0 {
                    return at;
                }
                continue;
            }
            match bytes[at] {
                b'{' | b'[' => {
                    depth += 1;
                    at += 1;
                }
                b'}' | b']' => {
                    if depth == 0 {
                        return at;
                    }
                    depth -= 1;
                    at += 1;
                    if depth == 0 {
                        return at;
                    }
                }
                b',' if depth == 0 => return at,
                b',' | b':' | b'\\' | b'=' | b'>' => at += 1,
                b if b.is_ascii_whitespace() => at += 1,
                _ => {
                    let mut end = at;
                    while bytes.get(end).is_some_and(|b| !b",:{}[]\"'\\".contains(b) && !b.is_ascii_whitespace()) {
                        end += 1;
                    }
                    // Not JSON (`"name": Ann Lee`): a name's words go on.
                    if depth == 0 {
                        end = more_words(text, end);
                    }
                    let raw = text.get(at..end).unwrap_or("");
                    if !raw.is_empty() && !matches!(raw, "null" | "None" | "nil") {
                        let quote = if q == "\\\"" { "\\\"" } else { q };
                        found.push((at..end, format!("{quote}{}{quote}", self.whole(raw))));
                    }
                    at = end.max(at + 1);
                    if depth == 0 {
                        return at;
                    }
                }
            }
        }
        at
    }

    /// XML's text in an element of a person's data and in all within it (a party's address, its account): each piece
    /// masked whole, the elements kept. Namespaces aside; as it is, escaped for HTML (`&lt;Nm&gt;`) or for JSON
    /// (`<Nm>`); in other text too, cut short or not.
    fn xml_in(&self, text: &str, found: &mut Vec<Told>) {
        if text.contains('<') {
            self.xml_with(text, "<", ">", found);
        }
        if text.contains("&lt;") {
            self.xml_with(text, "&lt;", "&gt;", found);
        }
        if text.contains("\\u003c") {
            self.xml_with(text, "\\u003c", "\\u003e", found);
        }
    }

    fn xml_with(&self, text: &str, lt_mark: &str, gt_mark: &str, found: &mut Vec<Told>) {
        let bytes = text.as_bytes();
        let raw = lt_mark == "<";
        // The elements open, each with whether its text is masked (it, or one it is in, is a person's).
        let mut open: Vec<(&str, bool)> = Vec::new();
        let masked = |open: &[(&str, bool)]| open.last().is_some_and(|(_, m)| *m);
        let (mut at, mut text_from) = (0, 0);
        // The `>` after the last `<` looked at: the same for every `<` of text before it.
        let mut next_gt: Option<usize> = None;
        while let Some(lt) = find_str(text, lt_mark, at) {
            let rest = text.get(lt..).unwrap_or("");
            if raw && rest.starts_with("<!--") {
                let end = find_str(text, "-->", lt).unwrap_or(bytes.len());
                if masked(&open) {
                    self.xml_text(text, text_from..lt, found);
                    self.xml_text(text, lt + 4..end, found);
                }
                at = (end + 3).min(bytes.len());
                text_from = at;
                continue;
            }
            if raw && rest.starts_with("<![CDATA[") {
                let start = lt + "<![CDATA[".len();
                let end = find_str(text, "]]>", start).unwrap_or(bytes.len());
                if masked(&open) {
                    self.xml_text(text, text_from..lt, found);
                    self.xml_text(text, start..end, found);
                }
                at = (end + 3).min(bytes.len());
                text_from = at;
                continue;
            }
            let gt = match next_gt {
                Some(gt) if gt > lt => gt,
                _ => match find_str(text, gt_mark, lt + lt_mark.len()) {
                    Some(gt) => {
                        next_gt = Some(gt);
                        gt
                    }
                    None => break,
                },
            };
            let tag = text.get(lt + lt_mark.len()..gt).unwrap_or("");
            let declaration = tag.starts_with('?') || tag.starts_with('!');
            // Its slash escaped for JSON too (`<\/Nm>`, as PHP writes it).
            let (closing, inner) = match tag.strip_prefix('/').or_else(|| tag.strip_prefix("\\/")) {
                Some(inner) => (true, inner),
                None => (false, tag),
            };
            let name = inner.split(|c: char| c.is_ascii_whitespace() || c == '/' || c == '\\').next().unwrap_or("");
            let is_name = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || "_:.-".contains(c));
            if !declaration && !is_name {
                // A `<` of the text itself.
                at = lt + lt_mark.len();
                continue;
            }
            if masked(&open) {
                self.xml_text(text, text_from..lt, found);
            }
            if closing {
                // Among the last open: an element left open (`<br>`) is not looked for far.
                if let Some(back) = open.iter().rev().take(64).position(|(n, _)| *n == name) {
                    open.truncate(open.len() - 1 - back);
                }
            } else if !declaration && !tag.ends_with('/') {
                let local = name.rsplit(':').next().unwrap_or(name);
                let m = masked(&open) || self.masks_name(local);
                open.push((name, m));
            }
            at = gt + gt_mark.len();
            text_from = at;
        }
        // Cut short inside a person's element: the rest is its.
        if masked(&open) {
            self.xml_text(text, text_from..bytes.len(), found);
        }
    }

    fn xml_text(&self, text: &str, range: Range<usize>, found: &mut Vec<Told>) {
        let Some(raw) = text.get(range.clone()) else { return };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let start = range.start + (raw.len() - raw.trim_start().len());
        found.push((start..start + trimmed.len(), self.whole(trimmed)));
    }

    /// `key=value` and `key: value` of a person's data: a form's body, a query string (`first_name=Ann&…`), a log's
    /// line (`Name: Ann Lee`), a statement quoted (`c.name = 'O''Brien'`); the value masked whole. A key is also its
    /// last part (`c.name`, `client[name]`).
    fn pairs_in(&self, text: &str, found: &mut Vec<Told>) {
        let bytes = text.as_bytes();
        let key_char = |b: u8| b.is_ascii_alphanumeric() || b"_.-[]".contains(&b);
        let mut masked_until = 0;
        for (at, separator) in text.match_indices(['=', ':']) {
            if at < masked_until {
                continue;
            }
            let (prev, next) = (at.checked_sub(1).map(|i| bytes[i]), bytes.get(at + 1).copied());
            let mut start = at;
            if separator == "=" {
                // Not `==`, `=>`, `!=`, `<=`, `>=`, `:=`.
                if matches!(next, Some(b'=' | b'>')) || prev.is_some_and(|p| b"!<>=:".contains(&p)) {
                    continue;
                }
                // A key spaced from its `=` (`name = 'Ann'`).
                if prev.is_some_and(|p| p == b' ') {
                    start -= text.get(..at).map_or(0, |before| before.len() - before.trim_end().len());
                }
            } else if !(matches!(next, Some(b' ' | b'\t' | b'\'' | b'"' | b'+')) || text.get(at + 1..).and_then(|rest| rest.chars().next()).is_some_and(char::is_alphanumeric)) || !prev.is_some_and(key_char) {
                // `key: value`, `key:Value`, `dob:1990-01-01`; not `a::int`, `http://`, nor JSON's `"key":` (`10:00`:
                // no person's key).
                continue;
            }
            let key_end = start;
            while start > 0 && key_end - start < MOST_KEY && key_char(bytes[start - 1]) {
                start -= 1;
            }
            let Some(key) = text.get(start..key_end).filter(|key| !key.is_empty()) else { continue };
            let last = key.rsplit(['.', '[']).next().unwrap_or(key);
            if !self.masks_name(key) && !self.masks_name(last) {
                continue;
            }
            let value = skip_space(bytes, at + 1);
            let (from, to) = match bytes.get(value) {
                Some(&quote @ (b'\'' | b'"')) => (value + 1, quoted_end(bytes, quote, value + 1)),
                // A line's `Name: ann lee`, `Address: Gedimino pr. 9-12, Vilnius`: to its end, a `;`, or a comma before
                // another key.
                _ if separator == ":" => (value, line_value_end(text, value)),
                _ => {
                    let mut end = value;
                    while bytes.get(end).is_some_and(|b| !b"&,;'\"<>()[]{}".contains(b) && !b.is_ascii_whitespace()) {
                        end += 1;
                    }
                    (value, more_words(text, end))
                }
            };
            if let Some(raw) = text.get(from..to).filter(|raw| !raw.is_empty()) {
                found.push((from..to, self.whole(raw)));
                masked_until = to;
            }
        }
    }
}

/// Statuses as they are written in capitals: a name in capitals (`LEE`, as banks keep them) is no status.
const STATUSES: &[&str] = &[
    "ACTIVE", "APPROVED", "BLOCKED", "CANCELED", "CANCELLED", "CLOSED", "COMPLETED", "CONFIRMED", "CREATED", "DECLINED", "DELETED", "DONE", "DRAFT",
    "ERROR", "EXPIRED", "FAILED", "FALSE", "FROZEN", "INACTIVE", "INITIATED", "NEW", "NO", "NULL", "OPEN", "PAID", "PENDING", "PROCESSED", "PROCESSING",
    "RECEIVED", "REFUNDED", "REJECTED", "RETURNED", "REVERSED", "SENT", "SETTLED", "SUCCESS", "SUSPENDED", "TRUE", "UNKNOWN", "VERIFIED", "YES",
];

/// A quoted value that is no person's: a status (a word in capitals with `_` or a digit, or one of [`STATUSES`]), a
/// uuid, a long hex, an amount (`12.50`), a time of a day (`2026-12-11 10:00:00`; midnight is a date's). A date alone
/// could be a birth, digits alone a code or a phone, a word in capitals a name.
pub(crate) fn no_person_s(raw: &str) -> bool {
    let amount = |t: &str| {
        let t = t.strip_prefix('-').unwrap_or(t);
        t.split_once('.').is_some_and(|(whole, part)| !whole.is_empty() && !part.is_empty() && whole.bytes().all(|b| b.is_ascii_digit()) && part.bytes().all(|b| b.is_ascii_digit()))
    };
    let time = |t: &str| {
        let b = t.as_bytes();
        let midnight = t.get(11..).is_some_and(|clock| clock.bytes().take_while(|b| b.is_ascii_digit() || *b == b':' || *b == b'.').all(|b| b == b'0' || b == b':' || b == b'.'));
        b.len() >= 16 && b.get(4) == Some(&b'-') && b.get(7) == Some(&b'-') && matches!(b.get(10), Some(b' ' | b'T')) && b.get(13) == Some(&b':') && !midnight && t.bytes().all(|b| b.is_ascii_digit() || b" -:.+TZ".contains(&b))
    };
    let capitals = raw.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') && raw.bytes().any(|b| b.is_ascii_uppercase());
    (capitals && (raw.bytes().any(|b| b == b'_' || b.is_ascii_digit()) || STATUSES.contains(&raw)))
        || is_uuid(raw)
        || (raw.len() >= 16 && raw.bytes().all(|b| b.is_ascii_hexdigit()))
        || amount(raw)
        || time(raw)
}

/// `3f2a…-…`: 8, 4, 4, 4 and 12 hex digits.
pub fn is_uuid(text: &str) -> bool {
    text.len() == 36 && text.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}

fn find_str(text: &str, what: &str, from: usize) -> Option<usize> {
    text.get(from..)?.find(what).map(|at| from + at)
}

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

/// Whether the byte at `at` is escaped: an odd count of backslashes before it.
fn escaped(bytes: &[u8], at: usize) -> bool {
    bytes.get(..at).map_or(0, |before| before.iter().rev().take_while(|b| **b == b'\\').count()) % 2 == 1
}

/// The opening quote `q` of a key that closes at `close`: the one before it, within a key's length.
fn opening(text: &str, q: &str, close: usize) -> Option<usize> {
    let (bytes, mark) = (text.as_bytes(), q.as_bytes());
    let lowest = close.saturating_sub(MOST_KEY + mark.len());
    let mut at = close;
    while at > lowest {
        at -= 1;
        if at + mark.len() <= close && bytes.get(at..at + mark.len()) == Some(mark) && (q == "\\\"" || !escaped(bytes, at)) {
            return Some(at);
        }
    }
    None
}

/// The closing quote `q` of a string opened at `open`, past its escapes.
fn closing(text: &str, q: &str, open: usize) -> Option<usize> {
    if q == "\\\"" {
        return find_str(text, q, open + q.len());
    }
    let (bytes, quote) = (text.as_bytes(), q.as_bytes()[0]);
    let mut at = open + 1;
    while let Some(&b) = bytes.get(at) {
        match b {
            b'\\' => at += 2,
            b if b == quote => return Some(at),
            _ => at += 1,
        }
    }
    None
}

/// Where a quoted value ends: its closing quote, past a doubled one (`'O''Brien'`) and a backslash's; the text's end.
fn quoted_end(bytes: &[u8], quote: u8, from: usize) -> usize {
    let mut at = from;
    while let Some(&b) = bytes.get(at) {
        if b == b'\\' {
            at += 2;
        } else if b == quote && bytes.get(at + 1) == Some(&quote) {
            at += 2;
        } else if b == quote {
            return at;
        } else {
            at += 1;
        }
    }
    bytes.len()
}

/// Where a `key: value`'s value ends: the line's end, a `;`, `&` or `|`, a closing bracket, a quote of what holds it
/// (a JSON string, a log's `msg="…"`, a statement's `'…'`; not `O'Brien`'s), a backslash, or another `key:` or `key=`
/// after a space or a comma; trailing spaces and commas aside.
fn line_value_end(text: &str, from: usize) -> usize {
    let bytes = text.as_bytes();
    let mut at = from;
    while let Some(&b) = bytes.get(at) {
        let closing_quote = b == b'"' || (b == b'\'' && !text.get(at + 1..).and_then(|rest| rest.chars().next()).is_some_and(char::is_alphabetic));
        if matches!(b, b'\n' | b'\r' | b';' | b'&' | b'|' | b'}' | b']' | b'<' | b'\\') || closing_quote {
            break;
        }
        if (b == b',' || b == b' ' || b == b'\t') && at > from {
            let next = skip_space(bytes, at + 1);
            let key = bytes.get(next..).map_or(0, |rest| rest.iter().take_while(|b| b.is_ascii_alphanumeric() || b"_.-".contains(b)).count());
            if key > 0 && matches!(bytes.get(next + key), Some(b':' | b'=')) {
                break;
            }
        }
        at += 1;
    }
    while at > from && (bytes[at - 1].is_ascii_whitespace() || bytes[at - 1] == b',') {
        at -= 1;
    }
    at
}

/// Where a string with no escapes but a doubled quote ends (Postgres's standard strings).
fn standard_end(bytes: &[u8], quote: u8, from: usize) -> usize {
    let mut at = from;
    while let Some(&b) = bytes.get(at) {
        if b == quote && bytes.get(at + 1) == Some(&quote) {
            at += 2;
        } else if b == quote {
            return at;
        } else {
            at += 1;
        }
    }
    bytes.len()
}

/// Small words inside a name (`Ludwig van Beethoven`).
const PARTICLES: &[&str] = &["van", "von", "der", "den", "de", "du", "da", "di", "del", "della", "la", "le", "bin", "al", "ten", "ter"];

/// Past `end`, the words of a name that go on (`Ann Lee`, `Ludwig van Beethoven`): a space, then a word with a capital
/// first, or a particle before one; not a key of its own (`Status=OK`). A few at most.
fn more_words(text: &str, mut end: usize) -> usize {
    let word_at = |at: usize| -> Option<(usize, bool)> {
        let word = text.get(at..)?.strip_prefix(' ')?;
        let length = word.char_indices().find(|(_, c)| !(c.is_alphabetic() || matches!(c, '-' | '\'' | '.'))).map_or(word.len(), |(i, _)| i);
        let own_key = word.get(length..).is_some_and(|rest| rest.starts_with(['=', ':']));
        (length > 0 && !own_key).then(|| (length, word.starts_with(char::is_uppercase)))
    };
    for _ in 0..4 {
        let Some((length, capital)) = word_at(end) else { break };
        let particle = text.get(end + 1..end + 1 + length).is_some_and(|w| PARTICLES.contains(&w));
        if capital {
            end += 1 + length;
        } else if particle && word_at(end + 1 + length).is_some_and(|(_, capital)| capital) {
            end += 1 + length;
        } else {
            break;
        }
    }
    end
}

/// A JSON string's text with its escapes read, so a value is one token in a column and in JSON alike.
fn unescaped(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    serde_json::from_str::<String>(&format!("\"{raw}\"")).unwrap_or_else(|_| raw.to_string())
}

/// Emails: a local part, `@` (or `%40`), a domain with a dot and a top level of two letters or more (`ann@example.
/// com-2`: up to `com`); letters of any script. Bounded: 64 characters before, 255 after.
fn emails(text: &str) -> Vec<Range<usize>> {
    let ats = text.match_indices('@').map(|(at, _)| (at, 1)).chain(text.match_indices("%40").map(|(at, _)| (at, 3)));
    let mut found = Vec::new();
    for (at, width) in ats {
        let Some(before) = text.get(..at) else { continue };
        let start = before.char_indices().rev().take(64).take_while(|(_, c)| c.is_alphanumeric() || "._%+-".contains(*c)).last().map_or(at, |(i, _)| i);
        let after = at + width;
        let Some(rest) = text.get(after..) else { continue };
        let length = rest.char_indices().take(255).find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '.' | '-'))).map_or_else(|| rest.char_indices().nth(255).map_or(rest.len(), |(i, _)| i), |(i, _)| i);
        let domain = rest.get(..length).unwrap_or("").trim_end_matches(['.', '-']);
        let Some(dot) = domain.rfind('.') else { continue };
        let top = domain.get(dot + 1..).unwrap_or("");
        let letters = top.char_indices().find(|(_, c)| !c.is_alphabetic()).map_or(top.len(), |(i, _)| i);
        if start < at && dot > 0 && top.get(..letters).is_some_and(|t| t.chars().count() >= 2) {
            found.push(start..after + dot + 1 + letters);
        }
    }
    found
}

/// IBANs, written together or in groups of four: two capitals, two digits, then capitals and digits, 15 to 34 in
/// all, its check (mod 97) right. Each with its characters together. A candidate is read 34 characters at most.
fn ibans(text: &str) -> Vec<(Range<usize>, String)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at + 4 <= bytes.len() {
        let starts = (at == 0 || !bytes[at - 1].is_ascii_alphanumeric())
            && bytes[at].is_ascii_uppercase()
            && bytes[at + 1].is_ascii_uppercase()
            && bytes[at + 2].is_ascii_digit()
            && bytes[at + 3].is_ascii_digit();
        if !starts {
            at += 1;
            continue;
        }
        // The ends it could have, at each group's end, with how many characters to there.
        let (mut compact, mut ends) = (String::new(), Vec::new());
        let (mut end, mut group) = (at, 0);
        while end < bytes.len() && compact.len() <= 34 {
            let b = bytes[end];
            if b.is_ascii_uppercase() || b.is_ascii_digit() {
                compact.push(b as char);
                end += 1;
                group += 1;
            } else if b == b' ' && group == 4 && bytes.get(end + 1).is_some_and(|n| n.is_ascii_uppercase() || n.is_ascii_digit()) {
                ends.push((end, compact.len()));
                end += 1;
                group = 0;
            } else {
                break;
            }
        }
        if compact.len() <= 34 && (end == bytes.len() || !bytes[end].is_ascii_alphanumeric()) {
            ends.push((end, compact.len()));
        }
        let hit = ends.into_iter().rev().find_map(|(end, n)| {
            let iban = compact.get(..n)?;
            ((15..=34).contains(&n) && iban_checks(iban)).then(|| (at..end, iban.to_string()))
        });
        match hit {
            Some((range, iban)) => {
                at = range.end;
                found.push((range, iban));
            }
            None => at += 1,
        }
    }
    found
}

fn iban_checks(compact: &str) -> bool {
    let moved = compact.chars().skip(4).chain(compact.chars().take(4));
    let mut rest: u32 = 0;
    for c in moved {
        let Some(n) = c.to_digit(36) else { return false };
        rest = if n >= 10 { (rest * 100 + n) % 97 } else { (rest * 10 + n) % 97 };
    }
    rest == 1
}

/// Cards' numbers: 15 to 19 digits, together or in groups of three and more parted by a space or a dash, the first 2
/// to 6, the Luhn check right; a word of its own (not `TX4000…`, an id). Read 19 digits at most.
fn cards(text: &str) -> Vec<(Range<usize>, String)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() || (at > 0 && bytes[at - 1].is_ascii_alphanumeric()) {
            at += 1;
            continue;
        }
        let (mut digits, mut ends) = (String::new(), Vec::new());
        let (mut end, mut group) = (at, 0);
        while end < bytes.len() && digits.len() <= 19 {
            let b = bytes[end];
            if b.is_ascii_digit() {
                digits.push(b as char);
                end += 1;
                group += 1;
            } else if (b == b' ' || b == b'-') && group >= 3 && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
                ends.push((end, digits.len()));
                end += 1;
                group = 0;
            } else {
                break;
            }
        }
        if digits.len() <= 19 && (end == bytes.len() || !bytes[end].is_ascii_alphanumeric()) {
            ends.push((end, digits.len()));
        }
        let hit = ends.into_iter().rev().find_map(|(end, n)| {
            let number = digits.get(..n)?;
            ((15..=19).contains(&n) && number.starts_with(['2', '3', '4', '5', '6']) && luhn(number)).then(|| (at..end, number.to_string()))
        });
        match hit {
            Some((range, number)) => {
                at = range.end;
                found.push((range, number));
            }
            None => {
                // Past this run of digits: a number inside it starts no card.
                while at < bytes.len() && bytes[at].is_ascii_digit() {
                    at += 1;
                }
            }
        }
    }
    found
}

fn luhn(digits: &str) -> bool {
    let sum: u32 = digits
        .chars()
        .rev()
        .filter_map(|c| c.to_digit(10))
        .enumerate()
        .map(|(i, d)| if i % 2 == 1 { if d * 2 > 9 { d * 2 - 9 } else { d * 2 } } else { d })
        .sum();
    sum % 10 == 0
}

/// Phones written with their `+`: 8 to 15 digits, spaces, dashes and parentheses between groups while fewer than 10
/// have come (a number after a whole phone is not its); not an amount (`+12500000.00`). Each with `+` and its digits,
/// so one phone is one token however it is written.
fn phones(text: &str) -> Vec<(Range<usize>, String)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for (plus, _) in text.match_indices('+') {
        if plus > 0 && bytes[plus - 1].is_ascii_alphanumeric() {
            continue;
        }
        let (mut number, mut end, mut last_digit) = (String::from("+"), plus + 1, plus + 1);
        while end < bytes.len() && number.len() <= 16 {
            let b = bytes[end];
            if b.is_ascii_digit() {
                number.push(b as char);
                end += 1;
                last_digit = end;
            } else if matches!(b, b' ' | b'-' | b'(' | b')') && number.len() - 1 < 10 {
                // A few of them between digits (`) `, ` (`).
                let mut look = end;
                while look < end + 3 && bytes.get(look).is_some_and(|b| matches!(b, b' ' | b'-' | b'(' | b')')) {
                    look += 1;
                }
                if !bytes.get(look).is_some_and(u8::is_ascii_digit) {
                    break;
                }
                end = look;
            } else {
                break;
            }
        }
        let digits = number.len() - 1;
        let amount = matches!(bytes.get(last_digit), Some(b'.' | b',')) && bytes.get(last_digit + 1).is_some_and(u8::is_ascii_digit);
        if (8..=15).contains(&digits) && !amount && !bytes.get(last_digit).is_some_and(u8::is_ascii_alphanumeric) {
            found.push((plus..last_digit, number));
        }
    }
    found
}

/// The key tokens are made with: kept next to the state, made on first use; written whole under a name of its own
/// and linked in place only where none is, so two windows making one at once both end with the first. None when the
/// system gives no random bytes: then nothing is told. Read off the UI thread.
pub fn key() -> Result<Vec<u8>, String> {
    static KEY: std::sync::OnceLock<Result<Vec<u8>, String>> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        let fresh = || -> Result<Vec<u8>, String> {
            let mut key = vec![0u8; 32];
            ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut key).map_err(|_| "the system gave no random bytes for the masking key".to_string())?;
            Ok(key)
        };
        // Tests keep theirs in memory: the user's state is not touched.
        if cfg!(test) {
            return fresh();
        }
        let dir = crate::state::state_dir();
        let path = dir.join("mask.key");
        let read = || std::fs::read(&path).ok().filter(|key| key.len() == 32);
        match std::fs::read(&path) {
            Ok(key) if key.len() == 32 => return Ok(key),
            // One there that cannot be read (its rights): not replaced, or every token would change for good.
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("the masking key {} could not be read: {e}", path.display())),
            _ => {}
        }
        let key = fresh()?;
        let _ = std::fs::create_dir_all(&dir);
        let own = dir.join(format!("mask.key.{}", std::process::id()));
        let written = (|| -> std::io::Result<()> {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&own)?;
            std::io::Write::write_all(&mut file, &key)?;
            file.sync_all()
        })();
        if written.is_ok() {
            match std::fs::hard_link(&own, &path) {
                Ok(()) => {}
                // One there that is no key (cut short, of another length): ours in its place.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if read().is_none() {
                        let _ = std::fs::rename(&own, &path);
                    }
                }
                // No links where the state is (exFAT, some network mounts): moved in place.
                Err(_) => {
                    let _ = std::fs::rename(&own, &path);
                }
            }
        }
        let _ = std::fs::remove_file(&own);
        // The one in place: ours, or another window's made first; ours alone where none could be kept.
        Ok(read().unwrap_or_else(|| {
            eprintln!("ideae: the masking key could not be kept in {}: tokens differ after a restart", path.display());
            key
        }))
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masker() -> Masker {
        Masker::new(b"a key of the tests", &columns_of(Driver::Postgres, None))
    }

    fn source(table: &str, column: &str) -> ColumnSource {
        ColumnSource { database: None, table: table.into(), column: column.into() }
    }

    #[test]
    fn a_person_s_columns_are_masked_whole_by_name_or_source() {
        let m = masker();
        for name in ["email", "E_MAIL_ADDRESS", "first_name", "firstName", "date_of_birth", "phone_number", "IBAN", "card_holder_name", "name", "customer_name", "debtorName", "client_surname", "nickname", "email_account", "address_lat", "emailVerifiedFormat"] {
            assert!(m.masks_column(name, None), "{name}");
        }
        for name in ["id", "client_id", "amount", "currency", "status", "created_at", "table_name", "bank_name", "address_id", "addressId", "email_verified_at", "phone_verified", "token_type", "email_template_id"] {
            assert!(!m.masks_column(name, None), "{name}");
        }
        for name in ["national_id", "personal_id", "tax_id"] {
            assert!(m.masks_column(name, None), "a pattern that ends so too: {name}");
        }
        assert!(m.masks_column("x", Some(&source("clients", "email"))), "an alias does not hide the column it reads");
        assert!(m.masks_column("email", Some(&source("clients", "id"))), "nor does a column hide an alias of a person's");
        let own = Masker::new(b"k", &parse_columns("note,\n *_holder, clients.name, !currencies.name, name"));
        assert!(own.masks_column("note", None) && own.masks_column("card_holder", None) && !own.masks_column("email", None));
        assert!(own.masks_column("name", Some(&source("clients", "name"))) && !own.masks_column("name", Some(&source("currencies", "name"))), "one table's left out");
        assert!(own.masks_column("label", Some(&source("Clients", "Name"))), "one table's");
        // A table outside the search path, as Postgres names it; a pattern of one schema's.
        let schema = Masker::new(b"k", &parse_columns("clients.note, crm.leads.note"));
        assert!(schema.masks_column("note", Some(&source("crm.clients", "note"))), "of any schema");
        assert!(schema.masks_column("note", Some(&source("crm.leads", "note"))) && !schema.masks_column("note", Some(&source("sales.leads", "note"))), "of that schema");
        let in_database = |database: &str| ColumnSource { database: Some(database.into()), table: "leads".into(), column: "note".into() };
        assert!(schema.masks_column("note", Some(&in_database("crm"))) && !schema.masks_column("note", Some(&in_database("sales"))), "MySQL's database");
        assert!(schema.masks_column("note", Some(&source("leads", "note"))), "Postgres's search path: of any");
        let left_out = Masker::new(b"k", &parse_columns("note, !sales.clients.note"));
        assert!(!left_out.masks_column("note", Some(&source("sales.clients", "note"))) && left_out.masks_column("note", Some(&source("clients", "note"))), "left out only where surely that schema's");
        // A server's own: its passwords and the values its statistics hold, the list of the connection's kind.
        let (postgres, mysql) = (Masker::new(b"k", &columns_of(Driver::Postgres, None)), Masker::new(b"k", &columns_of(Driver::MySql, None)));
        assert!(postgres.masks_column("most_common_vals", None) && postgres.masks_column("passwd", None) && !mysql.masks_column("most_common_vals", None));
        assert!(mysql.masks_column("HISTOGRAM", None) && mysql.masks_column("authentication_string", None) && !postgres.masks_column("histogram", None));
        for name in ["last_ip", "registration_ip", "client_ip"] {
            assert!(postgres.masks_column(name, None), "{name}");
        }
        assert!(postgres.names_a_statement("left(query, 200)") && postgres.names_a_statement("SUBSTRING(INFO, 1, 100)") && !postgres.names_a_statement("left(label, 2)"));
    }

    #[test]
    fn a_statement_that_names_a_person_masks_its_expressions() {
        let m = masker();
        assert!(m.names_a_person("SELECT first_name || ' ' || last_name AS client FROM clients"));
        assert!(m.names_a_person("SELECT payload->>'firstName' FROM requests"));
        assert!(m.names_a_person("SELECT count(*) FROM clients WHERE email IS NULL"));
        assert!(!m.names_a_person("SELECT count(*), status FROM payments WHERE created_at > now() - interval '1 day'"));
        assert!(m.is_statement("query", None) && m.is_statement("x", Some(&source("pg_stat_activity", "query"))) && !m.is_statement("note", None));
    }

    #[test]
    fn the_same_value_the_same_token_another_another() {
        let m = masker();
        assert_eq!(m.token("ann@example.com"), m.token("ann@example.com"));
        assert_ne!(m.token("ann@example.com"), m.token("bob@example.com"));
        assert_ne!(m.token("ann@example.com"), Masker::new(b"another key", &[]).token("ann@example.com"), "keyed: a guess hashed elsewhere matches nothing");
        assert!(m.token("x").starts_with("MASKED:") && m.token("x").len() == "MASKED:".len() + 16);
        assert_eq!(m.whole("Ann Lee"), m.token("Ann Lee"));
        assert_eq!(m.whole(" LT121000011101001000 "), format!("LT12-{}", m.token("LT121000011101001000")), "spaces aside");
        assert_eq!(m.shapes("ANN@Example.com"), m.token("ann@example.com"), "an email's case aside");
        assert_eq!(m.shapes("ann%40example.com"), m.token("ann@example.com"), "as a URL writes it");
    }

    #[test]
    fn emails_ibans_cards_and_phones_are_masked_anywhere() {
        let m = masker();
        let text = "Paid by ann.lee+1@mail.example.com from LT12 1000 0111 0100 1000 to DE89370400440532013000, card 4111 1111 1111 1111, call +370 (600) 12-345, ref 1733900000000.";
        let told = m.shapes(text);
        assert!(!told.contains("ann.lee") && told.contains(&m.token("ann.lee+1@mail.example.com")), "{told}");
        assert!(told.contains(&format!("LT12-{}", m.token("LT121000011101001000"))) && !told.contains("0111 0100"), "{told}");
        assert!(told.contains(&format!("DE89-{}", m.token("DE89370400440532013000"))), "{told}");
        assert!(told.contains("411111…1111") && told.contains(&format!("call {},", m.token("+37060012345"))) && told.ends_with("ref 1733900000000."), "{told}");
        assert_eq!(m.shapes("müller@münchen.de, pan 4111111111111111."), format!("{}, pan 411111…1111.", m.token("müller@münchen.de")));
        assert_eq!(m.shapes("+37060012345 100"), format!("{} 100", m.token("+37060012345")), "a number after a whole phone is not its");
        assert_eq!(m.shapes("ann@example.com-2"), format!("{}-2", m.token("ann@example.com")));
        // Not a shape: a wrong check, a number of another length or in a longer one, single digits, an @ of no
        // domain, a + of no phone.
        for text in ["LT12 1000 0111 0100 1001", "4111 1111 1111 1112", "order 12345678901234567 and 1234", "94111111111111111", "4 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1", "@user and a@b", "1+2 and +12", "TX4000000000000002", "balance +12500000.00"] {
            assert_eq!(m.shapes(text), text);
        }
    }

    /// Two pieces that overlap are one, so no tail of either is left: an IBAN that runs into an email.
    #[test]
    fn overlapping_pieces_are_one() {
        let m = masker();
        let text = "LT12 1000 0111 0100 1000-ann@example.com";
        assert_eq!(m.text(text), m.token(text));
    }

    /// Long runs of digits and of capitals in groups read each candidate a bounded length: no time beyond the text's.
    #[test]
    fn long_runs_take_no_time() {
        let m = masker();
        let ids: String = (0..6000).map(|n| format!("{} ", 4_000_000 + n)).collect();
        let hex: String = (0..6000).map(|n| format!("AB{:02} ", n % 100)).collect();
        let angles = format!("{}>", "a <1 ".repeat(20_000));
        let started = std::time::Instant::now();
        for text in [&ids, &hex, &angles] {
            let _ = m.text(text);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
    }

    #[test]
    fn json_is_masked_under_a_person_s_keys() {
        let m = masker();
        let told = m.text(r#"{"id": 7, "client": {"first_name": "Ann", "address": {"city": "Vilnius"}}, "note": "write to ann@example.com", "birth_date": 19900101}"#);
        let json: serde_json::Value = serde_json::from_str(&told).unwrap();
        assert_eq!(json["id"], 7);
        assert_eq!(json["client"]["first_name"], m.token("Ann"));
        assert_eq!(json["client"]["address"]["city"], m.token("Vilnius"), "all under a person's key");
        assert_eq!(json["note"], format!("write to {}", m.token("ann@example.com")));
        assert_eq!(json["birth_date"], m.token("19900101"));
        assert_eq!(m.text("{not json, ann@example.com"), format!("{{not json, {}", m.token("ann@example.com")));
        assert_eq!(m.text(r#"{"a": [1, "x"], "status": "ACSC"}"#), r#"{"a": [1, "x"], "status": "ACSC"}"#, "nothing of a person's: as it was");
    }

    /// JSON in a line of a log, cut short, with escapes, after a stray quote, inside a string of other JSON, as a
    /// Python dict or a Ruby hash: read as it comes.
    #[test]
    fn json_in_other_text_cut_short_escaped_and_in_other_quotes() {
        let m = masker();
        let told = m.text(r#"POST /clients {"firstName":"Ann \"A\"","tags":["vip"],"address":{"street":"Main 1","zip":"01100"},"amount":5,"lastName":"Le"#);
        assert_eq!(
            told,
            format!(r#"POST /clients {{"firstName":"{}","tags":["vip"],"address":{{"street":"{}","zip":"{}"}},"amount":5,"lastName":"{}"#, m.token("Ann \"A\""), m.token("Main 1"), m.token("01100"), m.token("Le"))
        );
        assert_eq!(m.text(r#"{"phone": 37060000000, "ok": true}"#), format!(r#"{{"phone": "{}", "ok": true}}"#, m.token("37060000000")));
        assert_eq!(m.text(r#"{"name": null}"#), r#"{"name": null}"#);
        assert_eq!(m.text(r#"size 5" screen {"first_name": "Ann"}"#), format!(r#"size 5" screen {{"first_name": "{}"}}"#, m.token("Ann")), "a stray quote");
        assert_eq!(m.text(r#"{"body":"{\"first_name\":\"Ann\",\"id\":3}"}"#), format!(r#"{{"body":"{{\"first_name\":\"{}\",\"id\":3}}"}}"#, m.token("Ann")), "escaped in a string");
        assert_eq!(m.text("{'first_name': 'Ann', 'id': 3}"), format!("{{'first_name': '{}', 'id': 3}}", m.token("Ann")), "a Python dict");
        assert_eq!(m.text(r#"{"email"=>"ann@x.io", :id=>3}"#), format!(r#"{{"email"=>"{}", :id=>3}}"#, m.token("ann@x.io")), "a Ruby hash");
        assert_eq!(m.text(r#""name": Ann Lee, "id": 3"#), format!(r#""name": "{}", "id": 3"#, m.token("Ann Lee")), "not JSON: a name's words");
        assert_eq!(m.text(r#"{'name': "O'Brien", 'id': 3}"#), format!(r#"{{'name': "{}", 'id': 3}}"#, m.token("O'Brien")), "a Python dict's other quote");
    }

    /// XML: the text of a person's element and of all in it, namespaces aside, escaped, cut short too; the rest as it is.
    #[test]
    fn xml_is_masked_in_a_person_s_elements() {
        let m = masker();
        let sepa = "<?xml version=\"1.0\"?><Document xmlns=\"urn:iso\"><Dbtr><Nm>Ona K</Nm><PstlAdr><StrtNm>Gedimino</StrtNm>\
            <TwnNm>Vilnius</TwnNm><Ctry>LT</Ctry></PstlAdr></Dbtr><DbtrAcct><Id><IBAN>LT121000011101001000</IBAN></Id></DbtrAcct>\
            <DbtrAgt><FinInstnId><BICFI>LIABLT2X</BICFI></FinInstnId></DbtrAgt><Amt Ccy=\"EUR\">12.50</Amt>\
            <!-- a < b --><Cdtr><ns2:Nm><![CDATA[Jonas & Co]]><!-- Jonas --></ns2:Nm></Cdtr><Ustrd>Invoice 42 for x@mail.example</Ustrd></Document>";
        let told = m.text(sepa);
        for gone in ["Ona K", "Gedimino", "Vilnius", "Jonas", "LT121000011101001000", "x@mail.example"] {
            assert!(!told.contains(gone), "{gone}: {told}");
        }
        for kept in ["<Nm>", "</TwnNm>", "LIABLT2X", "12.50", "Invoice 42 for", "<!-- a < b -->", "urn:iso"] {
            assert!(told.contains(kept), "{kept}: {told}");
        }
        assert!(told.contains(&format!("<Nm>{}</Nm>", m.token("Ona K"))) && told.contains(&format!("<Ctry>{}</Ctry>", m.token("LT"))), "all in an address");
        // In JSON as PHP writes it, its slashes escaped: the element closes where it does, the amount after it kept.
        let php = r#"{"xml":"<Dbtr><Nm>Ona K<\/Nm><\/Dbtr><Amt>12.50<\/Amt><Br\/><Ustrd>Invoice<\/Ustrd>"}"#;
        assert_eq!(m.text(php), format!(r#"{{"xml":"<Dbtr><Nm>{}<\/Nm><\/Dbtr><Amt>12.50<\/Amt><Br\/><Ustrd>Invoice<\/Ustrd>"}}"#, m.token("Ona K")));
        assert!(told.contains(&format!("<IBAN>LT12-{}</IBAN>", m.token("LT121000011101001000"))), "an IBAN keeps its country: {told}");
        assert!(told.contains(&format!("<![CDATA[{}]]>", m.token("Jonas & Co"))), "{told}");
        assert_eq!(m.text("<Dbtr><Nm>Ona Ka"), format!("<Dbtr><Nm>{}", m.token("Ona Ka")), "cut short inside a name");
        assert_eq!(m.text("sent &lt;Nm&gt;Ona K&lt;/Nm&gt;"), format!("sent &lt;Nm&gt;{}&lt;/Nm&gt;", m.token("Ona K")), "escaped for HTML");
        assert_eq!(m.text(r#"{"xml":"<Nm>Ona K</Nm>"}"#), format!(r#"{{"xml":"<Nm>{}</Nm>"}}"#, m.token("Ona K")), "escaped for JSON");
        for text in ["if a < b and c > d", "x<3 && y>2", "<br> line <Amt>5</Amt>"] {
            assert_eq!(m.text(text), text);
        }
    }

    /// `key=value` and `key: value` of a person's data: a form's body, a query string, a log's line, a statement quoted.
    #[test]
    fn key_value_pairs_are_masked() {
        let m = masker();
        assert_eq!(m.text("first_name=Ann&amount=5&email=ann%40mail"), format!("first_name={}&amount=5&email={}", m.token("Ann"), m.token("ann%40mail")));
        assert_eq!(m.text("WHERE c.name = 'O''Brien' AND id=7"), format!("WHERE c.name = '{}' AND id=7", m.token("O''Brien")));
        assert_eq!(m.text("client[name]=Ann Lee status=OK"), format!("client[name]={} status=OK", m.token("Ann Lee")));
        assert_eq!(m.text("Name: Ann Lee, Amount: 5"), format!("Name: {}, Amount: 5", m.token("Ann Lee")));
        assert_eq!(m.text("name:Ludwig van Beethoven"), format!("name:{}", m.token("Ludwig van Beethoven")));
        // A line's value to its end or the next key: in small letters, with its commas, after a tab; digits after a
        // person's key.
        assert_eq!(m.text("Name: ann lee"), format!("Name: {}", m.token("ann lee")));
        assert_eq!(m.text("Address: Gedimino pr. 9-12, Vilnius\nAmount: 5"), format!("Address: {}\nAmount: 5", m.token("Gedimino pr. 9-12, Vilnius")));
        assert_eq!(m.text("Name:\tAnn Lee"), format!("Name:\t{}", m.token("Ann Lee")));
        assert_eq!(m.text("name: Ann Lee status: OK"), format!("name: {} status: OK", m.token("Ann Lee")));
        assert_eq!(m.text("dob:1990-01-01 personal_code:39001010000"), format!("dob:{} personal_code:{}", m.token("1990-01-01"), m.token("39001010000")));
        assert_eq!(m.text("{phone:37060012345}"), format!("{{phone:{}}}", m.token("37060012345")));
        // Within what holds it: a JSON string, a log's quoted field, a statement's string, a line's `|`.
        assert_eq!(m.text(r#"{"msg":"name: Ann Lee","level":"info"}"#), format!(r#"{{"msg":"name: {}","level":"info"}}"#, m.token("Ann Lee")));
        assert_eq!(m.text(r#"msg="user name: Ann Lee" request_id=abc"#), format!(r#"msg="user name: {}" request_id=abc"#, m.token("Ann Lee")));
        assert_eq!(m.text("Name: Ann Lee | Amount: 5"), format!("Name: {} | Amount: 5", m.token("Ann Lee")));
        assert_eq!(m.text("Name: O'Brien"), format!("Name: {}", m.token("O'Brien")));
        assert_eq!(m.text("name:Šarūnas Jonaitis"), format!("name:{}", m.token("Šarūnas Jonaitis")), "a name of any script");
        assert_eq!(m.text("Name: Šarūnas O'Šimkus"), format!("Name: {}", m.token("Šarūnas O'Šimkus")), "an apostrophe inside a name of any script");
        for text in ["a == b", "name != x", "x <= name", "id=5&status=OK", "x::text", "at 10:00", "http://name.example", "name := 1"] {
            assert_eq!(m.text(text), text);
        }
    }

    /// Another session's statement: its quoted values of a person's kind masked, its words, numbers and dates kept;
    /// an error: the value it quotes, not the column it names.
    #[test]
    fn statements_and_errors_keep_their_words() {
        let m = masker();
        assert_eq!(
            m.statement("INSERT INTO clients VALUES (7, 'Ann', 'Lee', '2026-12-11', '37060012345', '12.50', 'COMPLETED', '3f2a9c1e-0b7d-4e5f-9a1b-2c3d4e5f6a7b', '2026-12-11 10:00:00')", Driver::Postgres),
            format!(
                "INSERT INTO clients VALUES (7, '{}', '{}', '{}', '{}', '12.50', 'COMPLETED', '3f2a9c1e-0b7d-4e5f-9a1b-2c3d4e5f6a7b', '2026-12-11 10:00:00')",
                m.token("Ann"),
                m.token("Lee"),
                m.token("2026-12-11"),
                m.token("37060012345")
            ),
            "a date alone could be a birth; a time of a day is not"
        );
        // Postgres's standard string takes a backslash as it is; its quoted names are kept.
        assert_eq!(m.statement(r#"INSERT INTO "Client"."Name" VALUES ('C:\', 'Ann Lee')"#, Driver::Postgres), format!(r#"INSERT INTO "Client"."Name" VALUES ('{}', '{}')"#, m.token("C:\\"), m.token("Ann Lee")));
        assert!(!no_person_s("LEE") && no_person_s("COMPLETED") && no_person_s("SEPA_INSTANT") && !no_person_s("1990-01-01 00:00:00") && no_person_s("2026-12-11 10:00:00"));
        // A name in capitals is no status; MySQL's double quotes are strings; short codes are a person's too.
        assert_eq!(
            m.statement(r#"INSERT INTO c VALUES ('JONAS JONAITIS', "Ann", '600123')"#, Driver::MySql),
            format!(r#"INSERT INTO c VALUES ('{}', "{}", '{}')"#, m.token("JONAS JONAITIS"), m.token("Ann"), m.token("600123"))
        );
        assert_eq!(m.error(r#"invalid input syntax for type integer: "Ann""#), format!(r#"invalid input syntax for type integer: "{}""#, m.token("Ann")));
        assert_eq!(m.error(r#"value "37060012345" is out of range for type integer"#), format!(r#"value "{}" is out of range for type integer"#, m.token("37060012345")));
        assert_eq!(m.error(r#"column "first_name" does not exist"#), r#"column "first_name" does not exist"#);
    }
}
