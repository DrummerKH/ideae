//! Where a file's declarations stand among their kin, for the marks on the
//! gutter: what a type extends or implements and what extends or implements
//! it; a method's like-named ones in those. A type's implementations come
//! from its language server (one question a type), else from a text search;
//! its parents from the names its head gives (after `extends`, `implements`
//! or `:`, in Python's parentheses), found where the server says they are
//! declared, else by name, in files of the same language.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::SharedString;

use crate::finder::{Hit, OutlineItem};
use crate::lsp;

/// The places a declaration's mark leads to: above it, what it extends,
/// overrides or implements; below it, what does so to it.
#[derive(Clone, Default)]
pub(super) struct Kin {
    pub name: String,
    /// A type's, not a member's: it is extended, where a method is overridden.
    pub of_type: bool,
    pub up: Vec<Hit>,
    pub down: Vec<Hit>,
    /// What it has above is abstract only (an interface, a trait, an abstract member): it implements, not overrides.
    pub implements: bool,
    /// It is abstract itself (an interface, a trait, an abstract or interface member, not an abstract class): what is
    /// below implements it.
    pub implemented: bool,
}

/// What a read of a file's kin gives: the shape of its declarations (their kinds, names, heads and members, not
/// where they are), and their kin unless that shape is the one already read.
pub(super) struct Found {
    pub shape: u64,
    pub kin: Option<HashMap<u32, Kin>>,
}

/// A type whose members are abstract: what implements it, not what overrides it.
fn is_abstract_type(kind: &str) -> bool {
    matches!(kind, "interface" | "trait" | "protocol")
}

/// A type something extends or implements: not a struct, an enum or a record, whose implementations (Rust's
/// `impl` blocks) are no kin.
fn is_extended(kind: &str) -> bool {
    matches!(kind, "class" | "interface" | "trait" | "protocol")
}

/// Whether the declaration at `line` says it is abstract: `abstract` on its line, or Python's `@abstractmethod`
/// above it.
fn abstract_at(lines: &[impl AsRef<str>], line: u32) -> bool {
    let says = |line: usize, word: &str| lines.get(line).is_some_and(|l| l.as_ref().split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == word));
    let line = line as usize;
    says(line, "abstract") || line.checked_sub(1).is_some_and(|above| says(above, "abstractmethod"))
}

/// The gutter's icons of a declaration's kin, for a dark theme and a light one: a ring (`o`), or an I (`i`) where
/// either way is about implementing, with an arrow up (red), down or both; the arrow down is dark in a light theme.
pub(super) fn icons(kin: &Kin) -> (SharedString, SharedString) {
    let (up, down) = (!kin.up.is_empty(), !kin.down.is_empty());
    let ring = if up && kin.implements || down && kin.implemented { "i" } else { "o" };
    let way = match (up, down) {
        (true, true) => "both",
        (true, false) => "up",
        _ => "down",
    };
    let dark: SharedString = format!("side-icons/hierarchy-{ring}-{way}.svg").into();
    let light = if down { format!("side-icons/hierarchy-{ring}-{way}-light.svg").into() } else { dark.clone() };
    (dark, light)
}

/// The types an implementation is looked for, and whose methods are matched.
fn is_type(kind: &str) -> bool {
    matches!(kind, "class" | "interface" | "trait" | "enum" | "struct" | "record" | "object" | "protocol")
}

/// What a type's members are found in where another file has it: a Rust
/// `impl` holds a trait's implementations.
fn holds_members(kind: &str) -> bool {
    is_type(kind) || kind == "impl"
}

/// The outline's kinds of members (its `_` read as a space).
fn is_member(kind: &str) -> bool {
    matches!(kind, "method" | "function" | "function signature" | "constructor")
}

/// The files of the language a file is in, as `rg -g` globs: those a
/// type's kin are in (Java and Kotlin share theirs; TypeScript and
/// JavaScript too).
fn language_globs(path: &Path) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    let family: &[&str] = match ext {
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"],
        "java" | "kt" | "kts" | "scala" | "groovy" => &["java", "kt", "kts", "scala", "groovy"],
        "py" | "pyi" => &["py", "pyi"],
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx" | "m" | "mm" => &["c", "cc", "cpp", "cxx", "h", "hh", "hpp", "hxx", "m", "mm"],
        other => return format!("*.{other}"),
    };
    family.iter().map(|ext| format!("*.{ext}")).collect::<Vec<_>>().join(",")
}

/// The most implementations whose methods are read: a type many implement is
/// marked whole, its methods by the first of them.
const IMPLEMENTORS_READ: usize = 60;
/// The most places below a type that are read at all: a base of thousands is
/// listed by the first of them.
const BELOW_MOST: usize = 200;
/// Lines of a type's declaration looked through for its name and parents.
const HEAD_LINES: usize = 12;

/// Another file as read for its types: its lines and its outline.
struct Outlined {
    lines: Vec<String>,
    items: Vec<OutlineItem>,
}

/// A type where a place found it: the line to show (the place's, inside the
/// type, else the type's), the type's own line, its members by name with
/// whether each is abstract, and whether the type is an interface's kind.
struct TypeThere {
    line: u32,
    type_line: u32,
    members: Vec<(String, u32, bool)>,
    abstract_type: bool,
}

/// Off the UI thread: each declaration of `text` (the file at `path`) with
/// kin, by its 0-based line; none read when the declarations' shape is
/// `known` (what is read was read for it already); given up when `stop` is
/// set, a newer read having taken its place.
pub(super) fn find(root: &Path, path: &Path, text: &str, client: Option<&lsp::LspClient>, files: &[String], stop: &AtomicBool, known: Option<u64>) -> Found {
    let items = super::outline::outline(path, text);
    let lines: Vec<&str> = text.lines().collect();
    let python = path.extension().is_some_and(|e| e == "py" || e == "pyi");
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    // An enum's `:` is its values' type in these languages, not a parent.
    let enum_colon_is_type = matches!(ext, "php" | "cs" | "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx");
    let heads: Vec<(usize, Option<(u32, u32)>, Vec<(String, u32, u32)>)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| is_type(&item.kind))
        .map(|(ix, ty)| {
            let at = name_at(&lines, ty);
            let colon = ty.kind != "enum" || !enum_colon_is_type;
            let parents = at.map_or_else(Vec::new, |(line, col)| parent_names(&lines, (line, col + ty.name.chars().count() as u32), ty.end, python, colon));
            (ix, at, parents)
        })
        .collect();
    let shape = {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for (ix, _, parents) in &heads {
            let ty = &items[*ix];
            (&ty.kind, &ty.name).hash(&mut hasher);
            parents.iter().map(|(name, _, _)| name).for_each(|name| name.hash(&mut hasher));
            members_of(&items, *ix, python).iter().for_each(|m| (&m.kind, &m.name, abstract_at(&lines, m.line)).hash(&mut hasher));
        }
        hasher.finish()
    };
    if known == Some(shape) {
        return Found { shape, kin: None };
    }
    let uri = lsp::path_to_uri(path);
    let asks = |provider: &str| client.filter(|c| c.supports(provider));
    let globs = language_globs(path);
    let language = crate::search::mask(root, &globs);
    let of_language: Vec<&str> = {
        let exts: Vec<&str> = globs.split(',').filter_map(|g| g.strip_prefix("*.")).collect();
        files.iter().map(String::as_str).filter(|f| Path::new(f).extension().and_then(|e| e.to_str()).is_some_and(|e| exts.contains(&e))).collect()
    };
    let mut read: HashMap<PathBuf, Option<Outlined>> = HashMap::new();
    let mut found: HashMap<u32, Kin> = HashMap::new();
    for (ix, at_name, parents) in heads {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let ty = &items[ix];
        let Some((name_line, name_col)) = at_name else { continue };
        let at_name = lsp_types::Position { line: name_line, character: name_col };
        // Below: what extends or implements it; the server's answer, else (none, or an error) a search.
        let below: Vec<(PathBuf, u32)> = match is_extended(&ty.kind) {
            false => Vec::new(),
            true => match asks("implementationProvider").and_then(|client| client.implementation(&uri, at_name).ok()) {
                Some(places) => places.into_iter().filter_map(|l| Some((lsp::uri_to_path(l.uri.as_str())?, l.range.start.line))).collect(),
                None => implementing_by_search(root, &ty.name, language.clone(), stop),
            },
        };
        // Above: the names its head gives, where they are declared; by name, a file of that name (its type of that
        // name, else its first) or a declaration found.
        let mut above: Vec<(PathBuf, u32, Option<&str>)> = Vec::new();
        for (parent, line, col) in &parents {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            match asks("definitionProvider").and_then(|c| c.definition(&uri, lsp_types::Position { line: *line, character: *col }).ok()) {
                Some(places) => above.extend(places.into_iter().filter_map(|l| Some((lsp::uri_to_path(l.target_uri.as_str())?, l.target_selection_range.start.line, None)))),
                None => above.extend(declared(root, path, &of_language, short(parent), language.clone(), stop).into_iter().map(|(at, line)| (at, line, Some(short(parent))))),
            }
        }
        let hit = |read: &mut HashMap<PathBuf, Option<Outlined>>, at: &Path, line: u32| -> Option<Hit> {
            let file = read.entry(at.to_path_buf()).or_insert_with(|| read_file(at)).as_ref()?;
            let (text, _) = super::places::place_in_line(file.lines.get(line as usize)?, 0..0);
            Some(Hit { path: at.strip_prefix(root).unwrap_or(at).display().to_string(), line: line + 1, col: 0, text, ranges: Vec::new() })
        };
        let type_there = |read: &mut HashMap<PathBuf, Option<Outlined>>, at: &Path, line: u32, by_name: Option<&str>| -> Option<TypeThere> {
            let file = read.entry(at.to_path_buf()).or_insert_with(|| read_file(at)).as_ref()?;
            let ix = type_around(&file.items, line, by_name)?;
            let python = at.extension().is_some_and(|e| e == "py" || e == "pyi");
            let ty = &file.items[ix];
            Some(TypeThere {
                line: if ty.line <= line { line } else { ty.line },
                type_line: ty.line,
                members: members_of(&file.items, ix, python).into_iter().map(|m| (m.name.clone(), m.line, abstract_at(&file.lines, m.line))).collect(),
                abstract_type: is_abstract_type(&ty.kind),
            })
        };
        // An interface is implemented; an abstract class, as any other, is extended. A member is implemented when it is
        // an interface's or says it is abstract.
        let mut kin = Kin { name: ty.name.clone(), of_type: true, implemented: is_abstract_type(&ty.kind), ..Kin::default() };
        // Each type once, by its own line, however many of its lines were given (a class and its constructor), and
        // never this one (a server listing it, a parent of its name found to be it).
        let mut seen: HashSet<(PathBuf, u32)> = HashSet::from([(path.to_path_buf(), ty.line)]);
        let mut down_members: HashMap<String, Vec<Hit>> = HashMap::new();
        for (at, line) in below.iter().take(BELOW_MOST) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Some(there) = type_there(&mut read, at, *line, None) else { continue };
            if !seen.insert((at.clone(), there.type_line)) {
                continue;
            }
            let Some(found) = hit(&mut read, at, there.line) else { continue };
            kin.down.push(found);
            if kin.down.len() <= IMPLEMENTORS_READ {
                for (name, member_line, _) in there.members {
                    if let Some(found) = hit(&mut read, at, member_line) {
                        down_members.entry(name).or_default().push(found);
                    }
                }
            }
        }
        // Each place above with whether it is abstract: an interface's, or a member that says so.
        let mut up_members: HashMap<String, Vec<(Hit, bool)>> = HashMap::new();
        let mut up_abstract = Vec::new();
        for (at, line, by_name) in &above {
            let Some(there) = type_there(&mut read, at, *line, *by_name) else { continue };
            if !seen.insert((at.clone(), there.type_line)) {
                continue;
            }
            let Some(found) = hit(&mut read, at, there.line) else { continue };
            kin.up.push(found);
            up_abstract.push(there.abstract_type);
            for (name, member_line, abstract_member) in there.members {
                if let Some(found) = hit(&mut read, at, member_line) {
                    up_members.entry(name).or_default().push((found, there.abstract_type || abstract_member));
                }
            }
        }
        kin.implements = !up_abstract.is_empty() && up_abstract.iter().all(|a| *a);
        for member in members_of(&items, ix, python) {
            let above = up_members.get(&member.name).cloned().unwrap_or_default();
            let implements = !above.is_empty() && above.iter().all(|(_, a)| *a);
            let up: Vec<Hit> = above.into_iter().map(|(hit, _)| hit).collect();
            let down = down_members.get(&member.name).cloned().unwrap_or_default();
            if !up.is_empty() || !down.is_empty() {
                let implemented = is_abstract_type(&ty.kind) || abstract_at(&lines, member.line);
                found.insert(member.line, Kin { name: member.name.clone(), of_type: false, up, down, implements, implemented });
            }
        }
        if !kin.up.is_empty() || !kin.down.is_empty() {
            found.insert(ty.line, kin);
        }
    }
    Found { shape, kin: Some(found) }
}

/// A type's own methods: one level in, within its lines, none private (a
/// private one is neither overridden nor overrides; in Python only a
/// mangled `__name`, its `__str__` and `_hook` being what is overridden
/// most) nor a constructor, which is each type's own though its name is the
/// same.
fn members_of(items: &[OutlineItem], ty: usize, python: bool) -> Vec<&OutlineItem> {
    let (depth, line, end) = (items[ty].depth, items[ty].line, items[ty].end);
    let private = |item: &OutlineItem| match python {
        true => item.name.starts_with("__") && !item.name.ends_with("__"),
        false => item.private,
    };
    let constructor = |item: &OutlineItem| item.kind == "constructor" || matches!(item.name.as_str(), "__construct" | "constructor" | "__init__");
    items[ty + 1..]
        .iter()
        .take_while(|item| item.line <= end)
        .filter(|item| item.depth == depth + 1 && item.line > line && is_member(&item.kind) && !private(item) && !constructor(item))
        .collect()
}

/// The innermost type whose lines hold `line`, where a server's location of
/// a type's name falls. A file found by its name (`by_name`, the type's) is
/// found at its start: its type of that name is meant, else its first.
fn type_around(items: &[OutlineItem], line: u32, by_name: Option<&str>) -> Option<usize> {
    let types = || items.iter().enumerate().filter(|(_, item)| holds_members(&item.kind));
    let whole_file = by_name.filter(|_| line == 0).map(|name| types().find(|(_, item)| item.name == name).or_else(|| types().next()));
    match whole_file {
        Some(found) => found,
        None => types().filter(|(_, item)| item.line <= line && line <= item.end).max_by_key(|(_, item)| item.line),
    }
    .map(|(ix, _)| ix)
}

/// Where a type's name is, 0-based line and column in characters: the first
/// line of its head that has it as a word.
fn name_at(lines: &[&str], ty: &OutlineItem) -> Option<(u32, u32)> {
    (ty.line..=ty.end.min(ty.line + HEAD_LINES as u32)).find_map(|line| {
        let text = lines.get(line as usize)?;
        column_of_word(text, &ty.name).map(|col| (line, col))
    })
}

/// The column in characters of `word` as a whole word in `text` (a PHP
/// namespace's `\` being a part of a word).
pub(super) fn column_of_word(text: &str, word: &str) -> Option<u32> {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '\\');
    text.match_indices(word)
        .find(|(at, _)| !part(text.get(..*at).and_then(|t| t.chars().next_back())) && !part(text.get(at + word.len()..).and_then(|t| t.chars().next())))
        .map(|(at, _)| text.get(..at).map_or(0, |t| t.chars().count() as u32))
}

/// The names a type's head gives as its parents, from just after its name
/// (`from`, 0-based line and column) to its body or its `end` line: after
/// `extends`, `implements` or, with `colon`, a `:` (Kotlin, Swift, C#, C++,
/// a Rust trait's `+`), or in the parentheses after it (`python`); not
/// inside generics' `<>` nor a constructor's `()`. An access word (C++'s
/// `public`) is passed by; a one-letter name is a generic's; `::` is a part
/// of a name. Each with the line and column of its last part, where a server
/// is asked of it.
pub(super) fn parent_names(lines: &[&str], from: (u32, u32), end: u32, python: bool, colon: bool) -> Vec<(String, u32, u32)> {
    // The head's characters, each with where it is.
    let mut head: Vec<(char, u32, u32)> = Vec::new();
    for line in from.0..=end.min(from.0 + HEAD_LINES as u32) {
        let Some(text) = lines.get(line as usize) else { break };
        let skip = if line == from.0 { from.1 as usize } else { 0 };
        head.extend(text.chars().enumerate().skip(skip).map(|(col, c)| (c, line, col as u32)));
        head.push(('\n', line, text.chars().count() as u32));
    }
    let is_name = |at: usize| {
        let c = head[at].0;
        c.is_alphanumeric() || c == '_' || c == '\\' || c == '.' || (c == ':' && (head.get(at + 1).is_some_and(|n| n.0 == ':') || at > 0 && head[at - 1].0 == ':'))
    };
    let mut names = Vec::new();
    let (mut depth, mut listing, mut item_start) = (0i32, false, false);
    let mut at = 0;
    while at < head.len() {
        let c = head[at].0;
        if is_name(at) && !c.is_ascii_digit() && c != ':' {
            let start = at;
            while at < head.len() && is_name(at) {
                at += 1;
            }
            let word: String = head[start..at].iter().map(|(c, _, _)| *c).collect();
            let inside = if python { depth == 1 } else { depth == 0 };
            match word.as_str() {
                "extends" | "implements" if !python && depth == 0 => (listing, item_start) = (true, true),
                "where" if depth == 0 => break,
                "public" | "protected" | "private" | "virtual" if !python && depth == 0 => {}
                _ if inside && listing && item_start => {
                    let followed_by_eq = head[at..].iter().find(|(c, _, _)| !c.is_whitespace()).is_some_and(|(c, _, _)| *c == '=');
                    if !followed_by_eq && word.chars().count() > 1 && !short(&word).is_empty() {
                        let (_, line, col) = head[at - short(&word).chars().count()];
                        names.push((word.clone(), line, col));
                    }
                    item_start = false;
                }
                _ => {}
            }
            continue;
        }
        let after_arrow = at > 0 && matches!(head[at - 1].0, '-' | '=');
        match c {
            '{' | ';' if depth == 0 => break,
            ':' if python && depth == 0 => break,
            ':' if colon && !python && depth == 0 => (listing, item_start) = (true, true),
            '+' if !python && depth == 0 => item_start = listing,
            '(' if python && depth == 0 => {
                depth = 1;
                (listing, item_start) = (true, true);
            }
            '(' | '<' | '[' => depth += 1,
            // A function type's `->` or `=>` closes nothing.
            '>' if after_arrow => {}
            ')' | '>' | ']' => {
                depth -= 1;
                if python && depth == 0 {
                    break;
                }
            }
            ',' if (python && depth == 1) || (!python && depth == 0) => item_start = listing,
            _ => {}
        }
        at += 1;
    }
    names
}

/// A qualified name's own part: `App\Base` is `Base`, `a.b.C` is `C`,
/// `std::fmt::Debug` is `Debug`.
fn short(name: &str) -> &str {
    name.rsplit(['\\', '.', ':']).next().unwrap_or(name)
}

/// A name that is a plain word: one a pattern reads as itself.
fn is_word(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Without a language server: the declarations that extend or implement
/// `name`, by a text search of the project's files of `language`.
fn implementing_by_search(root: &Path, name: &str, language: Option<ignore::overrides::Override>, stop: &AtomicBool) -> Vec<(PathBuf, u32)> {
    if !is_word(name) {
        return Vec::new();
    }
    let Some(matcher) = crate::search::regexes(&super::places::implementing_declarations(name)) else { return Vec::new() };
    crate::search::search_in(root, &matcher, language, 20, super::places::PLACE_CHARS, BELOW_MOST, stop)
        .into_iter()
        .map(|m| (root.join(&m.path), (m.line as u32).saturating_sub(1)))
        .collect()
}

/// Without a language server: where type `name` is declared, among the
/// project's files of its language (`files`, `language`) other than `own`
/// (a parent of its own type's name is another's): a file of that name,
/// else a declaration found.
fn declared(root: &Path, own: &Path, files: &[&str], name: &str, language: Option<ignore::overrides::Override>, stop: &AtomicBool) -> Vec<(PathBuf, u32)> {
    if !is_word(name) {
        return Vec::new();
    }
    let stem = |f: &str| Path::new(f).file_stem().is_some_and(|s| s == name);
    if let Some(file) = files.iter().map(|f| root.join(f)).find(|f| f != own && stem(&f.to_string_lossy())) {
        return vec![(file, 0)];
    }
    let Some(matcher) = crate::search::regexes(&super::places::type_declarations(name)) else { return Vec::new() };
    crate::search::search_in(root, &matcher, language, 1, super::places::PLACE_CHARS, 2, stop)
        .into_iter()
        .map(|m| (root.join(&m.path), (m.line as u32).saturating_sub(1)))
        .filter(|(at, _)| at != own)
        .take(1)
        .collect()
}

fn read_file(path: &Path) -> Option<Outlined> {
    let text = crate::hostfs::read_to_string(path).ok()?;
    let items = super::outline::outline(path, &text);
    Some(Outlined { lines: text.lines().map(str::to_string).collect(), items })
}

#[cfg(test)]
mod tests;
