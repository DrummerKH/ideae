/// The lines around a place, colored, from the file as it is on disk.
#[test]
fn a_preview_holds_the_lines_around_the_place() {
    crate::grammars::register();
    let dir = std::env::temp_dir().join(format!("ideae-preview-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.rs");
    let text: String = (1..=30).map(|n| format!("        fn f{n}() {{ let x = {n}; }}\n")).collect();
    std::fs::write(&path, &text).unwrap();
    let hit = super::Hit { path: "a.rs".into(), line: 20, col: 0, text: "        fn f20() { let x = 20; }".into(), ranges: vec![11..14] };
    let theme = gpui_kit::component::highlighter::HighlightTheme::default_dark();
    let preview = super::read_preview(&path, &hit, &theme).unwrap();
    assert_eq!(preview.first, 20 - super::PREVIEW_ABOVE);
    assert_eq!(preview.lines.len() as u32, super::PREVIEW_ABOVE + super::PREVIEW_BELOW + 1);
    assert_eq!(preview.lines[super::PREVIEW_ABOVE as usize].0, "fn f20() { let x = 20; }", "the indent all lines share goes");
    assert_eq!(preview.ranges, [3..6], "the match moves with the line");
    assert!(preview.lines.iter().all(|(line, colors)| !colors.is_empty() && colors.iter().all(|(r, _)| r.end <= line.len())), "each line colored within itself");
    // Near the top, it starts at the first line.
    let top = super::read_preview(&path, &super::Hit { line: 2, ..hit }, &theme).unwrap();
    assert_eq!(top.first, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A piece from the middle of a PHP file, which has no `<?php`, is
/// colored as code, not as HTML's text.
#[test]
fn a_php_piece_is_colored_as_code() {
    crate::grammars::register();
    let theme = gpui_kit::component::highlighter::HighlightTheme::default_dark();
    let code = "return $this->getParameter(self::EXCHANGE_ORDER_ID_PARAMETER);";
    let colors = super::colors_of(std::path::Path::new("a/Transaction.php"), code, &theme);
    let at = |word: &str| {
        let start = code.find(word).unwrap();
        colors.iter().find(|(r, _)| r.start <= start && start < r.end).and_then(|(_, style)| style.color)
    };
    assert!(at("return").is_some(), "the keyword colored: {colors:?}");
    assert_ne!(at("return"), at("getParameter"), "a keyword and a call apart");
    assert!(colors.iter().all(|(r, _)| r.end <= code.len()), "within the piece, its opening tag left out");
}

/// The name looked up is lit where it stands as a word, not inside a
/// longer one.
#[test]
fn the_name_looked_up_is_lit_as_a_word() {
    let mut hits = vec![super::Hit { path: "a.php".into(), line: 1, col: 0, text: "f(self::ID, self::ID_OF, ID)".into(), ranges: Vec::new() }];
    super::light_word(&mut hits, "ID");
    let lit: Vec<Option<&str>> = hits[0].ranges.iter().map(|r| hits[0].text.get(r.clone())).collect();
    assert_eq!(hits[0].ranges, [8..10, 25..27], "{lit:?}");
}

/// A place's code is kept trimmed: its lit name is found in its line
/// of the preview all the same.
#[test]
fn a_place_s_name_is_lit_in_the_preview() {
    crate::grammars::register();
    let dir = std::env::temp_dir().join(format!("ideae-preview-place-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.php");
    std::fs::write(&path, "<?php\nclass A\n{\n    public function f()\n    {\n        return $this->get(self::ID);\n    }\n}\n").unwrap();
    let mut hits = vec![super::Hit { path: "a.php".into(), line: 6, col: 0, text: "return $this->get(self::ID);".into(), ranges: Vec::new() }];
    super::light_word(&mut hits, "ID");
    let theme = gpui_kit::component::highlighter::HighlightTheme::default_dark();
    let preview = super::read_preview(&path, &hits[0], &theme).unwrap();
    let line = &preview.lines[(6 - preview.first) as usize].0;
    assert_eq!(preview.ranges.iter().map(|r| line.get(r.clone())).collect::<Vec<_>>(), [Some("ID")], "in {line:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

use super::{Hit, code_first};

fn hit(path: &str, line: u32, text: &str) -> Hit {
    let start = text.find("cert").unwrap();
    Hit { path: path.into(), line, col: 0, text: text.into(), ranges: vec![start..start + 4] }
}

/// A match in code comes before one in a comment, in its file and
/// among files; a URL's `//` is not a comment's.
#[test]
fn code_comes_before_comments() {
    let hits = vec![
        hit("a.kt", 3, "// the cert of Play"),
        hit("a.kt", 9, "    * cert, baked in"),
        hit("b.kt", 1, "# cert"),
        hit("b.md", 2, "the cert is here"),
        hit("c.kt", 5, "val cert = load()"),
        hit("c.kt", 7, "load() // the cert"),
        hit("d.kt", 2, "    * the cert"),
        hit("d.kt", 4, "url = \"https://x/cert\""),
    ];
    let order: Vec<(String, u32)> = code_first(hits).into_iter().map(|h| (h.path, h.line)).collect();
    let want = [("c.kt", 5), ("c.kt", 7), ("d.kt", 4), ("d.kt", 2), ("a.kt", 3), ("a.kt", 9), ("b.kt", 1), ("b.md", 2)];
    assert_eq!(order, want.map(|(p, l)| (p.to_string(), l)));
}

/// Find in files lists the code first and the tests under it, each file's lines together and in order.
#[test]
fn found_tests_come_after_the_code() {
    let hit = |path: &str, line: u32| super::Hit { path: path.into(), line, col: 0, text: String::new(), ranges: Vec::new() };
    let mut hits = vec![hit("qa/a.php", 5), hit("src/a.php", 1), hit("src/a.php", 9), hit("tests/ATest.php", 2), hit("tests/ATest.php", 4), hit("web/b.ts", 3), hit("web/b.test.ts", 1)];
    // The project's own rules too.
    let code = super::tests_last(&mut hits, &crate::file_kinds::FileKinds::new(&["qa/**".into()], &[]));
    let order: Vec<(String, u32)> = hits.into_iter().map(|h| (h.path, h.line)).collect();
    let want = [("src/a.php", 1), ("src/a.php", 9), ("web/b.ts", 3), ("qa/a.php", 5), ("tests/ATest.php", 2), ("tests/ATest.php", 4), ("web/b.test.ts", 1)];
    assert_eq!(order, want.map(|(p, l)| (p.to_string(), l)));
    assert_eq!(code, 3);
}

/// The places in tests are a section of their own; with Tests off, they are left out of the list, the code's
/// sections as they were.
#[gpui_kit::test]
fn places_in_tests_are_left_out_when_asked(cx: &mut gpui_kit::TestAppContext) {
    use super::{Finder, FinderKind, Hit, Section};
    use gpui_kit::AppContext as _;
    // Settings are the app's: one test at a time changes them, and they are as they were after, failed or not.
    let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    struct Restore(crate::state::Settings);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::state::set_settings(self.0.clone());
        }
    }
    let _restore = Restore(crate::state::settings());
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx);
    });
    let hit = |path: &str| Hit { path: path.into(), line: 1, col: 0, text: "cart()".into(), ranges: Vec::new() };
    let sections = vec![Section::code("Usages".into(), vec![hit("src/a.php"), hit("src/b.php")]), Section::tests("Usages in tests".into(), vec![hit("tests/ATest.php")])];
    let finder = cx.new(|_| Finder::new(FinderKind::Places, std::path::PathBuf::new(), Default::default(), Vec::new(), sections, None, gpui_kit::WeakEntity::new_invalid()));
    let listed = |cx: &mut gpui_kit::TestAppContext| finder.read_with(cx, |f, _| (f.hits.iter().map(|h| h.path.clone()).collect::<Vec<_>>(), f.shown.to_vec()));
    let set = |on: bool| {
        let mut settings = crate::state::settings();
        settings.places_tests = on;
        crate::state::set_settings(settings);
    };
    set(true);
    finder.update(cx, |f, cx| f.query("", cx));
    assert_eq!(listed(cx), (vec!["src/a.php".to_string(), "src/b.php".into(), "tests/ATest.php".into()], vec![2, 1]), "the tests under the code");
    set(false);
    finder.update(cx, |f, cx| f.query("", cx));
    assert_eq!(listed(cx), (vec!["src/a.php".to_string(), "src/b.php".into()], vec![2, 0]));
}
