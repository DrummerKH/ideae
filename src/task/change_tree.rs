use super::*;

// ---------------------------------------------------------------- changes tree

#[derive(Debug, PartialEq)]
pub(super) enum ChangeNode {
    /// A folder; chains of folders holding one folder and no files show as
    /// one ("src/main/kotlin").
    Dir { path: String, label: String, depth: usize },
    File { ix: usize, depth: usize },
    /// The heading of the tests' files, with Tests apart: how many.
    Tests { count: usize },
}

/// A changed file as a list has it: its index, its path, whether it is a test's.
pub(super) type Shown<'a> = (usize, &'a str, bool);

/// The changed files as the settings have them shown: a tree of folders, or
/// the files alone, each to be drawn with its folder after its name; with
/// Tests apart, the tests' after all the rest under a heading.
pub(super) fn changes_shown(files: &[Shown]) -> Vec<ChangeNode> {
    let (flat, apart) = crate::state::with_settings(|s| (s.changes_flat, s.changes_tests_apart));
    shown_nodes(files, flat, apart)
}

pub(super) fn shown_nodes(files: &[Shown], flat: bool, apart: bool) -> Vec<ChangeNode> {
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
    let (tests, code): (Vec<Shown>, Vec<Shown>) = files.iter().partition(|(_, _, test)| apart && *test);
    let mut nodes = group(code.into_iter().map(|(ix, path, _)| (ix, path)).collect());
    if !tests.is_empty() {
        nodes.push(ChangeNode::Tests { count: tests.len() });
        nodes.extend(group(tests.into_iter().map(|(ix, path, _)| (ix, path)).collect()));
    }
    nodes
}

/// The folder of a path, to follow a file's name where no tree shows it.
pub(super) fn folder_shown(path: &str) -> Option<String> {
    crate::state::with_settings(|s| s.changes_flat).then(|| path.rsplit_once('/').map(|(folder, _)| folder.to_string())).flatten()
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
    use super::{ChangeNode, change_tree};

    #[test]
    fn a_list_has_each_file_once_and_its_folder_told() {
        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        let paths = [(0, "README.md", false), (1, "src/task/mod.rs", false)];
        let before = crate::state::settings();
        crate::state::set_settings(crate::state::Settings { changes_flat: true, ..before.clone() });
        assert_eq!(super::changes_shown(&paths), vec![ChangeNode::File { ix: 1, depth: 0 }, ChangeNode::File { ix: 0, depth: 0 }], "by name: mod.rs, README.md");
        assert_eq!((super::folder_shown("src/task/mod.rs").as_deref(), super::folder_shown("README.md")), (Some("src/task"), None));
        crate::state::set_settings(crate::state::Settings { changes_flat: false, ..before });
        assert!(matches!(super::changes_shown(&paths)[0], ChangeNode::Dir { .. }) && super::folder_shown("src/task/mod.rs").is_none());
    }

    /// A diff's files are in the order of the list beside them: as a tree a
    /// folder's folders come before its files, which is not git's order.
    #[test]
    fn a_diff_s_files_follow_the_tree_or_the_list() {
        let paths = ["README.md", "src/sidebar.rs", "src/workspace/variants.rs", "src/task/mod.rs"].map(|p| (p, false));
        let named = |order: Vec<usize>| order.into_iter().map(|ix| paths[ix].0).collect::<Vec<_>>();
        assert_eq!(named(super::shown_order(&paths, false, true)), ["src/task/mod.rs", "src/workspace/variants.rs", "src/sidebar.rs", "README.md"]);
        assert_eq!(named(super::shown_order(&paths, true, true)), ["src/task/mod.rs", "README.md", "src/sidebar.rs", "src/workspace/variants.rs"], "a list is by name: mod, README, sidebar, variants");
        // Two of a name, by their folders.
        let same = ["src/task/mod.rs", "src/acp/mod.rs", "src/agents/mod.rs"].map(|p| (p, false));
        assert_eq!(super::shown_order(&same, true, false), [1, 2, 0]);
    }

    /// Tests apart: the tests' files after all the rest, under their heading, in a tree or a list as chosen; off,
    /// the usual order.
    #[test]
    fn tests_apart_go_last_under_their_heading() {
        let files = [(0, "tests/Unit/CartTest.php", true), (1, "src/Cart/CartTest.php", true), (2, "src/Cart/Cart.php", false), (3, "README.md", false), (4, "web/cart.test.ts", true)];
        let dir = |path: &str, label: &str, depth| ChangeNode::Dir { path: path.into(), label: label.into(), depth };
        let file = |ix, depth| ChangeNode::File { ix, depth };
        assert_eq!(
            super::shown_nodes(&files, false, true),
            vec![
                dir("src/Cart", "src/Cart", 0),
                file(2, 1),
                file(3, 0),
                ChangeNode::Tests { count: 3 },
                dir("src/Cart", "src/Cart", 0),
                file(1, 1),
                dir("tests/Unit", "tests/Unit", 0),
                file(0, 1),
                dir("web", "web", 0),
                file(4, 1),
            ]
        );
        assert_eq!(super::shown_nodes(&files, true, true), vec![file(2, 0), file(3, 0), ChangeNode::Tests { count: 3 }, file(4, 0), file(1, 0), file(0, 0)]);
        assert_eq!(super::shown_nodes(&files, true, false), vec![file(2, 0), file(4, 0), file(1, 0), file(0, 0), file(3, 0)], "off: by name, tests among the rest");
        let paths = files.map(|(_, path, test)| (path, test));
        assert_eq!(super::shown_order(&paths, true, true), [2, 3, 4, 1, 0], "the diff in the list's order");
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
