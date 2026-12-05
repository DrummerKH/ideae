//! What a language server said beside its answers: its stderr, its
//! `window/logMessage` and `window/showMessage`, and its start and end as
//! ideae saw them. Kept in memory, the newest megabyte, for its log tab.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

pub const MAX_BYTES: usize = 1 << 20;
/// A line longer than this is cut: a server can print a whole JSON blob.
const MAX_LINE_CHARS: usize = 4000;

pub struct ServerLog {
    started: Instant,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    lines: VecDeque<String>,
    bytes: usize,
    /// Lines ever added: a reader asks for those after the last it saw.
    added: u64,
}

/// What came since a reader last asked.
pub struct Since {
    pub lines: Vec<String>,
    /// To ask with next time.
    pub seen: u64,
    /// Lines the reader never saw were dropped to keep the bound: it starts over.
    pub cut: bool,
}

impl Default for ServerLog {
    fn default() -> Self {
        Self { started: Instant::now(), inner: Mutex::default() }
    }
}

impl ServerLog {
    /// A line, stamped with the time since the server started.
    pub fn add(&self, what: &str) {
        let at = self.started.elapsed().as_secs_f32();
        for line in what.lines() {
            let mut text: String = line.chars().take(MAX_LINE_CHARS).collect();
            if text.len() < line.len() {
                text.push('…');
            }
            let entry = format!("{at:8.2}  {text}");
            let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.bytes += entry.len();
            inner.lines.push_back(entry);
            inner.added += 1;
            while inner.bytes > MAX_BYTES {
                match inner.lines.pop_front() {
                    Some(old) => inner.bytes -= old.len(),
                    None => break,
                }
            }
        }
    }

    pub fn since(&self, seen: u64) -> Since {
        let inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let first = inner.added - inner.lines.len() as u64;
        let cut = seen < first;
        let from = if cut { 0 } else { (seen - first) as usize };
        Since { lines: inner.lines.iter().skip(from).cloned().collect(), seen: inner.added, cut }
    }

    /// The last line the server itself said, not ideae's of it.
    pub fn last_said(&self) -> Option<String> {
        let inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inner
            .lines
            .iter()
            .rev()
            .filter_map(|line| line.trim_start().split_once("  ").map(|(_, text)| text.trim()))
            .find(|text| !text.is_empty() && !text.starts_with("ideae:"))
            .map(str::to_string)
    }

    pub fn added(&self) -> u64 {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).added
    }
}

/// A server's stderr, line by line into its log, as bytes come: not text
/// in every encoding a program might write.
pub fn follow(stream: impl std::io::Read + Send + 'static, log: std::sync::Arc<ServerLog>, program: &str) {
    let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(stream)));
    let theirs = slot.clone();
    let started = std::thread::Builder::new().name(format!("lsp-err-{program}")).spawn(move || {
        if let Some(stream) = theirs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            read_lines(stream, &log);
        }
    });
    if started.is_err() {
        // Its pipe closed, a server that writes to it would die of SIGPIPE: kept open, unread.
        std::mem::forget(slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take());
    }
}

/// Lines into the log; of a long one only its start is kept, the rest read and dropped.
fn read_lines(stream: impl std::io::Read, log: &ServerLog) {
    use std::io::BufRead as _;
    const MOST: usize = MAX_LINE_CHARS * 4;
    let mut reader = std::io::BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        let (used, ended) = match reader.fill_buf() {
            Ok([]) | Err(_) => {
                if !line.is_empty() {
                    log.add(String::from_utf8_lossy(&line).trim_end());
                }
                return;
            }
            Ok(bytes) => match bytes.iter().position(|b| *b == b'\n') {
                Some(at) => {
                    let room = MOST.saturating_sub(line.len());
                    line.extend_from_slice(&bytes[..at.min(room)]);
                    (at + 1, true)
                }
                None => {
                    let room = MOST.saturating_sub(line.len());
                    line.extend_from_slice(&bytes[..bytes.len().min(room)]);
                    (bytes.len(), false)
                }
            },
        };
        reader.consume(used);
        if ended {
            log.add(String::from_utf8_lossy(&line).trim_end());
            line.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_gets_what_came_since_and_starts_over_when_it_was_dropped() {
        let log = ServerLog::default();
        log.add("one\ntwo");
        let first = log.since(0);
        assert_eq!(first.lines.len(), 2);
        assert!(first.lines[1].ends_with("  two") && !first.cut);
        log.add("три 🎉");
        let next = log.since(first.seen);
        assert_eq!(next.lines.len(), 1);
        assert!(next.lines[0].ends_with("три 🎉"));
        assert!(log.since(next.seen).lines.is_empty());

        let long = "ж".repeat(MAX_LINE_CHARS + 10);
        for _ in 0..(MAX_BYTES / (MAX_LINE_CHARS * 2)) + 10 {
            log.add(&long);
        }
        let after = log.since(next.seen);
        assert!(after.cut, "the bound dropped what the reader had not seen");
        assert!(after.lines.iter().all(|l| l.ends_with('…')));
        assert!(after.lines.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
    }

    #[test]
    fn the_last_line_the_server_said_is_its_own() {
        let log = ServerLog::default();
        assert_eq!(log.last_said(), None);
        log.add("ideae: starting it");
        log.add("This build of kotlin-server has expired.  Download a new one");
        log.add("ideae: the server ended");
        assert_eq!(log.last_said().as_deref(), Some("This build of kotlin-server has expired.  Download a new one"));
    }

    #[test]
    fn a_long_line_of_stderr_is_kept_short_and_the_next_one_whole() {
        let log = ServerLog::default();
        let mut out = "я".repeat(MAX_LINE_CHARS * 10).into_bytes();
        out.extend_from_slice(b"\nnext\nlast");
        read_lines(out.as_slice(), &log);
        let lines = log.since(0).lines;
        assert_eq!(lines.len(), 3);
        assert!(lines[0].ends_with('…') && lines[0].len() < MAX_LINE_CHARS * 3);
        assert!(lines[1].ends_with("  next") && lines[2].ends_with("  last"));
    }
}
