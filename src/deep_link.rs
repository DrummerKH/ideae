//! A ticket asked for from outside the window: `ideae ticket DEV-123` on
//! the command line, `ideae://ticket/DEV-123` from a browser's link or a
//! bookmarklet. The window that runs gets it (a socket of its own, per
//! state, so a test run's never takes the user's); none running, the app
//! starts and takes it then. The task of that ticket comes to the front,
//! or New task opens with its key.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::PathBuf;
use std::sync::Mutex;

/// The scheme a link to the app has: the dev build is an app of its own.
pub const SCHEME: &str = if cfg!(debug_assertions) { "ideae-dev" } else { "ideae" };

/// What a line from outside asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    Ticket(String),
}

/// `ticket DEV-123`, or `ideae://ticket/DEV-123` (`ideae-dev://` for the dev
/// build), `ideae://ticket?key=DEV-123`.
pub fn parse(line: &str) -> Option<Asked> {
    let line = line.trim();
    let key = if let Some(rest) = line.strip_prefix("ticket ") {
        rest.trim().to_string()
    } else {
        let rest = line.strip_prefix(SCHEME).and_then(|r| r.strip_prefix("://"))?;
        let rest = rest.strip_prefix("ticket")?;
        let key = match (rest.strip_prefix('/'), rest.strip_prefix("?key=")) {
            (Some(path), _) => path.split(['?', '#']).next().unwrap_or_default(),
            (_, Some(query)) => query.split('&').next().unwrap_or_default(),
            _ => "",
        };
        key.trim_end_matches('/').replace("%23", "#").replace("%2F", "/")
    };
    // A key, or `group/project#4` read as written; nothing longer or stranger.
    let ok = !key.is_empty() && key.chars().count() <= 120 && key.chars().all(|c| c.is_ascii_alphanumeric() || "-_#./".contains(c));
    ok.then_some(Asked::Ticket(key))
}

/// A file a `file://` link of a terminal's output points to (an OSC 8
/// hyperlink), and its 1-based line if the link tells it: `#L12`,
/// `#L12-L20`, `#12`, or `:12` (`:12:5`) at the end of the path. Its query
/// and fragment are not of the path; an escaped `#` or `?` is. One naming
/// this machine (`ls --hyperlink`'s) is of here.
pub fn file_url_target(url: &str) -> Option<(std::path::PathBuf, Option<u32>)> {
    let (rest, fragment) = url.split_once('#').map_or((url, None), |(rest, fragment)| (rest, Some(fragment)));
    let rest = rest.split_once('?').map_or(rest, |(rest, _)| rest);
    let local = match rest.strip_prefix("file://").and_then(|after| after.split_once('/')) {
        Some((host, path)) if !host.is_empty() && is_this_host(host) => format!("file:///{path}"),
        _ => rest.to_string(),
    };
    let path = file_url_path(&local)?;
    // Windows: `file:///C:/x` is `C:/x`.
    #[cfg(windows)]
    let path = match path.to_str().and_then(|p| p.strip_prefix('/')) {
        Some(drive) if drive.as_bytes().get(1) == Some(&b':') => std::path::PathBuf::from(drive),
        _ => path,
    };
    let number = |text: &str| -> Option<u32> {
        let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok().filter(|&n| n > 0)
    };
    if let Some(line) = fragment.and_then(|f| number(f.strip_prefix('L').unwrap_or(f))) {
        return Some((path, Some(line)));
    }
    // `name:12` or `name:12:5`, a name with no such end being taken whole.
    let text = path.to_string_lossy().into_owned();
    let mut parts = text.rsplitn(3, ':');
    let (last, middle) = (parts.next(), parts.next());
    let all_digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let (cut, line) = match (last, middle) {
        (Some(col), Some(line)) if all_digits(col) && all_digits(line) && parts.next().is_some() => (col.len() + line.len() + 2, number(line)),
        (Some(line), _) if all_digits(line) => (line.len() + 1, number(line)),
        _ => return Some((path, None)),
    };
    let kept = text.len().checked_sub(cut).and_then(|end| text.get(..end)).filter(|kept| !kept.is_empty())?;
    Some((std::path::PathBuf::from(kept), line))
}

/// Whether a link's host is this machine: its whole name, or one of the two
/// is the other's first part (`mac` and `mac.local`), not `mac.example.com`
/// for `mac.local`.
fn is_this_host(named: &str) -> bool {
    static HERE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let Some(here) = HERE.get_or_init(host_name) else { return false };
    let short = |long: &str, short: &str| !short.contains('.') && long.split('.').next().is_some_and(|first| first.eq_ignore_ascii_case(short));
    named.eq_ignore_ascii_case(here) || short(here, named) || short(named, here)
}

#[cfg(unix)]
fn host_name() -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: gethostname writes at most `len` bytes into `name`.
    (unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } == 0).then_some(())?;
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    std::str::from_utf8(&name[..end]).ok().map(str::to_string).filter(|host| !host.is_empty())
}

#[cfg(not(unix))]
fn host_name() -> Option<String> {
    None
}

/// The path of a `file://` URL a launcher passes (`%U`), its escapes
/// decoded as UTF-8 bytes: `file:///home/u/%D0%BF%D1%80`, `file://localhost/x`.
/// Another machine's (`file://host/x`) is none of ours.
pub fn file_url_path(arg: &str) -> Option<std::path::PathBuf> {
    let rest = arg.strip_prefix("file://")?;
    let path = match rest.find('/') {
        Some(0) => rest,
        Some(at) if matches!(rest.get(..at), Some("localhost" | "127.0.0.1")) => rest.get(at..)?,
        _ => return None,
    };
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    Some(std::path::PathBuf::from(String::from_utf8(out).ok()?))
}

/// Lines that came before the window was there to take them.
static INBOX: Mutex<(Vec<String>, Option<async_channel::Sender<String>>)> = Mutex::new((Vec::new(), None));

/// Hands a line to the window: now, or when it is there.
pub fn deliver(line: String) {
    let mut inbox = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    match &inbox.1 {
        Some(tx) => {
            let _ = tx.try_send(line);
        }
        None => inbox.0.push(line),
    }
}

/// The window takes the lines: those waiting, then each as it comes.
pub fn connect(tx: async_channel::Sender<String>) {
    let mut inbox = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    for line in inbox.0.drain(..) {
        let _ = tx.try_send(line);
    }
    inbox.1 = Some(tx);
}

/// Where the running window listens: one per state file, so that a run on
/// a scratch state (`IDEAE_STATE`) has its own.
fn address() -> PathBuf {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    crate::state::state_path().hash(&mut h);
    // A test's own, never the user's window.
    if cfg!(test) {
        std::process::id().hash(&mut h);
    }
    crate::state::runtime_dir().join(format!("open-{:016x}", h.finish()))
}

/// Listens for lines from another run of the app, each handed on.
#[cfg(unix)]
pub fn listen() {
    let socket = address().with_extension("sock");
    if let Some(dir) = socket.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Another window of this state listening already: it gets them.
    if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&socket);
    let Ok(listener) = std::os::unix::net::UnixListener::bind(&socket) else { return };
    let _ = std::thread::Builder::new().name("deep-link".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            for line in BufReader::new(stream).lines().map_while(Result::ok).take(4) {
                deliver(line);
            }
        }
    });
}

/// On Windows a loopback port, its address and a token in a file only this
/// user reads: any program can reach the port, only the token's holder is heard.
#[cfg(windows)]
pub fn listen() {
    use std::hash::{BuildHasher as _, Hasher as _};
    let file = address().with_extension("addr");
    if send_to(&file, "") {
        return;
    }
    let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", 0)) else { return };
    let Ok(at) = listener.local_addr() else { return };
    let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let token = format!("{:016x}{:016x}", random(), random());
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&file, format!("{at}/{token}")).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("deep-link".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut lines = BufReader::new(stream).lines().map_while(Result::ok);
            if lines.next().as_deref() != Some(token.as_str()) {
                continue;
            }
            for line in lines.take(4) {
                deliver(line);
            }
        }
    });
}

#[cfg(windows)]
fn send_to(file: &std::path::Path, line: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(file) else { return false };
    let Some((at, token)) = text.trim().split_once('/') else { return false };
    let Ok(at) = at.parse::<std::net::SocketAddr>() else { return false };
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&at, std::time::Duration::from_secs(1)) else { return false };
    writeln!(stream, "{token}\n{line}").is_ok()
}

/// Hands a line to the window that runs; false when none does.
pub fn send(line: &str) -> bool {
    #[cfg(unix)]
    {
        let Ok(mut stream) = std::os::unix::net::UnixStream::connect(address().with_extension("sock")) else { return false };
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(1)));
        writeln!(stream, "{line}").is_ok()
    }
    #[cfg(windows)]
    {
        send_to(&address().with_extension("addr"), line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_link_asks_for() {
        assert_eq!(parse("ticket DEV-123"), Some(Asked::Ticket("DEV-123".into())));
        assert_eq!(parse(&format!("{SCHEME}://ticket/DEV-123")), Some(Asked::Ticket("DEV-123".into())));
        assert_eq!(parse(&format!("{SCHEME}://ticket?key=OPS-7&x=1")), Some(Asked::Ticket("OPS-7".into())));
        assert_eq!(parse(&format!("{SCHEME}://ticket/group/app%2345")), Some(Asked::Ticket("group/app#45".into())));
        assert_eq!(parse(&format!("{SCHEME}://ticket?key=group/app%2345")), Some(Asked::Ticket("group/app#45".into())));
        assert_eq!(parse("ticket $(rm -rf ~)"), None);
        assert_eq!(parse("other://ticket/DEV-1"), None);
        assert_eq!(parse(&format!("{SCHEME}://task/x")), None);
    }

    #[test]
    fn a_launcher_s_file_url() {
        let path = |s: &str| file_url_path(s).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(path("file:///home/u/%D0%BF%D1%80%D0%BE%D0%B5%D0%BA%D1%82%D1%8B/my%20app").as_deref(), Some("/home/u/проекты/my app"));
        assert_eq!(path("file://localhost/a/100%25%23x").as_deref(), Some("/a/100%#x"));
        assert_eq!(path("file:///a/50%").as_deref(), Some("/a/50%"));
        assert_eq!(path("file://elsewhere/a"), None);
        assert_eq!(path("/home/u/app"), None);
    }

    #[test]
    fn a_terminal_s_file_link() {
        let target = |s: &str| file_url_target(s).map(|(p, line)| (p.to_string_lossy().into_owned(), line));
        let at = |p: &str, line: Option<u32>| Some((p.to_string(), line));
        let cyrillic = "file:///home/u/%D0%BF%D1%80%D0%BE%D0%B5%D0%BA%D1%82/My%20Test.php";
        assert_eq!(target(cyrillic), at("/home/u/проект/My Test.php", None));
        assert_eq!(target(&format!("{cyrillic}#L12")), at("/home/u/проект/My Test.php", Some(12)));
        assert_eq!(target(&format!("{cyrillic}#L12-L20")), at("/home/u/проект/My Test.php", Some(12)));
        assert_eq!(target(&format!("{cyrillic}#7")), at("/home/u/проект/My Test.php", Some(7)));
        assert_eq!(target("file:///a/b.php:12"), at("/a/b.php", Some(12)));
        assert_eq!(target("file:///a/b.php%3A12"), at("/a/b.php", Some(12)));
        assert_eq!(target("file:///a/b.php:12:5"), at("/a/b.php", Some(12)));
        assert_eq!(target("file:///a/b.php?x=1#L3"), at("/a/b.php", Some(3)));
        assert_eq!(target("file:///a/c%23%3Fd.md"), at("/a/c#?d.md", None));
        assert_eq!(target("file:///a/dir/"), at("/a/dir/", None));
        assert_eq!(target("file:///a/b.php#top"), at("/a/b.php", None));
        assert_eq!(target("file:///a/v:2:x"), at("/a/v:2:x", None));
        assert_eq!(target("file:///12"), at("/12", None));
        assert_eq!(target("file://elsewhere/a.php"), None);
        if let Some(here) = super::host_name() {
            assert_eq!(target(&format!("file://{here}/a/b.php#L2")), at("/a/b.php", Some(2)), "this machine named");
            let first = here.split('.').next().unwrap_or(&here);
            assert_eq!(target(&format!("file://{first}/a/b.php")), at("/a/b.php", None), "by its first part");
            if here.contains('.') {
                assert_eq!(target(&format!("file://{first}.elsewhere.example/a/b.php")), None, "another machine of that first part");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_line_reaches_the_window_that_listens() {
        let (tx, rx) = async_channel::unbounded();
        connect(tx);
        listen();
        assert!(send("ticket DEV-9"));
        let got = rx.recv_blocking().unwrap();
        assert_eq!(got, "ticket DEV-9");
    }
}
