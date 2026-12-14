use super::{at_cursor, sorted_by_name};
use crate::finder::OutlineItem;

#[test]
fn an_outline_by_name_keeps_what_is_declared_in_each() {
    let item = |depth: usize, name: &str, line: u32| OutlineItem { depth, kind: "fn".into(), name: name.into(), line, end: line, private: false, is_abstract: false };
    let file = vec![item(0, "Zeta", 0), item(1, "run", 1), item(1, "Add", 2), item(0, "alpha", 3), item(0, "Beta", 4), item(1, "x", 5)];
    let shown = sorted_by_name(file);
    let names: Vec<(usize, &str)> = shown.iter().map(|i| (i.depth, i.name.as_str())).collect();
    assert_eq!(names, [(0, "alpha"), (0, "Beta"), (1, "x"), (0, "Zeta"), (1, "Add"), (1, "run")]);
    // The cursor on line 2 is in Add, wherever that is in the list.
    assert_eq!(at_cursor(&shown, 2).map(|ix| shown[ix].line), Some(2));
    assert_eq!(at_cursor(&shown, 0).map(|ix| shown[ix].line), Some(0));
}
