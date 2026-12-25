//! A connection's URL as a server's console, an `.env` or a JDBC setting has
//! it, taken apart: what fills a connection's form.

use super::config::{Driver, TlsMode};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    pub driver: Driver,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub password: Option<String>,
    pub database: Option<String>,
    pub tls: Option<TlsMode>,
}

/// `%40` and the like as they are meant; one that is not whole stays as written.
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::with_capacity(bytes.len()), 0);
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| (*b as char).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (b, ..) => {
                out.push(b);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// None for what is not yet, or not, the URL of a server the app has a driver for.
pub fn parse(url: &str) -> Option<Parts> {
    let url = url.trim();
    let jdbc = url.starts_with("jdbc:");
    let (scheme, rest) = url.strip_prefix("jdbc:").unwrap_or(url).split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    // `postgresql+psycopg`, `mysql+pymysql`: the driver of someone's library.
    let driver = match scheme.split('+').next()? {
        "mysql" | "mysql2" | "mariadb" => Driver::MySql,
        "postgres" | "postgresql" | "pgsql" => Driver::Postgres,
        "redis" | "rediss" => Driver::Redis,
        _ => return None,
    };
    let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
    // A password may hold a `/` or an `@` not written as it should be: the login ends at the last `@`.
    let (login, address) = match address.rsplit_once('@') {
        Some((login, address)) => (Some(login), address),
        None => (None, address),
    };
    let (authority, database) = address.split_once('/').unwrap_or((address, ""));
    // Several hosts are a cluster's failover: not one address to connect to.
    if authority.contains(',') {
        return None;
    }
    let (host, port) = match authority.strip_prefix('[') {
        Some(bracketed) => {
            let (host, after) = bracketed.split_once(']')?;
            (host, after.strip_prefix(':'))
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    if host.is_empty() {
        return None;
    }
    let port = match port.filter(|p| !p.is_empty()) {
        Some(port) => port.parse().ok().filter(|p| *p > 0)?,
        None => driver.default_port(),
    };
    let some = |text: &str| (!text.is_empty()).then(|| decoded(text));
    let (mut user, mut password) = match login {
        Some(login) => match login.split_once(':') {
            Some((user, password)) => (some(user), some(password)),
            None => (some(login), None),
        },
        None => (None, None),
    };
    let (mut tls, mut encrypted) = (None, scheme == "rediss");
    for (name, value) in query.split('&').filter_map(|pair| pair.split_once('=')) {
        match (name.to_ascii_lowercase().as_str(), value.to_ascii_lowercase().as_str()) {
            ("user", _) if jdbc => user = some(value),
            ("password", _) if jdbc => password = some(value),
            ("sslmode" | "ssl-mode", mode) => {
                tls = match mode {
                    "disable" | "disabled" => Some(TlsMode::Off),
                    "allow" | "prefer" | "preferred" => Some(TlsMode::Prefer),
                    "require" | "required" => Some(TlsMode::Require),
                    "verify-ca" | "verify-full" | "verify_ca" | "verify_identity" => Some(TlsMode::Verify),
                    _ => tls,
                }
            }
            ("ssl" | "usessl" | "tls", "true" | "1") => encrypted = true,
            _ => {}
        }
    }
    // A mode says more than a flag, whichever comes first.
    let tls = tls.or(encrypted.then_some(TlsMode::Require));
    Some(Parts { driver, host: decoded(host), port, user, password, database: some(database), tls })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_gives_the_form_its_fields() {
        let all = parse(" postgres://me:p%40ss@db.internal:5433/shop?sslmode=require ").unwrap();
        assert_eq!(
            all,
            Parts { driver: Driver::Postgres, host: "db.internal".into(), port: 5433, user: Some("me".into()), password: Some("p@ss".into()), database: Some("shop".into()), tls: Some(TlsMode::Require) }
        );
        for query in ["sslmode=verify-full&ssl=true", "ssl=true&sslmode=verify-full"] {
            assert_eq!(parse(&format!("jdbc:postgresql://db/shop?{query}")).unwrap().tls, Some(TlsMode::Verify), "{query}");
        }
        assert_eq!(parse("jdbc:mysql://db/shop?useSSL=true").unwrap().tls, Some(TlsMode::Require));
        let plain = parse("mysql://db").unwrap();
        assert_eq!((plain.driver, plain.port, plain.user, plain.database, plain.tls), (Driver::MySql, 3306, None, None, None));
        assert_eq!(parse("rediss://:secret@cache:6380/2").map(|p| (p.user, p.password, p.port, p.tls)), Some((None, Some("secret".into()), 6380, Some(TlsMode::Require))));
        assert_eq!(parse("jdbc:postgresql://[fd00::1]/shop?user=me&password=x").map(|p| (p.host, p.user, p.password)), Some(("fd00::1".into(), Some("me".into()), Some("x".into()))));
        assert_eq!(parse("postgresql+asyncpg://u:a/b@c@h/d").map(|p| (p.host, p.password)), Some(("h".into(), Some("a/b@c".into()))));
        assert_eq!(parse("mysql://пользователь:пароль%@хост/база%2").map(|p| (p.user, p.password, p.database)), Some((Some("пользователь".into()), Some("пароль%".into()), Some("база%2".into()))));
    }

    #[test]
    fn what_is_no_url_of_ours_gives_nothing() {
        for text in ["", "db-internal", "postgres://", "oracle://h/x", "mysql://a:1,b:2/app", "mysql://h:port/app", "https://example.com"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
