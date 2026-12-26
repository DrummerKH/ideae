use super::{BTreeMap, ColumnInfo, ColumnSort, Driver, SHOWN_CHARS, SqlRows, StagedEdit, batch_statements, one_line, search_hits};
use crate::db::value::{Cell, Kind};

fn info(name: &str, kind: Kind) -> ColumnInfo {
    ColumnInfo { name: name.into(), kind, source: None }
}

fn rows() -> SqlRows {
    let mut rows = SqlRows::new(vec![info("amount", Kind::Decimal)]);
    rows.append(["9.99", "10.00", "-1.00"].map(|v| vec![Cell::Decimal(v.into())].into_boxed_slice()).into());
    rows.append(vec![vec![Cell::Null].into_boxed_slice()]);
    rows
}

fn column(rows: &SqlRows) -> Vec<String> {
    (0..rows.order.len()).map(|r| rows.cell(r, 0).unwrap().copied().into_owned()).collect()
}

#[test]
fn a_column_sorts_by_value_and_rows_that_come_later_join_the_order() {
    let mut rows = rows();
    rows.sorted = Some((0, ColumnSort::Ascending));
    rows.rebuild();
    assert_eq!(column(&rows), ["NULL", "-1.00", "9.99", "10.00"]);
    rows.append(vec![vec![Cell::Decimal("5.00".into())].into_boxed_slice()]);
    assert_eq!(column(&rows), ["NULL", "-1.00", "5.00", "9.99", "10.00"]);
    rows.sorted = None;
    rows.rebuild();
    assert_eq!(column(&rows)[0], "9.99");
}

#[test]
fn a_search_keeps_the_rows_that_hold_it_in_their_order() {
    let mut rows = rows();
    let hits = search_hits(&rows.all_rows(), "0.0");
    rows.set_hits(Some(hits));
    assert_eq!(column(&rows), ["10.00"]);
    assert_eq!(rows.row_id(0), Some(1), "its place in the result, for its number");
    rows.set_hits(None);
    assert_eq!(rows.shown_len(), 4);
    assert!(!search_hits(&rows.all_rows(), "null")[3], "NULL is no text to find");
}

#[test]
fn a_column_put_away_leaves_the_others_their_values() {
    let mut rows = SqlRows::new(vec![info("a", Kind::Text), info("b", Kind::Text)]);
    rows.append(vec![vec![Cell::Text("1".into()), Cell::Text("2".into())].into_boxed_slice()]);
    rows.toggle_column(0);
    assert_eq!(rows.cell(0, 0), Some(&Cell::Text("2".into())));
    rows.toggle_column(1);
    assert_eq!(rows.visible, [1], "one stays");
    rows.toggle_column(0);
    assert_eq!(rows.visible, [0, 1]);
}

fn edit(column: &str, id: &str, value: &str) -> StagedEdit {
    StagedEdit { table: "t".into(), column: column.into(), key: vec![("id".into(), id.into())], literal: format!("'{value}'"), value: Cell::Text(value.into()) }
}

#[test]
fn changes_of_one_row_are_one_update() {
    let mut edits = BTreeMap::new();
    edits.insert((0, 1), edit("a", "1", "x"));
    edits.insert((0, 2), edit("b", "1", "y"));
    edits.insert((1, 1), edit("a", "2", "z"));
    assert_eq!(batch_statements(&edits, Driver::MySql), ["UPDATE `t` SET `a` = 'x', `b` = 'y' WHERE `id` = 1", "UPDATE `t` SET `a` = 'z' WHERE `id` = 2"]);
}

#[test]
fn a_change_shows_until_applied_and_a_value_put_back_is_no_change() {
    let mut rows = SqlRows::new(vec![info("a", Kind::Text)]);
    rows.append(vec![vec![Cell::Text("old".into())].into_boxed_slice()]);
    rows.stage(0, 0, edit("a", "1", "new"));
    assert_eq!(rows.value(0, 0), Some(&Cell::Text("new".into())));
    assert_eq!(rows.read_value(0, 0), Some(&Cell::Text("old".into())));
    rows.stage(0, 0, edit("a", "1", "old"));
    assert!(rows.edits().is_empty());
    rows.stage(0, 0, edit("a", "1", "new"));
    rows.keep_edits();
    assert_eq!(rows.read_value(0, 0), Some(&Cell::Text("new".into())));
}

#[test]
fn save_runs_deletes_then_updates_then_inserts() {
    let mut rows = SqlRows::new(vec![info("id", Kind::Text), info("a", Kind::Text)]);
    rows.append(vec![vec![Cell::Text("1".into()), Cell::Text("x".into())].into_boxed_slice(), vec![Cell::Text("2".into()), Cell::Text("y".into())].into_boxed_slice()]);
    rows.toggle_delete(0, "t".into(), vec![("id".into(), "1".into())]);
    rows.stage(1, 1, edit("a", "2", "z"));
    let new = rows.add_row() as u32;
    assert_eq!(rows.read_len() + 1, rows.len(), "a page tells of what the server has");
    let mut added = edit("a", "", "n");
    added.key.clear();
    rows.stage(new, 1, added);
    assert_eq!(rows.changes(), 3);
    assert_eq!(rows.save_statements(Driver::MySql), ["DELETE FROM `t` WHERE `id` = 1", "UPDATE `t` SET `a` = 'z' WHERE `id` = 2", "INSERT INTO `t` (`a`) VALUES ('n')"]);
    rows.keep_edits();
    assert!(!rows.has_changes());
    assert_eq!(rows.len(), 2, "the deleted row is gone");
    assert_eq!(rows.value(0, 1), Some(&Cell::Text("z".into())));
}

#[test]
fn a_row_added_and_taken_back_or_discarded_leaves_nothing() {
    let mut rows = rows();
    let before = rows.len();
    let new = rows.add_row() as u32;
    assert_eq!(rows.read_len() + 1, rows.len(), "a page tells of what the server has");
    rows.toggle_delete(new, String::new(), Vec::new());
    assert_eq!(rows.shown_len(), before);
    assert!(rows.save_statements(Driver::MySql).is_empty());
    rows.add_row();
    rows.discard_edits();
    assert_eq!(rows.len(), before);
    assert!(!rows.has_changes());
}

#[gpui_kit::test]
fn a_range_of_cells_is_copied_as_a_spreadsheet_pastes_it(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::AppContext as _;
    use gpui_kit::component::table::TableState;
    cx.update(gpui_kit::init);
    let window = cx.add_empty_window();
    let table = window.update(|window, cx| {
        let mut rows = SqlRows::new(vec![info("a", Kind::Text), info("b", Kind::Text), info("c", Kind::Text)]);
        let row = |a: &str, b: Cell, c: &str| vec![Cell::Text(a.into()), b, Cell::Text(c.into())].into_boxed_slice();
        rows.append(vec![row("1", Cell::Null, "x"), row("2", Cell::Text("two\tcells".into()), "y"), row("3", Cell::Text("say \"hi\"".into()), "z")]);
        cx.new(|cx| TableState::new(rows, window, cx).cell_selectable(true))
    });
    table.update(window, |t, cx| {
        t.set_selected_cell(0, 1, cx);
        t.extend_selection(2, 2, false, cx);
        assert_eq!(t.selected_cells(), Some((0..3, 1..3)));
        assert_eq!(t.selected_text(cx).unwrap(), "NULL\tx\n\"two\tcells\"\ty\n\"say \"\"hi\"\"\"\tz");
        t.extend_selection(0, 0, false, cx);
        assert_eq!(t.selected_cells(), Some((0..1, 0..2)));
        t.set_selected_cell(1, 1, cx);
        assert_eq!(t.selected_cells(), Some((1..2, 1..2)), "a plain click ends the range");
    });
}

#[test]
fn a_long_value_is_drawn_on_one_line_and_cut() {
    let text = format!("a\nb{}", "x".repeat(SHOWN_CHARS * 2));
    let line = one_line(&text);
    assert!(line.starts_with("a b"));
    assert!(line.ends_with('…'));
    assert_eq!(line.chars().count(), SHOWN_CHARS + 1);
}
