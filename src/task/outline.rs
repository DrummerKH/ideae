//! The structure of a file: what is declared in it, by a small tree-sitter
//! query per language (`queries/outline/`), with the regions its comments
//! mark. A pattern captures a declaration as its kind (`@class`, `@enum_variant`)
//! and what names it as `@name`, in as many parts as it takes.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex};

use gpui_kit::component::highlighter::{LanguageRegistry, text_regions};
use tree_sitter::{Node, Parser, Query, QueryCursor, StreamingIterator};

use crate::finder::OutlineItem;
use crate::lsp;

macro_rules! queries {
    ($($language:literal => $file:literal),* $(,)?) => {
        fn query_source(language: &str) -> Option<&'static str> {
            match language {
                $($language => Some(include_str!(concat!("../../queries/outline/", $file, ".scm"))),)*
                _ => None,
            }
        }
        #[cfg(test)]
        const LANGUAGES: &[&str] = &[$($language),*];
    };
}

queries! {
    "astro" => "astro",
    "bash" => "bash",
    "batch" => "batch",
    "c" => "c",
    "cmake" => "cmake",
    "cpp" => "cpp",
    "csharp" => "csharp",
    "css" => "css",
    "dart" => "dart",
    "diff" => "diff",
    "dockerfile" => "dockerfile",
    "elixir" => "elixir",
    "elm" => "elm",
    "erlang" => "erlang",
    "fish" => "fish",
    "gleam" => "gleam",
    "glsl" => "glsl",
    "go" => "go",
    "graphql" => "graphql",
    "groovy" => "groovy",
    "haskell" => "haskell",
    "hcl" => "hcl",
    "html" => "html",
    "ini" => "ini",
    "java" => "java",
    "javascript" => "javascript",
    "json" => "json",
    "julia" => "julia",
    "kotlin" => "kotlin",
    "less" => "less",
    "lua" => "lua",
    "make" => "make",
    "markdown" => "markdown",
    "nginx" => "nginx",
    "nix" => "nix",
    "ocaml" => "ocaml",
    "php" => "php",
    "powershell" => "powershell",
    "prisma" => "prisma",
    "properties" => "properties",
    "proto" => "proto",
    "python" => "python",
    "r" => "r",
    "ruby" => "ruby",
    "rust" => "rust",
    "scala" => "scala",
    "solidity" => "solidity",
    "svelte" => "svelte",
    "swift" => "swift",
    "toml" => "toml",
    "twig" => "twig",
    "typescript" => "typescript",
    "xml" => "xml",
    "yaml" => "yaml",
    "zig" => "zig",
    "tsx" => "typescript",
}

/// Compiled once: the project's symbols run this over thousands of files.
static COMPILED: LazyLock<Mutex<HashMap<&'static str, Option<Arc<Query>>>>> = LazyLock::new(Default::default);

fn query(language: &'static str, grammar: &tree_sitter::Language) -> Option<Arc<Query>> {
    let mut compiled = COMPILED.lock().unwrap_or_else(|e| e.into_inner());
    compiled.entry(language).or_insert_with(|| Query::new(grammar, query_source(language)?).ok().map(Arc::new)).clone()
}

/// One thing of the outline before it is nested.
struct Entry {
    kind: String,
    name: String,
    bytes: Range<usize>,
    line: u32,
    end: u32,
    private: bool,
    is_abstract: bool,
}

/// What is declared in a file, nested as in the source, with its regions.
pub(super) fn outline(path: &std::path::Path, text: &str) -> Vec<OutlineItem> {
    let language = lsp::language_for(path);
    let mut entries = if language == "sql" { sql_statements(text) } else { declarations(language, text) };
    entries.extend(text_regions(language, text).into_iter().map(|region| Entry {
        kind: REGION.to_string(),
        name: if region.name.is_empty() { "region".to_string() } else { region.name },
        bytes: region.bytes,
        line: region.line as u32,
        end: region.end_line as u32,
        private: false,
        is_abstract: false,
    }));
    nest(entries)
}

pub(super) const REGION: &str = "region";

/// Whether an outline's item is declared in the code, for the project's
/// symbols: a file's headings, keys, statements and regions are not.
pub(super) fn is_declaration(kind: &str) -> bool {
    !matches!(kind, REGION | "heading" | "key" | "tag" | "section" | "statement" | "selector" | "at rule" | "stage" | "target" | "hunk" | "label")
}

fn nest(mut entries: Vec<Entry>) -> Vec<OutlineItem> {
    // A region that begins inside a declaration and ends past it holds
    // neither: it is a mark at its first line.
    let crossing: Vec<usize> = (0..entries.len())
        .filter(|&ix| entries[ix].kind == REGION)
        .filter(|&ix| {
            let region = &entries[ix].bytes;
            entries.iter().any(|other| {
                let o = &other.bytes;
                (o.start < region.start && region.start < o.end && o.end < region.end)
                    || (region.start < o.start && o.start < region.end && region.end < o.end)
            })
        })
        .collect();
    for ix in crossing {
        let entry = &mut entries[ix];
        entry.bytes.end = entry.bytes.start + 1;
        entry.end = entry.line;
    }
    entries.sort_by_key(|entry| (entry.bytes.start, std::cmp::Reverse(entry.bytes.end)));
    let mut open: Vec<Range<usize>> = Vec::new();
    entries
        .into_iter()
        .map(|entry| {
            // Names declared by one node (`int a, b`) are side by side.
            while open.last().is_some_and(|at: &Range<usize>| at.end <= entry.bytes.start || *at == entry.bytes) {
                open.pop();
            }
            let depth = open.len();
            open.push(entry.bytes.clone());
            OutlineItem { depth, kind: entry.kind, name: entry.name, line: entry.line, end: entry.end, private: entry.private, is_abstract: entry.is_abstract }
        })
        .collect()
}

fn declarations(language: &'static str, text: &str) -> Vec<Entry> {
    let Some(grammar) = LanguageRegistry::singleton().language(language).and_then(|config| config.language) else {
        return Vec::new();
    };
    let Some(query) = query(language, &grammar) else { return Vec::new() };
    let mut parser = Parser::new();
    if parser.set_language(&grammar).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(text, None) else { return Vec::new() };
    let names = query.capture_names();
    let name_ix = query.capture_index_for_name("name");
    // A node two patterns take is the first pattern's; one pattern may find
    // several names on it (`int a, b`).
    let mut found: HashMap<(usize, usize), (usize, Vec<Entry>)> = HashMap::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&query, tree.root_node(), text.as_bytes());
    while let Some(found_match) = matches.next() {
        let mut parts: Vec<Node> = found_match.captures().iter().filter(|c| Some(c.index) == name_ix).map(|c| c.node).collect();
        let Some(item) = found_match.captures().iter().find(|c| Some(c.index) != name_ix && !names[c.index as usize].starts_with('_')) else { continue };
        parts.sort_by_key(Node::start_byte);
        parts.dedup_by_key(|n| n.id());
        let mut name = parts.iter().filter_map(|n| text.get(n.byte_range())).map(clean_name).collect::<Vec<_>>().join(" ");
        let Some(first) = parts.first().filter(|_| !name.is_empty()) else { continue };
        let node = item.node;
        let kind = names[item.index as usize].replace(['_', '.'], " ");
        if kind == "companion object" && name == "companion" {
            name = "Companion".to_string();
        }
        let entry = Entry {
            private: is_private(language, node, &name, text),
            is_abstract: is_abstract(node, first.start_byte(), text),
            kind,
            name,
            bytes: node.byte_range(),
            line: first.start_position().row as u32,
            end: last_line(node) as u32,
        };
        let pattern = found_match.pattern_index;
        let slot = found.entry((node.start_byte(), node.end_byte())).or_insert((pattern, Vec::new()));
        if pattern < slot.0 {
            *slot = (pattern, vec![entry]);
        } else if pattern == slot.0 && !slot.1.iter().any(|known| known.name == entry.name) {
            slot.1.push(entry);
        }
    }
    found.into_values().flat_map(|(_, entries)| entries).collect()
}

/// A name's first line, without the quotes of a key.
fn clean_name(name: &str) -> String {
    let line = name.lines().next().unwrap_or(name).trim();
    line.trim_matches(|c| c == '"' || c == '\'' || c == '`').to_string()
}

/// A YAML block ends past its last line break, at the start of the next.
fn last_line(node: Node) -> usize {
    let end = node.end_position();
    if end.column == 0 && end.row > node.start_position().row { end.row - 1 } else { end.row }
}

/// A `.sql` file's statements: a verb and what it is about; `create` names
/// what it makes, and only that is a declaration.
fn sql_statements(text: &str) -> Vec<Entry> {
    let (mut counted, mut line) = (0, 0u32);
    crate::db::statement::split(text)
        .into_iter()
        .filter_map(|range| {
            line += text.as_bytes()[counted..range.start].iter().filter(|b| **b == b'\n').count() as u32;
            counted = range.start;
            let sql = text.get(range.clone())?;
            let (kind, name) = sql_label(sql)?;
            Some(Entry { kind, name, line, end: line + sql.matches('\n').count() as u32, bytes: range, private: false, is_abstract: false })
        })
        .collect()
}

/// `create table a` → ("table", "a"), `select … from a` → ("statement", "select a").
fn sql_label(sql: &str) -> Option<(String, String)> {
    let words: Vec<&str> = sql.split_whitespace().collect();
    let lower: Vec<String> = words.iter().map(|w| w.to_ascii_lowercase()).collect();
    let verb = lower.first()?.as_str();
    let clean = |word: &str| word.trim_matches(|c: char| matches!(c, '`' | '"' | '[' | ']' | '(' | ')' | ',' | ';')).to_string();
    if verb == "create" {
        const SKIP: &[&str] = &["or", "replace", "temporary", "temp", "unique", "materialized", "if", "not", "exists", "global", "local", "unlogged", "recursive"];
        const OBJECTS: &[&str] = &["table", "view", "index", "function", "procedure", "trigger", "database", "schema", "type", "sequence", "event", "extension"];
        let object = lower.iter().position(|w| OBJECTS.contains(&w.as_str()));
        let named = object.and_then(|at| Some((at, lower[at + 1..].iter().position(|w| !SKIP.contains(&w.as_str()))? + at + 1)));
        if let Some((at, name)) = named {
            let name = clean(words[name].split('(').next().unwrap_or(words[name]));
            if !name.is_empty() {
                return Some((lower[at].clone(), name));
            }
        }
    }
    let after = |word: &str| lower.iter().position(|w| w == word).and_then(|at| words.get(at + 1)).map(|w| clean(w));
    let object = match verb {
        "select" => after("from"),
        "insert" | "replace" => after("into"),
        "delete" => after("from"),
        "update" | "set" | "call" | "use" | "show" | "describe" | "desc" | "explain" => words.get(1).map(|w| clean(w)),
        "alter" | "drop" | "truncate" => {
            const SKIP: &[&str] = &["table", "view", "index", "function", "procedure", "trigger", "database", "schema", "if", "exists"];
            lower.iter().skip(1).position(|w| !SKIP.contains(&w.as_str())).and_then(|at| words.get(at + 1)).map(|w| clean(w))
        }
        _ => None,
    };
    let object = object.filter(|o| !o.is_empty());
    let name = match object {
        Some(object) => format!("{verb} {object}"),
        None => words.iter().take(4).copied().collect::<Vec<_>>().join(" "),
    };
    Some(("statement".to_string(), name))
}

/// Whether a declaration is private, read from the syntax tree: the
/// modifier the grammar has on it (`private`, Rust's missing `pub`), not
/// the text of its line. Two languages have no such word and say it by the
/// name: Go's lower case, Python's underscore.
fn is_private(language: &str, node: Node, name: &str, text: &str) -> bool {
    // The modifiers a grammar hangs on a declaration, whatever it calls them: `visibility_modifier`, `modifiers`, `accessibility_modifier`.
    let mut cursor = node.walk();
    let modifiers: Vec<&str> = node
        .children(&mut cursor)
        .filter(|child| {
            let kind = child.kind();
            kind.contains("visibility") || kind.contains("accessibility") || kind.contains("modifier")
        })
        .filter_map(|child| text.get(child.byte_range()))
        .collect();
    let says = |word: &str| modifiers.iter().any(|modifier| modifier.split(|c: char| !c.is_alphanumeric()).any(|w| w == word));
    match language {
        "rust" => {
            // What a trait asks for, and what an impl gives it, is as public as the trait; so are an enum's variants. An impl itself is of its type.
            let kind = node.kind();
            let of_a_trait = std::iter::successors(node.parent(), |up| up.parent())
                .any(|up| up.kind() == "trait_item" || (up.kind() == "impl_item" && up.child_by_field_name("trait").is_some()) || up.kind() == "enum_variant_list");
            !says("pub") && !of_a_trait && kind != "impl_item"
        }
        "go" => name.chars().next().is_some_and(|c| c.is_lowercase() || c == '_'),
        "python" => name.starts_with('_') && !name.starts_with("__init__"),
        "elixir" => text.get(node.byte_range()).is_some_and(|code| code.starts_with("defp")),
        _ => says("private") || name.starts_with('#'),
    }
}

/// Whether a declaration says it is abstract, read from the syntax tree: the
/// keyword `abstract` before its name (a modifier, whatever the grammar calls
/// it), C++'s `= 0`, or Python's `@abstractmethod`. Not a word of its line:
/// a comment, a string or a parameter (`$abstract`) is no keyword.
fn is_abstract(node: Node, name_at: usize, text: &str) -> bool {
    fn says(node: Node, before: usize) -> bool {
        let mut cursor = node.walk();
        node.children(&mut cursor)
            .take_while(|child| child.start_byte() < before)
            .any(|child| child.kind() == "abstract" || (child.child_count() > 0 && says(child, before)))
    }
    let mut cursor = node.walk();
    // C++'s `= 0`: a clause of its own after a method's definition, a value of its declaration.
    let pure_virtual = node.children(&mut cursor).any(|child| child.kind() == "pure_virtual_clause")
        || (node.child_by_field_name("declarator").is_some_and(|d| d.kind() == "function_declarator")
            && node.child_by_field_name("default_value").and_then(|v| text.get(v.byte_range())) == Some("0"));
    let decorated = node.parent().filter(|up| up.kind() == "decorated_definition").is_some_and(|up| {
        let mut cursor = up.walk();
        up.children(&mut cursor)
            .filter(|child| child.kind() == "decorator")
            .filter_map(|decorator| text.get(decorator.byte_range()))
            .any(|decorator| decorator.trim_end().rsplit(['.', '@', ' ']).next() == Some("abstractmethod"))
    });
    says(node, name_at) || pure_virtual || decorated
}

#[cfg(test)]
mod tests;
