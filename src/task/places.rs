//! Places in the project's text: a symbol found, declarations by kind, a search's places as rows, usages at a
//! declaration, definitions found by search where no language server knows them.

use super::*;

/// Declarations by a part of their name: from the task's language servers,
/// which know the project; from the grammars' reading of its files where
/// no server answers.
pub(super) fn symbol_source(root: PathBuf, clients: Vec<Arc<lsp::LspClient>>, files: Arc<Vec<String>>) -> crate::finder::SymbolSource {
    use crate::finder::{DETAIL, Hit};
    const LIMIT: usize = 200;
    let declared: Arc<std::sync::OnceLock<Vec<Hit>>> = Arc::default();
    Arc::new(move |query: &str| {
        let mut hits = Vec::new();
        for client in &clients {
            for symbol in client.workspace_symbols(query).unwrap_or_default().into_iter().filter(|s| !client.foreign_to_root(&root, &s.path)) {
                let kind = lsp::symbol_kind(symbol.kind);
                let detail = if symbol.container.is_empty() { kind.to_string() } else { format!("{kind} in {}", symbol.container) };
                hits.push(Hit {
                    path: symbol.path.strip_prefix(&root).unwrap_or(&symbol.path).to_string_lossy().into_owned(),
                    line: symbol.line + 1,
                    col: symbol.col,
                    text: format!("{}{DETAIL}{}", symbol.name, detail.trim()),
                    ranges: Vec::new(),
                });
            }
        }
        // The project's own before what its libraries declare.
        hits.sort_by_key(|hit| std::path::Path::new(&hit.path).is_absolute());
        if hits.is_empty() {
            let all = declared.get_or_init(|| {
                let mut all = Vec::new();
                for file in files.iter().take(5000) {
                    let path = root.join(file);
                    if std::fs::metadata(&path).map_or(true, |m| m.len() > 300_000) {
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(&path) else { continue };
                    all.extend(outline(&path, &text).into_iter().filter(|item| super::outline::is_declaration(&item.kind)).map(|item| {
                        Hit { path: file.clone(), line: item.line + 1, col: 0, text: format!("{}{DETAIL}{}", item.name, item.kind), ranges: Vec::new() }
                    }));
                }
                all
            });
            hits = crate::finder::match_symbols(all, query, LIMIT);
        }
        hits.truncate(LIMIT);
        hits
    })
}

/// Where `symbol` is declared: a project file of that name; a class's file
/// (then `Class.member` by its outline); a class declaration; a function or
/// variable declaration. 0-based lines, with the line's code for display.
pub fn find_symbol(root: &std::path::Path, files: &[String], symbol: &str) -> Vec<(PathBuf, u32, String)> {
    let file_name_of = |f: &str| f.rsplit('/').next().unwrap_or(f).to_string();
    if let Some(file) = files.iter().find(|f| file_name_of(f) == symbol) {
        return vec![(root.join(file), 0, String::new())];
    }
    let rg = |patterns: &[String], max: u64| -> Vec<(PathBuf, u32, String)> {
        let Some(matcher) = crate::search::regexes(patterns) else { return Vec::new() };
        crate::search::search(root, &matcher, max, 200, 50)
            .into_iter()
            .map(|m| (root.join(m.path), m.line.saturating_sub(1) as u32, m.text))
            .collect()
    };
    let lowercase = symbol.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_');
    if lowercase && !symbol.contains('.') {
        return rg(&function_declarations(symbol), 5);
    }
    let (class, member) = symbol.split_once('.').map_or((symbol, None), |(c, m)| (c, Some(m)));
    let found = files
        .iter()
        .find(|f| file_name_of(f).split('.').next() == Some(class) && f.contains('.'))
        .map(|f| (root.join(f), 0u32, String::new()))
        .or_else(|| rg(&type_declarations(class), 1).into_iter().next());
    let Some((path, mut line, code)) = found else { return Vec::new() };
    if let Some(member) = member {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Some(item) = outline(&path, &text).into_iter().find(|i| i.name == member) {
                line = item.line;
            }
        }
    }
    vec![(path, line, code)]
}

/// Lines that declare a function or variable `name`, for ripgrep.
pub(super) fn function_declarations(name: &str) -> Vec<String> {
    vec![
        format!(r"\b(fun|func|function|def|fn|val|var|const|let)\s+([A-Za-z_][\w.]*\.)?{name}\b"),
        // Go methods: func (r *T) name(
        format!(r"\bfunc\s*\([^)]*\)\s*{name}\b"),
        // Java/C-style: a type then the name then "(" at the start of a line.
        format!(r"^\s*(public|private|protected|static|final|override|suspend|internal|\s)*[\w<>\[\],.? ]+\s+{name}\s*\("),
    ]
}

/// Lines that declare a type `name`, for ripgrep.
pub(super) fn type_declarations(name: &str) -> Vec<String> {
    vec![format!(r"\b(class|object|interface|struct|enum|trait|type)\s+{name}\b")]
}

/// Lines that implement or extend a type `name`, for ripgrep.
pub(super) fn implementing_declarations(name: &str) -> Vec<String> {
    vec![
        // Rust: impl<T> Name<T> for Type
        format!(r"\bimpl\b[^{{;]*\b{name}\b[^{{;]*\bfor\b"),
        // Java, TypeScript, PHP: class A extends B implements Name
        format!(r"\b(implements|extends)\b[^{{]*\b{name}\b"),
        // Kotlin, Swift, C#, C++: class A : Name, after a name or a constructor.
        format!(r"\b(class|object|struct|enum|interface|record)\s+\w+\s*(<[^>]*>)?\s*:[^{{=]*\b{name}\b"),
        format!(r"\b(class|object)\s+\w+.*\)\s*:[^{{=(]*\b{name}\b"),
        // Python: class A(Name)
        format!(r"^\s*class\s+\w+\s*\([^)]*\b{name}\b"),
        // Go: a struct does not name its interface, so nothing to find there.
    ]
}

/// What Ctrl+Alt+B or Ctrl+B on a declaration asks for.
pub(super) struct PlacesQuery {
    pub(super) path: PathBuf,
    pub(super) pos: Position,
    pub(super) word: String,
    pub(super) implementations: bool,
}

/// The answer, each list sorted by file and line.
#[derive(Default)]
pub(super) struct Places {
    pub(super) implementations: Vec<crate::finder::Hit>,
    pub(super) usages: Vec<crate::finder::Hit>,
    pub(super) implementations_by_search: bool,
    pub(super) usages_by_search: bool,
    /// Those of each list in tests, taken out of it ([`Places::split_tests`]).
    pub(super) implementations_in_tests: Vec<crate::finder::Hit>,
    pub(super) usages_in_tests: Vec<crate::finder::Hit>,
}

impl Places {
    /// The places in tests out of each list, into a list of their own.
    pub(super) fn split_tests(&mut self, tests: &crate::file_kinds::FileKinds) {
        for (list, in_tests) in [(&mut self.implementations, &mut self.implementations_in_tests), (&mut self.usages, &mut self.usages_in_tests)] {
            let (test, code) = std::mem::take(list).into_iter().partition(|h| tests.is_test(&h.path));
            (*list, *in_tests) = (code, test);
        }
    }
}

/// Off the UI thread: the language server where it answers, text search
/// where it cannot (none, not started, no such request, an error). `buffer`
/// is the open file's text, which may differ from the disk.
pub(super) fn find_places(
    root: &std::path::Path,
    files: &[String],
    query: &PlacesQuery,
    buffer: &str,
    client: Option<&lsp::LspClient>,
) -> Places {
    let uri = lsp::path_to_uri(&query.path);
    let ask = |provider: &str, request: &dyn Fn() -> anyhow::Result<Vec<lsp_types::Location>>| {
        let client = client?;
        if !client.supports(provider) {
            return None;
        }
        request().inspect_err(|e| eprintln!("{provider}: {e:#}")).ok()
    };
    let (implementations, usages) = std::thread::scope(|s| {
        let implementations = s.spawn(|| {
            if !query.implementations {
                return Some(Vec::new());
            }
            ask("implementationProvider", &|| client.unwrap().implementation(&uri, query.pos))
        });
        let usages = ask("referencesProvider", &|| client.unwrap().references(&uri, query.pos));
        (implementations.join().unwrap_or(None), usages)
    });

    let mut places = Places::default();
    let mut texts = TextCache::new(&query.path, buffer);
    let mut search = None;
    let mut by_search = || search.get_or_insert_with(|| search_places(root, files, &query.word, query.implementations)).clone();
    match implementations {
        Some(found) => places.implementations = found.iter().filter_map(|l| texts.hit(root, l)).collect(),
        None => {
            places.implementations = by_search().0;
            places.implementations_by_search = true;
        }
    }
    match usages {
        Some(found) => places.usages = found.iter().filter_map(|l| texts.hit(root, l)).collect(),
        None => {
            places.usages = by_search().1;
            places.usages_by_search = true;
        }
    }
    for list in [&mut places.implementations, &mut places.usages] {
        list.sort_by(|a, b| (&a.path, a.line, a.col).cmp(&(&b.path, b.line, b.col)));
        list.dedup_by(|a, b| a.path == b.path && a.line == b.line && a.col == b.col);
    }
    // The place asked about is no answer, even when the server lists it.
    let origin = (query.path.strip_prefix(root).unwrap_or(&query.path).display().to_string(), query.pos.line + 1);
    places.implementations.retain(|h| (h.path.clone(), h.line) != origin);
    places.usages.retain(|h| (h.path.clone(), h.line) != origin);
    // Some servers list an implementation among the references too.
    let implemented: HashSet<(String, u32)> = places.implementations.iter().map(|h| (h.path.clone(), h.line)).collect();
    places.usages.retain(|h| !implemented.contains(&(h.path.clone(), h.line)));
    places
}

/// Lines of the files locations point into, read once each.
pub(super) struct TextCache {
    pub(super) texts: HashMap<PathBuf, Option<String>>,
}

impl TextCache {
    pub(super) fn new(open: &std::path::Path, buffer: &str) -> Self {
        Self { texts: HashMap::from([(open.to_path_buf(), Some(buffer.to_string()))]) }
    }

    /// A location as a place in the list: its path relative to `root` when
    /// inside it, its line's code.
    pub(super) fn hit(&mut self, root: &std::path::Path, location: &lsp_types::Location) -> Option<crate::finder::Hit> {
        let path = lsp::uri_to_path(location.uri.as_str())?;
        let (start, end) = (location.range.start, location.range.end);
        let line = self.texts.entry(path.clone()).or_insert_with(|| std::fs::read_to_string(&path).ok()).as_deref().and_then(|t| t.lines().nth(start.line as usize));
        let (text, ranges) = match line {
            Some(line) => {
                // To the line's end when the place goes on past it.
                let end = if end.line == start.line { end.character } else { u32::MAX };
                place_in_line(line, start.character..end)
            }
            None => (String::new(), Vec::new()),
        };
        let shown = path.strip_prefix(root).unwrap_or(&path).display().to_string();
        Some(crate::finder::Hit { path: shown, line: start.line + 1, col: start.character, text, ranges })
    }
}

/// How much of a place's line the list keeps, in characters.
pub(super) const PLACE_CHARS: usize = 300;

/// A place's line as the list keeps it (trimmed, cut at [`PLACE_CHARS`]) and
/// where in that text the place is, in bytes: `columns` count characters of
/// the whole line (the client has the server's UTF-16 units counted so).
pub(super) fn place_in_line(line: &str, columns: std::ops::Range<u32>) -> (String, Vec<std::ops::Range<usize>>) {
    let trimmed = line.trim_start();
    let lead = line.strip_suffix(trimmed).unwrap_or_default().chars().count();
    let text: String = trimmed.trim_end().chars().take(PLACE_CHARS).collect();
    let byte_at = |column: usize| text.char_indices().nth(column).map_or(text.len(), |(at, _)| at);
    let from = (columns.start as usize).saturating_sub(lead);
    let to = (columns.end as usize).saturating_sub(lead);
    let range = byte_at(from)..byte_at(to);
    let ranges = if range.is_empty() { Vec::new() } else { vec![range] };
    (text, ranges)
}

/// Without a language server: implementations by the declarations that name
/// the type, usages as every whole-word occurrence that is no declaration.
pub(super) fn search_places(
    root: &std::path::Path,
    files: &[String],
    word: &str,
    implementations: bool,
) -> (Vec<crate::finder::Hit>, Vec<crate::finder::Hit>) {
    let rg = |patterns: &[String], per_file: u64, limit: usize| -> Vec<crate::finder::Hit> {
        let Some(matcher) = crate::search::regexes(patterns) else { return Vec::new() };
        crate::search::search(root, &matcher, per_file, PLACE_CHARS, limit)
            .into_iter()
            .map(|m| {
                let col = m.text.find(word).map_or(0, |b| m.text[..b].chars().count() as u32);
                // The match's own place in the trimmed line.
                let lead = m.text.len() - m.text.trim_start().len();
                let text = m.text.trim().to_string();
                let ranges = m.matches.iter().filter(|r| r.start >= lead && r.end - lead <= text.len()).map(|r| r.start - lead..r.end - lead).collect();
                crate::finder::Hit { path: m.path.display().to_string(), line: m.line as u32, col, text, ranges }
            })
            .collect()
    };
    let is_type = word.chars().next().is_some_and(|c| c.is_uppercase());
    let mut found_implementations = if implementations && is_type { rg(&implementing_declarations(word), 20, 200) } else { Vec::new() };
    // A declaration's pattern matches more than the name: it is lit in it.
    crate::finder::light_word(&mut found_implementations, word);
    let mut declarations: Vec<String> = function_declarations(word);
    declarations.extend(type_declarations(word));
    let declared: HashSet<(String, u32)> = rg(&declarations, 20, 200)
        .into_iter()
        .chain(find_symbol(root, files, word).into_iter().map(|(path, line, _)| crate::finder::Hit {
            path: path.strip_prefix(root).unwrap_or(&path).display().to_string(),
            line: line + 1,
            col: 0,
            text: String::new(),
            ranges: Vec::new(),
        }))
        .chain(found_implementations.iter().cloned())
        .map(|h| (h.path, h.line))
        .collect();
    let usages = rg(&[format!(r"\b{word}\b")], 100, 1000)
        .into_iter()
        .filter(|h| !declared.contains(&(h.path.clone(), h.line)))
        .collect();
    (found_implementations, usages)
}

/// The location `UsagesAtDeclaration` hands the editor for "show usages".
pub(super) const USAGES_URI: &str = "ideae-usages:here";

/// Ctrl+B and Ctrl+click on a declaration itself list its usages, as in
/// IntelliJ, rather than jump to where the cursor already is. The editor
/// follows whatever location it is given, so the request travels as a
/// location of its own (`USAGES_URI`), which `show_document_handler` takes.
pub(super) struct UsagesAtDeclaration {
    pub(super) inner: Rc<dyn DefinitionProvider>,
    pub(super) path: PathBuf,
}

impl UsagesAtDeclaration {
    pub(super) fn wrap(inner: Rc<dyn DefinitionProvider>, path: &std::path::Path) -> Rc<dyn DefinitionProvider> {
        Rc::new(Self { inner, path: path.to_path_buf() })
    }
}

/// Whether `target` is where `pos` is: inside the range, or on its line for
/// a search result, which has a line only.
pub(super) fn is_at(target: lsp_types::Range, pos: Position) -> bool {
    if target.start == target.end {
        return target.start.line == pos.line;
    }
    let key = |p: Position| (p.line, p.character);
    key(target.start) <= key(pos) && key(pos) <= key(target.end)
}

/// The link of Markdown around `at` in `line`: `[label](target)`, the bytes
/// of all of it and where it leads. A web address or a place in this file is
/// not a file to open.
pub(super) fn markdown_link_at(line: &str, at: usize) -> Option<(std::ops::Range<usize>, &str)> {
    let mut from = 0;
    while let Some(found) = line.get(from..)?.find("](") {
        let middle = from + found;
        let close = middle + 2 + line[middle + 2..].find(')')?;
        let open = line[..middle].rfind('[');
        if let Some(open) = open.filter(|&open| open <= at && at <= close) {
            let target = line[middle + 2..close].split_whitespace().next()?.trim_matches(['<', '>']);
            let target = target.split('#').next()?;
            return (!target.is_empty() && !target.contains("://")).then_some((open..close + 1, target));
        }
        from = close + 1;
    }
    None
}

impl UsagesAtDeclaration {
    /// In a Markdown file, Ctrl+click on a link goes to the file it names.
    fn markdown_link(&self, text: &Rope, offset: usize, cx: &mut App) -> Option<Task<anyhow::Result<Vec<lsp_types::LocationLink>>>> {
        if lsp::language_for(&self.path) != "markdown" {
            return None;
        }
        let row = text.offset_to_point(offset).row;
        let start = text.line_start_offset(row);
        let line = text.slice_line(row).to_string();
        let (bytes, target) = markdown_link_at(&line, offset.checked_sub(start)?)?;
        let file = self.path.parent()?.join(target);
        let origin = lsp_types::Range { start: text.offset_to_position(start + bytes.start), end: text.offset_to_position(start + bytes.end) };
        Some(cx.background_spawn(async move {
            if !file.is_file() {
                return Ok(Vec::new());
            }
            let at = lsp_types::Range::default();
            Ok(vec![lsp_types::LocationLink {
                origin_selection_range: Some(origin),
                target_uri: lsp::path_to_uri(&file).parse()?,
                target_range: at,
                target_selection_range: at,
            }])
        }))
    }
}

impl DefinitionProvider for UsagesAtDeclaration {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<lsp_types::LocationLink>>> {
        if let Some(link) = self.markdown_link(text, offset, cx) {
            return link;
        }
        let pos = text.offset_to_position(offset);
        let found = self.inner.definitions(text, offset, window, cx);
        let path = self.path.clone();
        cx.spawn(async move |_| {
            let links = found.await?;
            let here = |l: &lsp_types::LocationLink| {
                lsp::uri_to_path(l.target_uri.as_str()).as_deref() == Some(path.as_path()) && is_at(l.target_selection_range, pos)
            };
            if links.is_empty() || !links.iter().all(here) {
                return Ok(links);
            }
            let at = lsp_types::Range { start: pos, end: pos };
            Ok(vec![lsp_types::LocationLink {
                origin_selection_range: links[0].origin_selection_range,
                target_uri: USAGES_URI.parse()?,
                target_range: at,
                target_selection_range: at,
            }])
        })
    }
}

/// Ctrl+click and Ctrl+B in the editor when no language server runs: the
/// word under the cursor (with `Class.` before it, if any) by `find_symbol`.
pub(super) struct SearchDefinitionProvider {
    pub(super) root: PathBuf,
    pub(super) files: Arc<std::sync::RwLock<Arc<Vec<String>>>>,
}

/// Up to `bytes` of `text` before `at`, from a whole character.
pub(super) fn text_before(text: &Rope, at: usize, bytes: usize) -> String {
    let from = (at.saturating_sub(bytes)..=at).find(|&from| text.is_char_boundary(from)).unwrap_or(at);
    text.slice(from..at).to_string()
}

impl DefinitionProvider for SearchDefinitionProvider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<lsp_types::LocationLink>>> {
        let Some(range) = text.word_range(offset) else { return Task::ready(Ok(Vec::new())) };
        let word = text.slice(range.clone()).to_string();
        // `Model.silentFail`: the member of that class, not any silentFail.
        let before = text_before(text, range.start, 64);
        let symbol = match before.strip_suffix('.') {
            Some(prefix) => {
                let class: String = prefix.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<Vec<_>>().into_iter().rev().collect();
                if class.chars().next().is_some_and(|c| c.is_ascii_uppercase()) { format!("{class}.{word}") } else { word.clone() }
            }
            None => word.clone(),
        };
        let origin = lsp_types::Range { start: text.offset_to_position(range.start), end: text.offset_to_position(range.end) };
        let (root, files) = (self.root.clone(), self.files.clone());
        cx.background_spawn(async move {
            let files = files.read().unwrap().clone();
            let links = find_symbol(&root, &files, &symbol)
                .into_iter()
                .filter_map(|(path, line, _)| {
                    let at = lsp_types::Range {
                        start: lsp_types::Position::new(line, 0),
                        end: lsp_types::Position::new(line, 0),
                    };
                    Some(lsp_types::LocationLink {
                        origin_selection_range: Some(origin),
                        target_uri: lsp::path_to_uri(&path).parse().ok()?,
                        target_range: at,
                        target_selection_range: at,
                    })
                })
                .collect();
            Ok(links)
        })
    }
}

/// Definitions in other files open as tabs; same-file ones fall through to
/// the editor's own cursor move.
pub(super) fn show_document_handler(task: WeakEntity<TaskView>, this_path: PathBuf) -> gpui_kit::component::input::ShowDocumentHandler {
    Rc::new(move |params, window, cx| {
        if params.uri.as_str() == USAGES_URI {
            let pos = params.selection.map(|r| r.start).unwrap_or_default();
            let (path, task) = (this_path.clone(), task.clone());
            // Called while the editor is being updated, and the list reads it.
            window.defer(cx, move |window, cx| {
                let _ = task.update(cx, |task, cx| task.show_places(path, pos, false, window, cx));
            });
            return true;
        }
        let Some(target) = lsp::uri_to_path(params.uri.as_str()) else {
            return false;
        };
        if target == this_path {
            // The editor moves the cursor itself; this is where it was.
            let _ = task.update(cx, |task, cx| task.record_nav(cx));
            return false;
        }
        let line = params.selection.map(|r| r.start.line).unwrap_or(0);
        // Deferred too: the target can replace this editor's preview tab.
        let task = task.clone();
        window.defer(cx, move |window, cx| {
            let _ = task.update(cx, |task, cx| task.open_file(target, line, window, cx));
        });
        true
    })
}

#[cfg(test)]
#[path = "places/tests/markdown_link.rs"]
mod markdown_link_tests;

#[cfg(test)]
#[path = "places/tests/places.rs"]
mod places_tests;
