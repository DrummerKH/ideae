//! What the agent does with files: a file shown by its lines, an edit found
//! in it, what to say when it is not there. Asking the host for the file and
//! writing it is the loop's ([`super::agent`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::api::Spec;

/// Of a file at once, unless asked for less.
const LINES: usize = 2000;
const CHARS: usize = 60_000;
const LINE_CHARS: usize = 2000;
/// A picture shown to a model.
pub const PICTURE_MOST: u64 = 5 << 20;
/// Of a command's output, its start and its end.
const OUT_HEAD: usize = 8_000;
const OUT_TAIL: usize = 22_000;

pub fn specs() -> Vec<Spec> {
    let spec = |name: &str, about: &str, takes: Value| Spec { name: name.into(), about: about.into(), takes };
    vec![
        spec(
            "read",
            "Reads a text file, a picture, or lists a folder. Lines come numbered, `number<tab>text`; the number and the tab are not in the file. A long file comes in parts: give offset for the next. Read a file before you edit it; several files are read by several calls in one answer.",
            json!({ "type": "object", "properties": {
                "path": { "type": "string", "description": "Relative to the working folder, or absolute." },
                "offset": { "type": "integer", "description": "The first line to read, counted from 1." },
                "limit": { "type": "integer", "description": "How many lines; 2000 when left out." }
            }, "required": ["path"] }),
        ),
        spec(
            "edit",
            "Replaces old_text with new_text in a file. old_text is the file's text exactly, indentation included and without the line numbers `read` shows, with enough around it to be there once; or set replace_all. Several changes are several calls.",
            json!({ "type": "object", "properties": {
                "path": { "type": "string" },
                "old_text": { "type": "string", "description": "What is there now." },
                "new_text": { "type": "string", "description": "What is to be there instead; empty deletes it." },
                "replace_all": { "type": "boolean", "description": "Every place it is at, not one." }
            }, "required": ["path", "old_text", "new_text"] }),
        ),
        spec(
            "write",
            "Writes a whole file: a new one (its folders are made), or one written anew. To change a part of a file use edit.",
            json!({ "type": "object", "properties": {
                "path": { "type": "string" },
                "content": { "type": "string", "description": "The file's whole text." }
            }, "required": ["path", "content"] }),
        ),
        spec(
            "shell",
            "Runs a command in a shell and gives its output and exit code. Each call is a shell of its own: a `cd` or a variable does not last. Nothing can be typed into it. Use it to search (rg, grep, find), build, test and for git. A command still running after timeout_seconds goes on, and you are told its terminal: call again with that terminal to wait for more of it, with stop to end it. For a server or a watcher set background; one started with `&` is ended with its shell.",
            json!({ "type": "object", "properties": {
                "command": { "type": "string" },
                "workdir": { "type": "string", "description": "The folder to run it in; the working folder when left out." },
                "timeout_seconds": { "type": "integer", "description": "How long to wait for its end: 120 when left out, at most 1800." },
                "background": { "type": "boolean", "description": "Do not wait for its end, only for its first output." },
                "terminal": { "type": "string", "description": "Instead of command: one still running, to look at again." },
                "stop": { "type": "boolean", "description": "With terminal: end it." }
            } }),
        ),
    ]
}

/// A path as the model gives it.
pub fn path(cwd: &Path, given: &str) -> PathBuf {
    let given = given.trim();
    let given = given.strip_prefix("file://").unwrap_or(given);
    if let Some(rest) = given.strip_prefix("~/") {
        if let Some(home) = home() {
            return home.join(rest);
        }
    }
    cwd.join(given)
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).filter(|h| !h.as_os_str().is_empty())
}

/// A text argument, by its name or by what other agents call it.
pub fn word<'a>(args: &'a Value, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|n| args.get(n)).and_then(Value::as_str)
}

/// A number, written as one or as a text.
pub fn number(args: &Value, name: &str) -> Option<u64> {
    let v = args.get(name)?;
    v.as_u64().or_else(|| v.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64)).or_else(|| v.as_str()?.trim().parse().ok())
}

pub fn yes(args: &Value, name: &str) -> bool {
    matches!(args.get(name), Some(Value::Bool(true))) || args.get(name).and_then(Value::as_str) == Some("true")
}

fn cut(text: &str, most: usize) -> (&str, bool) {
    match text.char_indices().nth(most) {
        Some((at, _)) => (text.get(..at).unwrap_or(text), true),
        None => (text, false),
    }
}

/// A file's lines from `offset`, numbered.
pub fn shown(text: &str, offset: Option<u64>, limit: Option<u64>) -> String {
    let all = text.lines().count();
    if all == 0 {
        return "[the file is empty]".into();
    }
    let from = offset.unwrap_or(1).max(1) as usize;
    if from > all {
        return format!("[the file has {all} lines: there is no line {from}]");
    }
    let most = limit.map_or(LINES, |n| (n as usize).clamp(1, LINES));
    let (mut out, mut last, mut chars) = (String::new(), from - 1, 0);
    for (n, line) in text.lines().enumerate().skip(from - 1).take(most) {
        let (line, long) = cut(line, LINE_CHARS);
        let line = format!("{}\t{line}{}\n", n + 1, if long { " […the line goes on]" } else { "" });
        chars += line.chars().count();
        if chars > CHARS && last >= from {
            break;
        }
        out.push_str(&line);
        last = n + 1;
    }
    if last < all {
        out.push_str(&format!("[lines {from}–{last} of {all}: offset {} for the next]\n", last + 1));
    }
    out
}

/// A folder's names, a line each, folders with a slash.
pub fn listed(dir: &Path) -> String {
    let mut names: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| format!("{}{}", e.file_name().to_string_lossy(), if e.path().is_dir() { "/" } else { "" })).collect();
    names.sort();
    let more = names.len().saturating_sub(500);
    names.truncate(500);
    match (names.is_empty(), more) {
        (true, _) => "[the folder is empty]".into(),
        (_, 0) => names.join("\n"),
        _ => format!("{}\n[and {more} more]", names.join("\n")),
    }
}

/// The kind of a picture a model can be shown, by its name.
pub fn picture(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    })
}

/// Results within about `most` tokens in all: the long ones cut, each to
/// its part of what there is. Which were.
pub fn fit(results: &mut [super::api::CallResult], most: u64) -> Vec<usize> {
    let mut shortened = Vec::new();
    let size = |r: &super::api::CallResult| super::history::tokens(&r.text);
    if results.iter().map(size).sum::<u64>() <= most {
        return shortened;
    }
    // What the short ones leave is the long ones'.
    let (mut left, mut waiting) = (most, results.len() as u64);
    let mut order: Vec<usize> = (0..results.len()).collect();
    order.sort_by_key(|n| size(&results[*n]));
    for n in order {
        let part = left / waiting.max(1);
        let has = size(&results[n]);
        if has > part {
            shortened.push(n);
            let text = &results[n].text;
            let count = text.chars().count();
            let chars = (count as u64 * part / has.max(1)) as usize;
            let (head, _) = cut(text, chars * 2 / 3);
            let from = text.char_indices().nth(count - chars / 3).map_or("", |(at, _)| text.get(at..).unwrap_or_default());
            results[n].text = format!("{head}\n[… {} characters left out here: this model holds little at once. Ask for less: a part of the file by offset and limit, a narrower command …]\n{from}", count - chars);
        }
        left = left.saturating_sub(has.min(part));
        waiting -= 1;
    }
    shortened
}

/// A command's output, its middle left out when long.
pub fn output(text: &str, whole: Option<&Path>) -> String {
    let count = text.chars().count();
    if count <= OUT_HEAD + OUT_TAIL {
        return text.to_string();
    }
    let (head, _) = cut(text, OUT_HEAD);
    let at = text.char_indices().nth(count - OUT_TAIL).map_or(0, |(at, _)| at);
    let tail = text.get(at..).unwrap_or_default();
    let kept = whole.map(|p| format!("; all of it is in {}", p.display())).unwrap_or_default();
    format!("{head}\n[… {} characters left out here{kept} …]\n{tail}", count - OUT_HEAD - OUT_TAIL)
}

// ------------------------------------------------------------------ edits

#[derive(Debug, PartialEq)]
pub struct Edited {
    pub text: String,
    /// The first line changed, counted from 1.
    pub line: u32,
    pub places: usize,
    /// What was not as the model wrote it.
    pub note: Option<&'static str>,
}

/// `old` in `file` replaced by `new`: as written, else with what models get
/// wrong of it forgiven (line numbers copied along, line ends, quotes and
/// spaces of other kinds, an indentation that differs throughout), and only
/// where that leaves one place it can be.
pub fn edit(file: &str, old: &str, new: &str, all: bool) -> Result<Edited, String> {
    if old == new {
        return Err("old_text and new_text are the same: nothing to change.".into());
    }
    if old.is_empty() {
        return Err("old_text is empty. To make a new file, or write one anew, use write.".into());
    }
    // With both kinds of line ends, each stays as it is.
    let crlf = file.contains("\r\n") && file.matches("\r\n").count() == file.matches('\n').count();
    let plain = if crlf { file.replace("\r\n", "\n") } else { file.to_string() };
    let (old, new) = (old.replace("\r\n", "\n"), new.replace("\r\n", "\n"));
    let done = |text: String, line: usize, places: usize, note| Ok(Edited { text: if crlf { text.replace('\n', "\r\n") } else { text }, line: line as u32 + 1, places, note });
    let places = plain.matches(old.as_str()).count();
    if places > 0 {
        if places > 1 && !all {
            let lines: Vec<String> = plain.match_indices(old.as_str()).take(8).map(|(at, _)| (plain.get(..at).unwrap_or_default().matches('\n').count() + 1).to_string()).collect();
            return Err(format!("old_text is at {places} places (lines {}{}). Give more of what is around the one you mean, or set replace_all.", lines.join(", "), if places > 8 { "…" } else { "" }));
        }
        let line = plain.find(old.as_str()).and_then(|at| plain.get(..at)).unwrap_or_default().matches('\n').count();
        return done(plain.replace(old.as_str(), &new), line, places, None);
    }
    // Copied with the numbers `read` puts before each line.
    let lines: Vec<&str> = plain.split('\n').collect();
    if let Some((from, bare_old)) = unnumbered(&old) {
        let bare_new = unnumbered(&new).map_or_else(|| new.clone(), |(_, t)| t);
        let looked: Vec<&str> = bare_old.strip_suffix('\n').unwrap_or(&bare_old).split('\n').collect();
        // Whole lines, those it numbered where they still are, else the one place they went to.
        let is_at = |at: usize| lines.get(at..at + looked.len()).is_some_and(|w| w.iter().zip(&looked).all(|(a, b)| a.trim_end() == b.trim_end()));
        let mut places: Vec<usize> = (0..lines.len()).filter(|at| is_at(*at)).collect();
        // One counted from 0 is no line of it.
        if let Some(at) = from.checked_sub(1).filter(|at| places.contains(at)) {
            places = vec![at];
        }
        if let [at] = places[..] {
            let mut out: Vec<&str> = lines[..at].to_vec();
            let new = bare_new.strip_suffix('\n').filter(|_| bare_old.ends_with('\n')).unwrap_or(&bare_new);
            if !new.is_empty() || !bare_old.ends_with('\n') {
                out.extend(new.split('\n'));
            }
            out.extend(&lines[at + looked.len()..]);
            return done(out.join("\n"), at, 1, Some("the line numbers in old_text were left out: they are not in the file"));
        }
    }
    let looked: Vec<&str> = old.strip_suffix('\n').unwrap_or(&old).split('\n').collect();
    if looked.iter().any(|l| !l.trim().is_empty()) && looked.len() <= lines.len() {
        let window = |same: &dyn Fn(&[&str]) -> bool| lines.windows(looked.len()).enumerate().filter(|(_, w)| same(w)).map(|(at, _)| at).collect::<Vec<_>>();
        let alike = window(&|w| w.iter().zip(&looked).all(|(a, b)| alike(a) == alike(b)));
        let put = |at: usize, new: &str| {
            let mut out: Vec<&str> = lines[..at].to_vec();
            let new = new.strip_suffix('\n').filter(|_| old.ends_with('\n')).unwrap_or(new);
            if !new.is_empty() || !old.ends_with('\n') {
                out.extend(new.split('\n'));
            }
            out.extend(&lines[at + looked.len()..]);
            out.join("\n")
        };
        if let [at] = alike[..] {
            return done(put(at, &new), at, 1, Some("old_text differed from the file in spaces at line ends or in quotes and dashes: the one place that is the same but for those was changed"));
        }
        let shifted = window(&|w| w.iter().zip(&looked).all(|(a, b)| self::alike(a).trim_start() == self::alike(b).trim_start()));
        if let ([at], true) = (&shifted[..], alike.is_empty()) {
            if let Some(shift) = shift(&lines[*at..at + looked.len()], &looked) {
                if let Some(new) = shift.apply(&new) {
                    return done(put(*at, &new), *at, 1, Some("old_text was indented otherwise than the file: the one place that is the same but for that was changed, new_text indented as the file is"));
                }
            }
        }
        if alike.len() > 1 {
            return Err(format!("old_text is not in the file as written, and is like {} places. Read the file again and give its text exactly, with more of what is around it.", alike.len()));
        }
    }
    Err(format!("old_text is not in the file.{}", nearest(&lines, &looked)))
}

/// A line without what does not matter: the kind of its quotes, dashes and spaces, those at its end.
fn alike(line: &str) -> String {
    line.trim_end()
        .chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
            '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
            '\u{A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => ' ',
            c => c,
        })
        .collect()
}

/// Text as `read` numbers it, without the numbers, and the first of them.
fn unnumbered(text: &str) -> Option<(usize, String)> {
    let mut first = None;
    let mut line = |l: &str| {
        let (n, rest) = l.split_once('\t')?;
        let n = n.trim().parse::<usize>().ok()?;
        first.get_or_insert(n);
        Some(rest.to_string())
    };
    let ends = text.ends_with('\n');
    let lines: Vec<String> = text.strip_suffix('\n').unwrap_or(text).split('\n').map(&mut line).collect::<Option<_>>()?;
    let text = lines.join("\n") + if ends { "\n" } else { "" };
    Some((first?, text))
}

enum Shift<'a> {
    Add(&'a str),
    Drop(&'a str),
}

fn indent(line: &str) -> &str {
    line.get(..line.len() - line.trim_start().len()).unwrap_or_default()
}

/// The one indentation the file has more, or less, on every line.
fn shift<'a>(file: &[&'a str], old: &[&'a str]) -> Option<Shift<'a>> {
    let pairs: Vec<(&str, &str)> = file.iter().zip(old).filter(|(a, _)| !a.trim().is_empty()).map(|(a, b)| (indent(a), indent(b))).collect();
    let (first, was) = pairs.first()?;
    if let Some(more) = first.strip_suffix(was) {
        return pairs.iter().all(|(a, b)| a.strip_prefix(more) == Some(b)).then_some(Shift::Add(more));
    }
    let less = was.strip_suffix(first)?;
    pairs.iter().all(|(a, b)| b.strip_prefix(less) == Some(a)).then_some(Shift::Drop(less))
}

impl Shift<'_> {
    /// None: a line of the new text is not indented enough to be moved.
    fn apply(&self, new: &str) -> Option<String> {
        let line = |l: &str| match self {
            _ if l.trim().is_empty() => Some(l.to_string()),
            Shift::Add(more) => Some(format!("{more}{l}")),
            Shift::Drop(less) => l.strip_prefix(less).map(str::to_string),
        };
        Some(new.split('\n').map(line).collect::<Option<Vec<_>>>()?.join("\n"))
    }
}

/// The lines most like what was looked for, as they are.
fn nearest(lines: &[&str], looked: &[&str]) -> String {
    let mut at_line: HashMap<String, Vec<usize>> = HashMap::new();
    for (n, line) in lines.iter().enumerate().filter(|(_, l)| l.trim().chars().count() > 2) {
        at_line.entry(alike(line).trim().to_string()).or_default().push(n);
    }
    let mut starts: HashMap<usize, usize> = HashMap::new();
    for (n, line) in looked.iter().enumerate().take(200) {
        // A line that is everywhere says nothing of where.
        for at in at_line.get(alike(line).trim()).into_iter().filter(|p| p.len() <= 20).flatten() {
            *starts.entry(at.saturating_sub(n)).or_default() += 1;
        }
    }
    let Some((start, _)) = starts.into_iter().max_by_key(|(at, count)| (*count, std::cmp::Reverse(*at))) else {
        return " None of its lines are: read the file again before you edit it.".into();
    };
    let to = (start + looked.len().min(25) + 2).min(lines.len());
    let near: String = lines[start..to].iter().enumerate().map(|(n, l)| format!("{}\t{}\n", start + n + 1, cut(l, 300).0)).collect();
    format!(" The nearest to it, as the file is now:\n{near}")
}

/// What an edit changed, with a little around it: before, after, and the
/// first line of it.
pub fn changed(before: &str, after: &str) -> (String, String, u32) {
    const AROUND: usize = 3;
    let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let most = a.len().min(b.len()) - head;
    let tail = a.iter().rev().zip(b.iter().rev()).take(most).take_while(|(x, y)| x == y).count();
    let from = head.saturating_sub(AROUND);
    let part = |l: &[&str]| l[from..(l.len() - tail + AROUND.min(tail))].join("\n") + "\n";
    (part(&a), part(&b), head as u32 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "fn main() {\n    let a = \"1\";\n    if a {\n        go();\n    }\n}\n";

    #[test]
    fn an_edit_is_made_where_it_is_exactly() {
        let e = edit(FILE, "go();", "stop();", false).unwrap();
        assert_eq!((e.text.contains("        stop();\n"), e.line, e.note), (true, 4, None));
        let numbered = "ab\nxab\nab\n";
        let e = edit(numbered, "3\tab", "3\tnew", false).unwrap();
        assert_eq!((e.text.as_str(), e.line), ("ab\nxab\nnew\n", 3), "where it is numbered");
        assert_eq!(edit("alpha\nb\n", "0\talpha", "0\tnew", false).unwrap().text, "new\nb\n");
        assert_eq!(edit(numbered, "9\txab\n", "9\tnew\n", false).unwrap().text, "ab\nnew\nab\n", "or the one place it went to");
        assert!(edit(numbered, "9\tab", "9\tnew", false).is_err() && edit("xab\n", "1\tab", "1\tnew", false).is_err(), "whole lines alone");
        let twice = "a\nb\na\n";
        assert!(edit(twice, "a", "c", false).unwrap_err().contains("2 places (lines 1, 3)"));
        assert_eq!(edit(twice, "a", "c", true).unwrap().text, "c\nb\nc\n");
        assert!(edit(FILE, "x", "x", false).is_err() && edit(FILE, "", "x", false).is_err());
    }

    #[test]
    fn what_models_get_wrong_is_forgiven_where_one_place_is_left() {
        // Typographic quotes and a space at a line's end.
        let e = edit(FILE, "    let a = \u{201C}1\u{201D};  \n    if a {", "    let b = 2;\n    if b {", false).unwrap();
        assert!(e.text.contains("    let b = 2;\n    if b {\n        go();") && e.note.is_some(), "{}", e.text);
        // An indentation left out, throughout.
        let e = edit(FILE, "if a {\n    go();\n}", "if a {\n    go();\n    more();\n}", false).unwrap();
        assert_eq!(e.text, "fn main() {\n    let a = \"1\";\n    if a {\n        go();\n        more();\n    }\n}\n");
        // The numbers of `read`.
        let e = edit(FILE, "4\t        go();\n", "4\t        wait();\n", false).unwrap();
        assert!(e.text.contains("        wait();\n    }"));
        // Line ends of Windows stay.
        let e = edit("a\r\nb\nc\n", "b", "x", false).unwrap();
        assert_eq!(e.text, "a\r\nx\nc\n", "both kinds of line ends stay");
        let e = edit("a\r\nb\r\nc\r\n", "a\nb", "a\nx", false).unwrap();
        assert_eq!(e.text, "a\r\nx\r\nc\r\n");
        // Whole lines taken out leave none behind.
        let e = edit("a \nb\nc\n", "a\nb\n", "", false).unwrap();
        assert_eq!(e.text, "c\n");
    }

    #[test]
    fn one_not_found_is_told_what_is_near() {
        let said = edit(FILE, "    if a {\n        gone();\n    }", "", false).unwrap_err();
        assert!(said.contains("3\t    if a {") && said.contains("4\t        go();"), "{said}");
        assert!(edit(FILE, "nothing like it", "x", false).unwrap_err().contains("None of its lines"));
        // Two places alike: neither is guessed.
        assert!(edit("a \nx\na  \n", "a\n", "b\n", false).is_err());
    }

    #[test]
    fn a_file_is_shown_in_parts_in_any_script() {
        let text = "один\n二\nthree\n";
        assert_eq!(shown(text, None, None), "1\tодин\n2\t二\n3\tthree\n");
        assert_eq!(shown(text, Some(2), Some(1)), "2\t二\n[lines 2–2 of 3: offset 3 for the next]\n");
        assert!(shown(text, Some(9), None).contains("no line 9") && shown("", None, None).contains("empty"));
        let long = "ж".repeat(LINE_CHARS + 5);
        assert!(shown(&long, None, None).contains("goes on"));
        let out = output(&"щ".repeat(OUT_HEAD + OUT_TAIL + 7), None);
        assert!(out.contains("7 characters left out"));
    }

    #[test]
    fn a_change_is_shown_with_a_little_around_it() {
        let before: String = (1..=20).map(|n| format!("{n}\n")).collect();
        let (a, b, line) = changed(&before, &before.replace("10\n", "ten\n11a\n"));
        assert_eq!((a.as_str(), b.as_str(), line), ("7\n8\n9\n10\n11\n12\n13\n", "7\n8\n9\nten\n11a\n11\n12\n13\n", 10));
        let (a, b, line) = changed("", "x\n");
        assert_eq!((a.as_str(), b.as_str(), line), ("\n", "x\n", 1));
        assert_eq!(changed("a\na\n", "a\n").2, 2);
    }
}
