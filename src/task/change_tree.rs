use super::*;

// ---------------------------------------------------------------- changes tree

#[derive(Debug, PartialEq)]
pub(super) enum ChangeNode {
    /// A folder; chains of folders holding one folder and no files show as
    /// one ("src/main/kotlin").
    Dir { path: String, label: String, depth: usize },
    File { ix: usize, depth: usize },
    /// The heading of the files of a kind put apart (tests', translations'): how many. Folded, the rows under it to
    /// the next heading are left out of the list, not out of the diff.
    Apart { kind: Kind, count: usize },
}

pub(super) use crate::file_kinds::Kind;

/// A changed file as a list has it: its index, its path, what it is.
pub(super) type Shown<'a> = (usize, &'a str, Kind);

/// Which kinds of files go after the rest, each under its heading: tests', then translations'.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(super) struct Apart {
    pub(super) tests: bool,
    pub(super) translations: bool,
}

impl Apart {
    #[cfg(test)]
    pub(super) const NONE: Self = Self { tests: false, translations: false };

    fn puts(self, kind: Kind) -> bool {
        match kind {
            Kind::Code => false,
            Kind::Test => self.tests,
            Kind::Translation => self.translations,
        }
    }

    /// As a number, for a print of how a list was laid out.
    pub(super) fn bits(self) -> usize {
        usize::from(self.tests) | usize::from(self.translations) << 1
    }
}

/// The group a file of `kind` is listed in: its kind's, put apart, else the rest's.
pub(super) fn group_of(kind: Kind) -> Kind {
    if shown_settings().1.puts(kind) { kind } else { Kind::Code }
}

/// Whether the changed files are a list rather than a tree, and which go apart: as the settings have them.
pub(super) fn shown_settings() -> (bool, Apart) {
    crate::state::with_settings(|s| (s.changes_flat, Apart { tests: s.changes_tests_apart, translations: s.changes_translations_apart }))
}

/// A kind's name in the settings' folded headings.
fn apart_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Code => "code",
        Kind::Test => "tests",
        Kind::Translation => "translations",
    }
}

/// Whether the heading of `kind` is folded, in every list of changed files.
pub(super) fn apart_folded(kind: Kind) -> bool {
    crate::state::with_settings(|s| s.changes_folded_apart.iter().any(|k| k == apart_key(kind)))
}

/// Folds the heading of `kind`, or opens it.
pub(super) fn toggle_apart_folded(kind: Kind) {
    let mut settings = crate::state::settings();
    let key = apart_key(kind);
    if settings.changes_folded_apart.iter().any(|k| k == key) {
        settings.changes_folded_apart.retain(|k| k != key);
    } else {
        settings.changes_folded_apart.push(key.to_string());
    }
    crate::state::set_settings(settings);
}

/// The changed files as the settings have them shown: a tree of folders, or
/// the files alone, each to be drawn with its folder after its name; the
/// kinds put apart after all the rest, each under its heading.
pub(super) fn changes_shown(files: &[Shown]) -> Vec<ChangeNode> {
    let (flat, apart) = shown_settings();
    shown_nodes(files, flat, apart)
}

pub(super) fn shown_nodes(files: &[Shown], flat: bool, apart: Apart) -> Vec<ChangeNode> {
    let group = |files: Vec<(usize, &str)>| -> Vec<ChangeNode> {
        let mut sorted = files;
        sorted.sort_by(|a, b| a.1.cmp(b.1));
        if !flat {
            return change_tree(&sorted);
        }
        // A list has the name first and its folder after it: by the name, as it is read, then by the folder.
        let name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_lowercase();
        sorted.sort_by_cached_key(|(_, path)| (name(path), path.to_string()));
        sorted.into_iter().map(|(ix, _)| ChangeNode::File { ix, depth: 0 }).collect()
    };
    let of = |pick: &dyn Fn(Kind) -> bool| files.iter().filter(|(_, _, kind)| pick(*kind)).map(|&(ix, path, _)| (ix, path)).collect::<Vec<_>>();
    let mut nodes = group(of(&|kind| !apart.puts(kind)));
    for kind in [Kind::Test, Kind::Translation] {
        let these = if apart.puts(kind) { of(&|k| k == kind) } else { Vec::new() };
        if !these.is_empty() {
            nodes.push(ChangeNode::Apart { kind, count: these.len() });
            nodes.extend(group(these));
        }
    }
    nodes
}

/// The folder of a path, to follow a file's name where no tree shows it.
pub(super) fn folder_shown(path: &str) -> Option<String> {
    folder_in_list(path, crate::state::with_settings(|s| s.changes_flat))
}

fn folder_in_list(path: &str, flat: bool) -> Option<String> {
    flat.then(|| path.rsplit_once('/').map(|(folder, _)| folder.to_string())).flatten()
}

/// Sorted paths as rows of a folder tree, folders first.
pub(super) fn change_tree(paths: &[(usize, &str)]) -> Vec<ChangeNode> {
    #[derive(Default)]
    struct Node {
        dirs: BTreeMap<String, Node>,
        files: Vec<(String, usize)>,
    }
    let mut root = Node::default();
    for &(ix, path) in paths {
        let mut node = &mut root;
        let mut parts: Vec<&str> = path.split('/').collect();
        let name = parts.pop().unwrap_or_default();
        for part in parts {
            node = node.dirs.entry(part.to_string()).or_default();
        }
        node.files.push((name.to_string(), ix));
    }
    fn walk(node: &Node, prefix: &str, depth: usize, out: &mut Vec<ChangeNode>) {
        for (name, child) in &node.dirs {
            let (mut label, mut path, mut child) = (name.clone(), format!("{prefix}{name}"), child);
            while child.files.is_empty() && child.dirs.len() == 1 {
                let (next, grandchild) = child.dirs.iter().next().unwrap();
                label = format!("{label}/{next}");
                path = format!("{path}/{next}");
                child = grandchild;
            }
            out.push(ChangeNode::Dir { path: path.clone(), label, depth });
            walk(child, &format!("{path}/"), depth + 1, out);
        }
        let mut files = node.files.clone();
        files.sort();
        for (_, ix) in files {
            out.push(ChangeNode::File { ix, depth });
        }
    }
    let mut out = Vec::new();
    walk(&root, "", 0, &mut out);
    out
}

#[cfg(test)]
mod change_tree_tests {
    use super::{Apart, ChangeNode, Kind, change_tree};

    const TESTS: Apart = Apart { tests: true, translations: false };

    #[test]
    fn a_list_has_each_file_once_and_its_folder_told() {
        let paths = [(0, "README.md", Kind::Code), (1, "src/task/mod.rs", Kind::Code)];
        assert_eq!(super::shown_nodes(&paths, true, Apart::NONE), vec![ChangeNode::File { ix: 1, depth: 0 }, ChangeNode::File { ix: 0, depth: 0 }], "by name: mod.rs, README.md");
        assert_eq!((super::folder_in_list("src/task/mod.rs", true).as_deref(), super::folder_in_list("README.md", true)), (Some("src/task"), None));
        assert!(matches!(super::shown_nodes(&paths, false, Apart::NONE)[0], ChangeNode::Dir { .. }) && super::folder_in_list("src/task/mod.rs", false).is_none());
    }

    /// A diff's files are in the order of the list beside them: as a tree a
    /// folder's folders come before its files, which is not git's order.
    #[test]
    fn a_diff_s_files_follow_the_tree_or_the_list() {
        let paths = ["README.md", "src/sidebar.rs", "src/workspace/variants.rs", "src/task/mod.rs"].map(|p| (p, Kind::Code));
        let named = |order: Vec<usize>| order.into_iter().map(|ix| paths[ix].0).collect::<Vec<_>>();
        assert_eq!(named(super::shown_order(&paths, false, TESTS)), ["src/task/mod.rs", "src/workspace/variants.rs", "src/sidebar.rs", "README.md"]);
        assert_eq!(named(super::shown_order(&paths, true, TESTS)), ["src/task/mod.rs", "README.md", "src/sidebar.rs", "src/workspace/variants.rs"], "a list is by name: mod, README, sidebar, variants");
        // Two of a name, by their folders.
        let same = ["src/task/mod.rs", "src/acp/mod.rs", "src/agents/mod.rs"].map(|p| (p, Kind::Code));
        assert_eq!(super::shown_order(&same, true, Apart::NONE), [1, 2, 0]);
    }

    /// Tests apart: the tests' files after all the rest, under their heading, in a tree or a list as chosen; off,
    /// the usual order.
    #[test]
    fn tests_apart_go_last_under_their_heading() {
        let files = [(0, "tests/Unit/CartTest.php", Kind::Test), (1, "src/Cart/CartTest.php", Kind::Test), (2, "src/Cart/Cart.php", Kind::Code), (3, "README.md", Kind::Code), (4, "web/cart.test.ts", Kind::Test)];
        let dir = |path: &str, label: &str, depth| ChangeNode::Dir { path: path.into(), label: label.into(), depth };
        let file = |ix, depth| ChangeNode::File { ix, depth };
        assert_eq!(
            super::shown_nodes(&files, false, TESTS),
            vec![
                dir("src/Cart", "src/Cart", 0),
                file(2, 1),
                file(3, 0),
                ChangeNode::Apart { kind: Kind::Test, count: 3 },
                dir("src/Cart", "src/Cart", 0),
                file(1, 1),
                dir("tests/Unit", "tests/Unit", 0),
                file(0, 1),
                dir("web", "web", 0),
                file(4, 1),
            ]
        );
        assert_eq!(super::shown_nodes(&files, true, TESTS), vec![file(2, 0), file(3, 0), ChangeNode::Apart { kind: Kind::Test, count: 3 }, file(4, 0), file(1, 0), file(0, 0)]);
        assert_eq!(super::shown_nodes(&files, true, Apart::NONE), vec![file(2, 0), file(4, 0), file(1, 0), file(0, 0), file(3, 0)], "off: by name, tests among the rest");
        let paths = files.map(|(_, path, test)| (path, test));
        assert_eq!(super::shown_order(&paths, true, TESTS), [2, 3, 4, 1, 0], "the diff in the list's order");
    }

    /// Translations apart: after the tests', under a heading of their own; each kind apart or not on its own.
    #[test]
    fn translations_apart_go_after_the_tests() {
        let files = [(0, "res/values-de/strings.xml", Kind::Translation), (1, "src/App.kt", Kind::Code), (2, "src/AppTest.kt", Kind::Test), (3, "res/values/strings.xml", Kind::Translation)];
        let file = |ix| ChangeNode::File { ix, depth: 0 };
        let both = Apart { tests: true, translations: true };
        assert_eq!(
            super::shown_nodes(&files, true, both),
            vec![file(1), ChangeNode::Apart { kind: Kind::Test, count: 1 }, file(2), ChangeNode::Apart { kind: Kind::Translation, count: 2 }, file(0), file(3)]
        );
        let translations = Apart { tests: false, translations: true };
        assert_eq!(super::shown_nodes(&files, true, translations), vec![file(1), file(2), ChangeNode::Apart { kind: Kind::Translation, count: 2 }, file(0), file(3)]);
        assert_eq!(super::shown_nodes(&files, true, TESTS), vec![file(1), file(0), file(3), ChangeNode::Apart { kind: Kind::Test, count: 1 }, file(2)], "translations among the rest");
    }

    #[test]
    fn folders_compact_and_nest() {
        let paths = [(0, "README.md"), (1, "src/main/kotlin/App.kt"), (2, "src/main/kotlin/ui/View.kt"), (3, "src/test/T.kt")];
        let dir = |path: &str, label: &str, depth| ChangeNode::Dir { path: path.into(), label: label.into(), depth };
        assert_eq!(
            change_tree(&paths),
            vec![
                dir("src", "src", 0),
                dir("src/main/kotlin", "main/kotlin", 1),
                dir("src/main/kotlin/ui", "ui", 2),
                ChangeNode::File { ix: 2, depth: 3 },
                ChangeNode::File { ix: 1, depth: 2 },
                dir("src/test", "test", 1),
                ChangeNode::File { ix: 3, depth: 2 },
                ChangeNode::File { ix: 0, depth: 0 },
            ]
        );
    }
}

pub(super) fn location_of(range: &DiffLineRange) -> String {
    if range.start() == range.end() {
        format!("{}:{}", range.path(), range.start())
    } else {
        format!("{}:{}-{}", range.path(), range.start(), range.end())
    }
}
