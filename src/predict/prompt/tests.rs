use super::*;

fn seen(before: &str, hunks: Vec<Hunk>) -> Seen {
    let before = Rope::from(before);
    Seen { context: Context::of(&before, 0), before, hunks }
}

fn answer(range: Range<usize>, new: String) -> Answer {
    Answer { range, new, caret: None }
}

#[test]
fn every_place_of_a_text_in_many_scripts() {
    let text = "Привет, мир — «слово» 你好 🎉👍🏽 é\n\tfn main() { let ñ = \"строка\"; }\n\n// комментарий 🎉\nконец";
    let rope = Rope::from(text);
    let before = seen(&text.replace("слово", "дело"), Vec::new());
    for cursor in text.char_indices().map(|(at, _)| at).chain([text.len()]) {
        for format in [Format::Sweep, Format::Zeta] {
            let prompt = build(&Ask { format, path: "a.rs", root: "r", text: &rope, cursor, seen: &before, with_context: true });
            let reply = text.replace("мир", "мир 🎉").replace("строка", "текст");
            if let Some(answer) = parse(&prompt, &rope, &reply) {
                assert!(text.is_char_boundary(answer.range.start) && text.is_char_boundary(answer.range.end));
                let _ = prediction(&rope, cursor, answer);
            }
        }
    }
}

#[test]
fn a_long_paste_at_the_end_is_past_the_text_before_it() {
    let was = "select 1;\n".repeat(20);
    let text = was.clone() + &"select 2;\n".repeat(40);
    let rope = Rope::from(text.as_str());
    let before = seen(&was, Vec::new());
    for format in [Format::Sweep, Format::Zeta] {
        for cursor in text.match_indices('\n').map(|(at, _)| at).chain([text.len()]) {
            let prompt = build(&Ask { format, path: "a.sql", root: "r", text: &rope, cursor, seen: &before, with_context: true });
            assert!(prompt.region.contains(&cursor) || prompt.region.end == cursor);
        }
    }
    let prompt = build(&Ask { format: Format::Sweep, path: "a.sql", root: "r", text: &rope, cursor: text.len(), seen: &before, with_context: false });
    assert!(prompt.text.starts_with("<|file_sep|>original/a.sql\n\n<|file_sep|>current/a.sql\nselect 2;"), "{}", prompt.text);
}

#[test]
fn an_answer_below_the_cursor_is_an_edit_elsewhere() {
    let text = "a\nb\nc\nd\n";
    let rope = Rope::from(text);
    let p = prediction(&rope, 0, answer(4..8, "c\nx\n".into())).unwrap();
    assert!(p.ghost.is_none());
    assert_eq!(p.edits, [(6..7, "x".to_string())]);
}

#[test]
fn edits_a_second_apart_are_separate_changes() {
    let path: Arc<str> = "src/a.rs".into();
    let mut tracker = Tracker::default();
    let t0 = Instant::now();
    let v0 = Rope::from("fn a() {}\n\nfn b() {}\n");
    let v1 = Rope::from("fn a(x: u32) {}\n\nfn b() {}\n");
    let v2 = Rope::from("fn a(x: u32) {}\n\nfn b(x) {}\n");
    let v3 = Rope::from("fn a(x: u32) {}\n\nfn b(x: u32) {}\n");
    let s = tracker.see(&path, &v1, 0, Some(v0.clone()), t0);
    assert!(s.hunks.is_empty() && s.before == v0);
    // Within a second: still the same change.
    let s = tracker.see(&path, &v2, 2, None, t0 + Duration::from_millis(400));
    assert!(s.hunks.is_empty() && s.before == v0);
    // After a pause: what came before is history, the new one is current.
    let s = tracker.see(&path, &v3, 2, None, t0 + Duration::from_millis(2000));
    assert_eq!(s.before, v2);
    let lines: Vec<_> = s.hunks.iter().flat_map(|h| h.lines.iter().filter(|(t, _)| *t != ' ').cloned()).collect();
    assert_eq!(lines, [('-', "fn a() {}".into()), ('+', "fn a(x: u32) {}".into()), ('-', "fn b() {}".into()), ('+', "fn b(x) {}".into())]);
    assert_eq!(s.hunks[0].unified("p"), "--- a/p/src/a.rs\n+++ b/p/src/a.rs\n@@ -1,3 +1,3 @@\n-fn a() {}\n+fn a(x: u32) {}\n \n-fn b() {}\n+fn b(x) {}\n");
}

#[test]
fn history_is_bounded_and_crosses_files() {
    let mut tracker = Tracker::default();
    let t0 = Instant::now();
    for i in 0..10u64 {
        let path: Arc<str> = format!("f{i}.rs").into();
        let text = Rope::from(format!("{}\n", "x".repeat(i as usize + 1)).as_str());
        tracker.see(&path, &text, 0, Some(Rope::from("\n")), t0 + Duration::from_secs(i * 2));
    }
    let s = tracker.see(&"g.rs".into(), &Rope::from(""), 0, None, t0 + Duration::from_secs(60));
    assert_eq!(s.hunks.len(), MAX_HUNKS);
    assert_eq!(&*s.hunks[MAX_HUNKS - 1].path, "f9.rs");
    assert!(tracker.files.len() <= MAX_FILES);
}

#[test]
fn a_big_change_is_left_out() {
    let a = Rope::from("a\n");
    let b = Rope::from("x\n".repeat(200).as_str());
    assert!(diff(&a, &b, &"p".into()).is_empty());
}

const FILE: &str = "use std::fmt;\n\nstruct Point {\n    x: f64,\n    y: f64,\n}\n\nimpl Point {\n    fn new(x: f64, y: f64) -> Self {\n        \n    }\n}\n";

#[test]
fn sweep_prompt_has_the_original_current_and_updated_window() {
    let text = Rope::from(FILE);
    let cursor = FILE.find("        \n").unwrap() + 8;
    let before = FILE.replace("    fn new(x: f64, y: f64) -> Self {\n        \n    }\n", "");
    let hunk = Hunk { path: "src/other.rs".into(), old_line: 0, new_line: 0, lines: vec![(' ', "a".into()), ('-', "b".into()), ('+', "c".into())] };
    let seen = seen(&before, vec![hunk]);
    let ask = Ask { format: Format::Sweep, path: "src/point.rs", root: "p", text: &text, cursor, seen: &seen, with_context: false };
    let prompt = build(&ask);
    let expected = format!(
        "<|file_sep|>src/other.rs.diff\noriginal:\na\nb\nupdated:\na\nc\n<|file_sep|>original/src/point.rs\n{}\n<|file_sep|>current/src/point.rs\n{}\n<|file_sep|>updated/src/point.rs\n",
        before.trim_end(),
        FILE.trim_end()
    );
    assert_eq!(prompt.text, expected);
    assert_eq!(prompt.region, 0..FILE.len());
    let with = build(&Ask { with_context: true, ..ask });
    assert!(with.text.starts_with("<|file_sep|>src/point.rs\nuse std::fmt;\n"));
}

#[test]
fn sweep_answer_inserted_at_the_cursor_is_ghost_text() {
    let text = Rope::from(FILE);
    let cursor = FILE.find("        \n").unwrap() + 8;
    let seen = seen(FILE, vec![]);
    let prompt = build(&Ask { format: Format::Sweep, path: "a.rs", root: "p", text: &text, cursor, seen: &seen, with_context: false });
    let answer = FILE.replace("        \n", "        Self { x, y }\n").trim_end().to_string() + "<|file_sep|>";
    let edit = parse(&prompt, &text, &answer).unwrap();
    assert_eq!(suggestion(&text, cursor, edit), Some(Suggestion { insert: "Self { x, y }".into(), replaces_to: None }));
}

#[test]
fn new_lines_after_the_cursor_line_slide_to_the_cursor() {
    let file = "fn main() {\n    let a = 1;\n}\n";
    let text = Rope::from(file);
    let cursor = file.find(";").unwrap() + 1;
    let new = "fn main() {\n    let a = 1;\n    let b = 2;\n    println!(\"{a} {b}\");\n}\n";
    let edit = answer(0..file.len(), new.to_string());
    assert_eq!(
        suggestion(&text, cursor, edit),
        Some(Suggestion { insert: "\n    let b = 2;\n    println!(\"{a} {b}\");".into(), replaces_to: None })
    );
}

#[test]
fn a_change_inside_the_line_replaces_its_rest() {
    let file = "call(\n";
    let text = Rope::from(file);
    let cursor = 5;
    let edit = answer(0..file.len(), "call(a, b)\n".to_string());
    assert_eq!(suggestion(&text, cursor, edit), Some(Suggestion { insert: "a, b)".into(), replaces_to: None }));
    let file = "call()\n";
    let text = Rope::from(file);
    let edit = answer(0..file.len(), "call(a, b);\n".to_string());
    assert_eq!(suggestion(&text, 5, edit), Some(Suggestion { insert: "a, b);".into(), replaces_to: Some(6) }));
}

#[test]
fn changes_elsewhere_are_left_and_the_one_at_the_cursor_kept() {
    let file = "let a = 1;\nlet b = 2;\nlet c\n";
    let text = Rope::from(file);
    let cursor = file.len() - 1;
    // The cursor's line completed, and the first line changed too.
    let edit = answer(0..file.len(), "let a = 10;\nlet b = 2;\nlet c = 3;\n".to_string());
    assert_eq!(suggestion(&text, cursor, edit), Some(Suggestion { insert: " = 3;".into(), replaces_to: None }));
    // Only elsewhere: nothing to show.
    let edit = answer(0..file.len(), "let a = 10;\nlet b = 2;\nlet c\n".to_string());
    assert_eq!(suggestion(&text, cursor, edit), None);
    // Before the cursor on its line: not as typed text.
    let edit = answer(0..file.len(), "let a = 1;\nlet b = 2;\nconst c\n".to_string());
    assert_eq!(suggestion(&text, cursor, edit), None);
    // The same text: nothing.
    assert_eq!(suggestion(&text, cursor, answer(0..file.len(), file.to_string())), None);
}

#[test]
fn zeta_prompt_marks_blocks_and_the_cursor() {
    let text = Rope::from(FILE);
    let cursor = FILE.find("        \n").unwrap() + 8;
    let mut before = FILE.to_string();
    before.replace_range(cursor - 4..cursor, "");
    let seen = seen(&before, vec![]);
    let prompt = build(&Ask { format: Format::Zeta, path: "src/point.rs", root: "proj", text: &text, cursor, seen: &seen, with_context: true });
    assert!(prompt.text.starts_with("<[fim-suffix]>\n<[fim-prefix]><filename>proj/src/point.rs\n...\nstruct Point {\n...\nimpl Point {\n    fn new(x: f64, y: f64) -> Self {\n...\n\n"));
    assert!(prompt.text.contains("<filename>edit_history\n--- a/proj/src/point.rs\n+++ b/proj/src/point.rs\n@@ -7,6 +7,6 @@\n"), "{}", prompt.text);
    assert!(prompt.text.ends_with(&format!("<filename>src/point.rs\n<|marker_1|>{}<|user_cursor|>\n    }}\n}}\n<|marker_2|>\n<[fim-middle]>", &FILE[..cursor])), "{}", prompt.text);
    assert_eq!(prompt.region, 0..FILE.len());
    let answer = format!("<|marker_1|>{}Self {{ x, y }}\n    }}\n}}\n<|marker_2|><[end▁of▁sentence]>", &FILE[..cursor]);
    let edit = parse(&prompt, &text, &answer).unwrap();
    assert_eq!(suggestion(&text, cursor, edit), Some(Suggestion { insert: "Self { x, y }".into(), replaces_to: None }));
    // The same marker twice: no change.
    assert!(parse(&prompt, &text, "<|marker_1|><|marker_1|>").is_none());
}

fn edits(file: &str, cursor: usize, new: &str) -> Option<Prediction> {
    prediction(&Rope::from(file), cursor, answer(0..file.len(), new.to_string()))
}

#[test]
fn a_change_before_the_cursor_on_its_line_is_shown_where_it_is() {
    let file = "let c\n";
    let p = edits(file, 5, "const c = 3;\n").unwrap();
    assert_eq!(p.ghost, None);
    assert_eq!(p.edits, vec![(0..3, "const".to_string()), (5..5, " = 3;".to_string())]);
}

#[test]
fn a_change_further_on_the_cursor_line_is_shown_where_it_is() {
    let file = "    let email = user.get_name();\n";
    let cursor = file.find(" =").unwrap();
    let p = edits(file, cursor, &file.replace("get_name", "get_email")).unwrap();
    let at = file.find("get_name").unwrap();
    assert_eq!((p.ghost, p.edits), (None, vec![(at..at + 8, "get_email".to_string())]));
}

#[test]
fn a_rename_goes_on_to_the_other_uses_word_by_word() {
    let file = "fn f(count: u32) -> u32 {\n    let y = x + 1;\n    y * x\n}\n";
    let cursor = file.find(':').unwrap();
    let p = edits(file, cursor, &file.replace(" x", " count")).unwrap();
    assert_eq!(p.ghost, None);
    let first = file.find(" x").unwrap() + 1;
    let second = file.rfind(" x").unwrap() + 1;
    assert_eq!(p.edits, vec![(first..first + 1, "count".to_string()), (second..second + 1, "count".to_string())]);
}

#[test]
fn a_new_field_reaches_the_constructor() {
    let file = "struct P {\n    x: f64,\n    y: f64,\n    z: f64,\n}\n\nfn new() -> P {\n    P { x: 0.0, y: 0.0 }\n}\n";
    let cursor = file.find("z: f64,").unwrap() + 7;
    let p = edits(file, cursor, &file.replace("y: 0.0 }", "y: 0.0, z: 0.0 }")).unwrap();
    let at = file.find("y: 0.0").unwrap() + 6;
    assert_eq!((p.ghost, p.edits), (None, vec![(at..at, ", z: 0.0".to_string())]));
}

#[test]
fn whole_lines_inserted_elsewhere_go_after_the_line_before() {
    let p = edits("a\nb\nc\n", 1, "a\nb\nX\nc\n").unwrap();
    assert_eq!(p.edits, vec![(3..3, "\nX".to_string())]);
    let p = edits("fn a() {\n    b();\n}\n", 8, "fn a() {\n    b();\n    c();\n}\n").unwrap();
    assert_eq!(p.edits, vec![(17..17, "\n    c();".to_string())], "{p:?}");
}

#[test]
fn the_ghost_is_one_of_the_edits_and_blank_changes_are_left() {
    let file = "let a = 1;\nlet b = 2;\nlet c\n";
    let cursor = file.len() - 1;
    let p = edits(file, cursor, "let a = 10;\n\nlet b = 2;  \nlet c = 3;\n").unwrap();
    assert_eq!(p.ghost, Some(Suggestion { insert: " = 3;".into(), replaces_to: None }));
    assert_eq!(p.edits, vec![(9..9, "0".to_string()), (cursor..cursor, " = 3;".to_string())]);
    assert_eq!(edits(file, cursor, "let a = 1;\n\nlet b = 2;\nlet c\n"), None);
}

#[test]
fn many_changes_in_a_few_lines_are_one() {
    let file = "a b c d e f g h i j k l m n\nx\n";
    let p = edits(file, file.len() - 1, "1 b 2 d 3 f 4 h 5 j 6 l 7 n\nx\n").unwrap();
    assert_eq!(p.edits, vec![(0..25, "1 b 2 d 3 f 4 h 5 j 6 l 7".to_string())]);
}

#[test]
fn zeta_says_where_the_caret_goes() {
    let text = Rope::from(FILE);
    let cursor = FILE.find("        \n").unwrap() + 8;
    let seen = seen(FILE, vec![]);
    let prompt = build(&Ask { format: Format::Zeta, path: "a.rs", root: "p", text: &text, cursor, seen: &seen, with_context: false });
    let new = FILE.replace("x: f64,\n    y", "x: f32,\n    y").replace("        \n", "        Self { x, y }<|user_cursor|>\n");
    let output = format!("<|marker_1|>{new}<|marker_2|><[end▁of▁sentence]>");
    let answer = parse(&prompt, &text, &output).unwrap();
    let caret = FILE.find("        \n").unwrap() + 8 + "Self { x, y }".len();
    assert_eq!(answer.caret, Some(caret));
    let p = prediction(&text, cursor, answer).unwrap();
    assert_eq!(p.caret, Some(caret));
    let at = FILE.find("x: f64").unwrap() + 3;
    assert_eq!(p.edits, vec![(at..at + 3, "f32".to_string()), (cursor..cursor, "Self { x, y }".to_string())]);
}

#[test]
fn zeta_markers_split_long_text_at_blank_lines() {
    let block = "a\nb\nc\nd\ne\nf\ng\n";
    let text = format!("{block}\n{block}\n{block}");
    let offs = markers(&text);
    assert_eq!(offs, vec![0, block.len() + 1, 2 * (block.len() + 1), text.len()]);
    assert_eq!(markers(""), vec![0, 0]);
    assert_eq!(marker_tags("x<|marker_12|>y<|marker_|>"), vec![(1, 14, 12)]);
}
