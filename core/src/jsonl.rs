//! Files of one JSON value a line: read, added to, written again whole.

use std::io::{BufRead, Read as _, Seek as _, Write as _};
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Every line of `path` that reads as a `T`; none when there is no file.
pub fn read<T: DeserializeOwned>(path: &Path) -> Vec<T> {
    // By bytes: a line torn in the middle of a letter is that line's loss alone.
    std::fs::read(path).map(|bytes| bytes.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()).collect()).unwrap_or_default()
}

/// `value` as a line at the end of `path`, its folder made if missing. A
/// line written by one `write` call: appends of several processes do not
/// interleave within it.
pub fn append<T: Serialize + ?Sized>(path: &Path, value: &T) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).map_err(std::io::Error::other)?;
    line.push('\n');
    append_line(path, &line)
}

fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    let written = file.write_all(line.as_bytes());
    if written.is_err() {
        // A part of it may be there: the next is not written onto it.
        let _ = file.write_all(b"\n");
    }
    written
}

/// `path` written again whole with these values, a line each.
pub fn rewrite<'a, T: Serialize + 'a>(path: &Path, values: impl IntoIterator<Item = &'a T>) -> std::io::Result<()> {
    let text: String = values.into_iter().filter_map(|v| serde_json::to_string(v).ok()).map(|l| l + "\n").collect();
    crate::fsx::write_atomic(path, text.as_bytes())
}

/// A log kept from growing: once over `most` bytes, cut to its newer half
/// of lines, whole.
pub fn cap(path: &Path, most: u64) {
    if std::fs::metadata(path).map_or(0, |m| m.len()) <= most {
        return;
    }
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let kept = lines[lines.len() / 2..].join("\n") + "\n";
    let _ = crate::fsx::write_atomic(path, kept.as_bytes());
}

/// A file that grows a line at a time (a transcript), read on from where
/// the last read stopped.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Followed {
    pub len: u64,
    pub mtime: u64,
    /// Read up to here, and the hash of what is before it.
    pub offset: u64,
    pub tail: u64,
}

/// What a read on gives.
pub enum Line<'a> {
    /// The file is not the one read before (shorter, or what was read is
    /// not there as it was): it is read from its start, and what was taken
    /// of it before is to be let go.
    Anew,
    Whole(&'a [u8]),
}

/// How much of what was read before is hashed to know it is still there.
const TAIL: u64 = 4096;

impl Followed {
    /// The lines written since the last read, each whole: one still being
    /// written waits for its end. False, with nothing read, when the file
    /// is as it was.
    pub fn read_on(&mut self, path: &Path, mut take: impl FnMut(Line)) -> std::io::Result<bool> {
        let mut file = std::fs::File::open(path)?;
        let meta = file.metadata()?;
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        if self.len == meta.len() && self.mtime == mtime {
            return Ok(false);
        }
        if meta.len() < self.offset || tail_hash(&mut file, self.offset) != self.tail {
            *self = Followed::default();
            take(Line::Anew);
        }
        file.seek(std::io::SeekFrom::Start(self.offset))?;
        let mut reader = std::io::BufReader::new(&mut file);
        let offset = &mut self.offset;
        whole_lines(&mut reader, |line, read| {
            *offset += read;
            take(Line::Whole(line));
        })?;
        drop(reader);
        self.tail = tail_hash(&mut file, self.offset);
        (self.len, self.mtime) = (meta.len(), mtime);
        Ok(true)
    }
}

/// The hash of up to [`TAIL`] bytes before `offset`.
fn tail_hash(file: &mut std::fs::File, offset: u64) -> u64 {
    let from = offset.saturating_sub(TAIL);
    let mut bytes = vec![0; (offset - from) as usize];
    if file.seek(std::io::SeekFrom::Start(from)).is_err() || file.read_exact(&mut bytes).is_err() {
        return 0;
    }
    crate::paths::stable_hash(&bytes)
}

/// Whole lines of `reader`, each to `line` with the bytes it took; a line
/// still being written is left for when it is whole.
pub fn whole_lines(reader: &mut impl BufRead, mut line: impl FnMut(&[u8], u64)) -> std::io::Result<()> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let read = reader.read_until(b'\n', &mut buf)?;
        if read == 0 || buf.last() != Some(&b'\n') {
            return Ok(());
        }
        line(&buf, read as u64);
    }
}

#[cfg(test)]
mod tests;
