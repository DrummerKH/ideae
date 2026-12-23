//! Whatever cuts or measures text, run at every position of a text in many
//! scripts: a byte offset inside a character ends the app.

use std::path::Path;

use gpui_kit::component::Rope;

use super::editing::{plain_parent, toggle_comment_lines};
use super::places::{markdown_link_at, text_before};
use super::hierarchy;
use super::outline::outline;
use crate::{db, digest, edit, naming, said};

const TEXT: &str = "Привет, мир — «слово» 你好世界 こんにちは 🎉👍🏽 é e\u{301} مرحبا\n\
    \tfn main() { let ñ = \"строка 🎉\"; } // комментарий — ещё\n\
    # заголовок [ссылка](файл.md) и [🎉](путь/図.md#якорь) текст\n\
    // region Область «один»\n\
    select 'стр\\'ока', `поле` from таблица where имя = :параметр; -- конец\n\
    -- endregion\n\
    \n\
    \u{a0}конец 🎉";

fn places(text: &str) -> Vec<usize> {
    text.char_indices().map(|(at, _)| at).chain([text.len()]).collect()
}

fn whole(text: &str, range: &std::ops::Range<usize>) {
    assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end), "{range:?}");
}

#[test]
fn selections_and_line_edits() {
    let all = places(TEXT);
    for &at in &all {
        let mut range = at..at;
        for _ in 0..4 {
            range = plain_parent(TEXT, range);
            whole(TEXT, &range);
        }
        if let Some(word) = edit::word_at(TEXT, at) {
            whole(TEXT, &word);
        }
        for path in ["a.rs", "a.sql", "a.py", "a.html"] {
            toggle_comment_lines(Path::new(path), TEXT, at..at);
        }
        let _ = edit::next_occurrence(TEXT, "🎉", at, 0);
        let _ = edit::rewrite(TEXT, &TEXT.replace("слово", "дело 🎉"), at);
    }
    for (i, &from) in all.iter().enumerate().step_by(3) {
        for &to in all[i..].iter().step_by(7) {
            let selection = from..to;
            edit::delete_lines(TEXT, selection.clone());
            edit::duplicate(TEXT, selection.clone());
            let _ = edit::move_lines(TEXT, selection.clone(), true);
            let _ = edit::move_lines(TEXT, selection.clone(), false);
            let _ = edit::join_lines(TEXT, selection.clone());
            let _ = edit::toggle_case(TEXT, selection.clone());
            toggle_comment_lines(Path::new("a.rs"), TEXT, selection);
        }
    }
}

#[test]
fn what_is_read_before_a_word_starts_at_a_letter() {
    let rope = Rope::from(TEXT);
    for at in places(TEXT) {
        for bytes in [1, 2, 3, 5, 64] {
            let before = text_before(&rope, at, bytes);
            assert!(TEXT[..at].ends_with(&before));
        }
    }
}

#[test]
fn links_and_structure() {
    for line in TEXT.lines() {
        for at in 0..=line.len() {
            if let Some((bytes, _)) = markdown_link_at(line, at) {
                whole(line, &bytes);
            }
        }
    }
    crate::grammars::register();
    for end in places(TEXT).into_iter().step_by(4) {
        for path in ["a.md", "a.sql", "a.rs", "a.py", "a.ts", "a.yaml", "a.html", "a.txt"] {
            outline(Path::new(path), &TEXT[..end]);
        }
    }
}

#[test]
fn statements_and_names() {
    let schema = db::schema::Schema::default();
    let all = places(TEXT);
    for &end in &all {
        let head = &TEXT[..end];
        for range in db::statement::split(head) {
            whole(head, &range);
            db::statement::top_words(&head[range]);
        }
        db::statement::parameters(head);
        db::statement::with_parameters(head, db::config::Driver::MySql, |_| Some("значение 🎉".into()));
        db::schema::suggest(&schema, head, TEXT);
        let _ = db::schema::name_at(Some(&schema), TEXT, end);
        // What an agent asks to run, and a value told to it, of any script, cut anywhere.
        let _ = db::for_agents::reading_statement(head, db::config::Driver::Postgres);
        let _ = db::for_agents::cell_text(head);
        let _ = (db::for_agents::reading_statement(head, db::config::Driver::MySql), db::for_agents::select_items(head), db::for_agents::counts(head));
        let _ = (db::for_agents::whole_word_replaced(head, "é1", "…"), db::for_agents::ipv4_replaced(&format!("{head}10.0.0.1")));
        let _ = db::mask::Masker::new(b"k", &[]).text(&format!("name:{head}"));
    }
    let statements = db::statement::split(TEXT);
    for at in all {
        if let Some(range) = db::statement::at(TEXT, &statements, at) {
            whole(TEXT, &range);
        }
    }
}

#[test]
fn a_reviewer_is_told_a_diff_cut_where_its_text_allows() {
    for end in places(TEXT) {
        let head = &TEXT[..end];
        for most in [0, 1, 3, 17, 200] {
            let (told, cut) = super::reviewer::diff_told(head, most);
            assert!(head.starts_with(told) && told.chars().count() <= most.max(head.chars().count() * usize::from(!cut)));
        }
    }
}

#[test]
fn names_and_what_is_shown_short() {
    for end in places(TEXT) {
        let head = &TEXT[..end];
        naming::branch_name(head);
        naming::preview(&format!("DEV-1 {head}"), "{key}-{slug}");
        for max in [1, 2, 5, 40] {
            said::cap(head, max);
            said::lead(head, max);
        }
        for most in [0, 1, 2, 5, 40, 10_000] {
            let shown = ideae_core::text::ellipsized(head, most);
            let n = head.chars().count();
            if n <= most {
                assert_eq!(shown, head);
            } else {
                assert!(shown.ends_with('…') && head.starts_with(shown.trim_end_matches('…')) && shown.chars().count() == most + 1);
            }
        }
    }
    let long = "ё".repeat(100);
    assert!(naming::branch_name(&long).is_ascii());
}

#[test]
fn tickets_read_out_of_any_text() {
    use crate::integrations::{Integration, Kind, tickets};
    let jira = Integration {
        id: "acme".into(),
        kind: Kind::Jira,
        name: "Acme".into(),
        base: "https://example.atlassian.net".into(),
        keys: vec!["DEV".into()],
        from: crate::layers::Layer::Global,
        account: String::new(),
        connected: false,
        agent_read: false,
    };
    let all = [jira];
    for end in places(TEXT) {
        let head = &TEXT[..end];
        let with_key = format!("{head} DEV-12 {head} https://example.atlassian.net/browse/DEV-3?ü={head}");
        tickets::keys_in(&with_key);
        tickets::links_in(&with_key);
        tickets::ticket_in(&with_key, &all);
        tickets::key_at_start(head);
        crate::sidebar::tickets::without_key(&format!("DEV-12 {head}"));
        crate::sidebar::tickets::without_key(head);
        crate::sidebar::tickets::opening_lines(head, 3);
        if let Some(linked) = tickets::link_keys(&with_key, &all) {
            assert!(linked.contains("[DEV-12](https://example.atlassian.net/browse/DEV-12)"));
        }
        crate::deep_link::parse(&format!("ticket {head}"));
    }
}

#[test]
fn matches_in_any_case_are_of_the_text_itself() {
    use gpui_kit::component::label::folded_matches;
    // Lowercased, these change their length in bytes.
    assert_eq!(folded_matches("İi", "i", false), [2..3]);
    assert_eq!(folded_matches("\u{212a}elvin", "k", true), [0..3]);
    assert_eq!(folded_matches("ПРИВЕТ привет", "привет", false), [0..12, 13..25]);
    for query in ["и", "Е", "世", "🎉", "é", "e\u{301}", "ß", "İ"] {
        for prefix in [false, true] {
            for range in folded_matches(TEXT, query, prefix) {
                whole(TEXT, &range);
            }
        }
    }
    for at in places(TEXT) {
        let (head, tail) = TEXT.split_at(at);
        for range in folded_matches(tail, "о", false).into_iter().chain(folded_matches(head, "е", false)) {
            assert!(range.end <= tail.len().max(head.len()));
        }
    }
}

#[test]
fn a_search_s_piece_is_cut_at_characters() {
    use crate::found::{Fields, piece, words};
    let long = TEXT.repeat(4);
    for (at, c) in long.char_indices() {
        let word = c.to_string();
        let Some(found) = piece(&long, &word) else { continue };
        assert!(!found.contains('\n'), "on one line: {at}");
        let fields = Fields::new().with("title", "x").with("prompt", long.as_str());
        if let Some(hit) = fields.hit(&words(&word), &["title"]) {
            for range in &hit.marks {
                whole(&hit.piece, range);
            }
        }
    }
    assert_eq!(piece("ПРИВЕТ мир", "привет").as_deref(), Some("ПРИВЕТ мир"));
    assert_eq!(piece("İstanbul", "i̇").is_some(), piece("İstanbul", "i̇").is_some());
}

#[test]
fn output_for_an_agent() {
    // Long lines in any script, errors among them: each cut at a character.
    let long = TEXT.replace('\n', " ").repeat(8);
    let output = format!("{long}\nerror: {long}\n  --> {long}\n\n{long}\n");
    for most in [1, 5, 20, 80] {
        let digest = digest::for_agent(&output, most);
        assert!(digest.contains('…'), "a long line is cut");
    }
    // Held to a number of bytes: cut between characters at every size.
    for most in (1..TEXT.len()).step_by(7) {
        let _ = digest::within(TEXT.repeat(3), most);
    }
}

#[test]
fn a_terminal_title_loses_its_turning_mark_only() {
    use super::git_ui::{short_title, title_text};
    assert_eq!(title_text("✳ Fixing the build"), "Fixing the build");
    assert_eq!(title_text("⠋ Working"), "Working");
    assert_eq!(title_text("~/src/ideae"), "~/src/ideae");
    assert_eq!(title_text("[1] vim"), "[1] vim");
    assert_eq!(title_text("Привет ✳"), "Привет ✳");
    assert_eq!(title_text("🎉👍🏽"), "");
    for at in places(TEXT) {
        let rest = title_text(&TEXT[at..]);
        assert!(TEXT.ends_with(rest));
        let _ = short_title(rest);
    }
}

#[test]
fn a_language_server_s_log_cuts_long_lines_at_a_character() {
    // Cut at every length of the text: each line kept whole up to a character.
    for at in places(TEXT) {
        let log = crate::lsp_log::ServerLog::default();
        let mut line = TEXT.replace('\n', " ").repeat(400);
        line.push_str(TEXT.get(..at).unwrap_or_default());
        log.add(&line);
        for kept in log.since(0).lines {
            assert!(kept.chars().count() < line.chars().count() + 16);
        }
    }
}

#[test]
fn a_type_s_head_and_its_name() {
    // A head read from every column of every line, of any script.
    let lines: Vec<&str> = TEXT.lines().collect();
    for (line, text) in lines.iter().enumerate() {
        for col in 0..=text.chars().count() as u32 + 1 {
            for python in [false, true] {
                let _ = hierarchy::parent_names(&lines, (line as u32, col), lines.len() as u32, python, true);
            }
        }
    }
    let head = ["class Ёж🎉 extends Базовый implements 名前, \\Пр\\Имя {"];
    let names = hierarchy::parent_names(&head, (0, 8), 0, false, true);
    assert_eq!(names, [("Базовый".into(), 0, 18), ("名前".into(), 0, 37), ("\\Пр\\Имя".into(), 0, 45)]);
    for word in ["мир", "🎉", "e\u{301}", "世界", "Привет", "ещё", "конец"] {
        if let Some(col) = hierarchy::column_of_word(TEXT, word) {
            let there: String = TEXT.chars().skip(col as usize).take(word.chars().count()).collect();
            assert_eq!(there, word, "the column is the word's, in characters");
        }
    }
}

#[test]
fn a_file_link_of_any_name() {
    // A link's path cut at every place of a text in many scripts, with a line or not.
    for at in places(TEXT) {
        let (head, tail) = TEXT.split_at(at);
        for url in [format!("file:///{head}"), format!("file:///{tail}:12"), format!("file:///{head}:3:{tail}"), format!("file:///{tail}#L{head}")] {
            let _ = crate::deep_link::file_url_target(&url);
        }
    }
}

#[test]
fn a_review_thread_s_first_words_at_its_line_s_end() {
    for at in places(TEXT) {
        let thread = crate::pr::Thread { comments: vec![("ревьюер".into(), TEXT[at..].to_string())], ..Default::default() };
        let shown = super::pr::thread_summary(&thread);
        assert!(shown.chars().count() <= "💬 ревьюер: ".chars().count() + 61, "{shown}");
    }
}

#[test]
fn insights_cut_errors_rules_and_addresses_at_a_character() {
    for at in places(TEXT) {
        let (head, tail) = TEXT.split_at(at);
        let output = format!("{head}\nerror: {}{tail}", TEXT.repeat(4));
        assert!(crate::insights::events::error_line(&output).chars().count() <= 160);
        let _ = crate::insights::allow::allow_rule("WebFetch", Some(&format!("https://{head}/{tail}")));
        let _ = crate::insights::allow::allow_rule("Bash", Some(&format!("$ {tail} {head}")));
        let _ = crate::insights::allow::changed_lines(head, tail);
    }
}

#[test]
fn a_prompt_said_again_made_a_snippet_a_skill_a_name() {
    // Every prefix and suffix of a text in many scripts, with code, paths and `$` cut anywhere.
    let text = format!("{TEXT} `код` src/путь.rs #12 $1 $ ```блок 🎉``` 42,5");
    for at in places(&text) {
        let (head, tail) = text.split_at(at);
        for part in [head, tail] {
            let template = crate::prompts::template_of(part);
            let _ = crate::prompts::fill(&template, &[(1, "мир 🎉".into()), (2, String::new())]);
            let _ = crate::prompts::placeholders(part);
            let _ = crate::prompts::kind_of(part);
            assert!(crate::prompts::name_of(part).chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
            let _ = crate::prompts::skill_md("x", part);
        }
    }
}

#[test]
fn a_page_s_tab_is_found_by_any_address() {
    let all = places(TEXT);
    for &at in &all {
        let (head, tail) = (TEXT.get(..at).unwrap(), TEXT.get(at..).unwrap());
        let asked = format!("https://пример.рф/{head}");
        crate::browser::same_page(&format!("{asked}#{tail}"), &asked);
        crate::browser::same_page(&format!("https://пример.рф/{tail}/"), &asked);
        crate::browser::same_page(&asked, &format!("https://пример.рф/{tail}?{head}#🎉"));
    }
    assert!(crate::browser::same_page("https://пример.рф/страница/файлы", "https://пример.рф/страница#якорь"));
}

#[test]
fn a_skill_named_in_how_to_review() {
    use crate::workspace::named_skill;
    for end in places(TEXT) {
        let cut = TEXT.get(..end).unwrap();
        for setting in [format!("skill:{cut}"), format!("Skill: {cut}, then"), cut.to_string()] {
            if let Some((name, more)) = named_skill(&setting) {
                assert!(setting.contains(name) && setting.contains(more), "{setting:?}");
            }
        }
    }
    assert_eq!(named_skill("skill:ревью-кода\u{a0}только бэкенд"), Some(("ревью-кода", "только бэкенд")));
    assert_eq!(named_skill("Skıll:x"), None, "not the word");
    assert_eq!(named_skill("ski🎉"), None);
}

#[test]
fn a_plan_s_steps_of_any_text() {
    for end in places(TEXT) {
        let head = &TEXT[..end];
        let numbered = format!("1. {head}\n2. {head}\n## 1. {head}\n## 2. {head}\n");
        if let Some(plan) = ideae_core::plan::of_markdown(&numbered) {
            assert!(plan.iter().all(|(step, _)| step.chars().count() <= 200));
        }
        let todos = serde_json::json!({ "todos": [{ "content": head.repeat(4), "status": head }] });
        let _ = ideae_core::plan::of_value(&todos);
    }
}

#[test]
fn places_lit_and_colored_in_any_text() {
    crate::grammars::register();
    let theme = gpui_kit::component::highlighter::HighlightTheme::default_dark();
    for path in ["a.php", "a.rs", "a.feature", "a.txt"] {
        for (range, _) in crate::finder::colors_of(Path::new(path), TEXT, &theme) {
            whole(TEXT, &range);
        }
    }
    for word in ["слово", "🎉", "e\u{301}", "ñ", "a", "конец"] {
        let mut hits = vec![crate::finder::Hit { path: "a.rs".into(), line: 1, col: 0, text: TEXT.into(), ranges: Vec::new() }];
        crate::finder::light_word(&mut hits, word);
        for range in &hits[0].ranges {
            whole(TEXT, range);
        }
    }
    assert!(!crate::file_kinds::is_test_path(TEXT));
    assert!(!crate::file_kinds::is_translation_path(TEXT));
    for path in [TEXT.to_string(), format!("lang/{TEXT}"), format!("{TEXT}.lproj/a"), format!("values-{TEXT}/strings{TEXT}.xml"), format!("a_{TEXT}.properties"), format!("a.{TEXT}.resx")] {
        let _ = crate::file_kinds::FileKinds::new(&[TEXT.into(), "**/*.t".into()], &[TEXT.into()]).kind(&path);
    }
}

/// A server's UTF-16 columns of a reference, after an emoji and in a trimmed line: the place is the
/// name's characters, and at every column the range is whole.
#[test]
fn a_place_s_range_counted_in_utf16() {
    let dir = std::env::temp_dir().join(format!("ideae-utf16-place-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.ts");
    std::fs::write(&file, "x\n    const 🎉 = \"é\"; слово(🎉);\n").unwrap();
    let uri = crate::lsp::path_to_uri(&file);
    let columns = crate::lsp_columns::Columns::default();
    columns.agree(&serde_json::json!({}));
    // `слово` starts after `    const 🎉 = "é"; `: 19 characters, 20 UTF-16 units.
    let mut answer = serde_json::json!([{ "uri": uri, "range": { "start": { "line": 1, "character": 20 }, "end": { "line": 1, "character": 25 } } }]);
    columns.from_server(&uri, "textDocument/references", &mut answer);
    let location: Vec<lsp_types::Location> = serde_json::from_value(answer).unwrap();
    let mut texts = super::places::TextCache { texts: Default::default() };
    let hit = texts.hit(&dir, &location[0]).unwrap();
    assert_eq!(hit.ranges.iter().map(|r| hit.text.get(r.clone())).collect::<Vec<_>>(), [Some("слово")]);
    let _ = std::fs::remove_dir_all(&dir);
    for line in TEXT.lines() {
        let n = line.chars().count() as u32 + 2;
        for from in 0..n {
            for to in [from, from + 1, from + 3, u32::MAX] {
                let (text, ranges) = super::places::place_in_line(line, from..to);
                for range in &ranges {
                    whole(&text, range);
                }
            }
        }
    }
}

#[test]
fn personal_data_masked_in_any_text() {
    let m = db::mask::Masker::new(b"k", &db::mask::columns_of(db::config::Driver::Postgres, None));
    let _ = (m.whole(TEXT), m.text(TEXT), m.masks_column(TEXT, Some(&db::backend::ColumnSource { database: None, table: TEXT.into(), column: "имя_e\u{301}".into() })), m.names_a_person(TEXT), m.statement(TEXT, db::config::Driver::MySql), m.error(TEXT));
    for at in places(TEXT) {
        let (before, after) = (TEXT.get(..at).unwrap_or(""), TEXT.get(at..).unwrap_or(""));
        for shape in ["ann@example.com", "LT12 1000 0111 0100 1000", "4111 1111 1111 1111", "@", "LT12 ", "4111-", "{\"email\": ", "\"name\":\"Ann", "<Nm>Ann", "</Nm>", "<", "name=Ann", "name = '"] {
            let told = m.text(&format!("{before}{shape}{after}"));
            if shape.contains('.') {
                assert!(!told.contains("ann@example.com"), "{told}");
            }
            // A key is whole after a space, outside a string of the text (after a letter `name=` is another key).
            let apart = before.is_empty() || (before.ends_with([' ', '\n']) && before.matches('"').count() % 2 == 0);
            if shape.contains("Ann") && (shape.starts_with('<') || apart) {
                assert!(!told.contains("Ann"), "{shape}: {told}");
            }
        }
    }
}

/// The gutter's marks of what changed: a line of any text changed, added or
/// taken away at every place, each mark over whole characters.
#[test]
fn change_marks_over_whole_characters() {
    for at in places(TEXT) {
        let now = format!("{}\nновая 🎉\n{}", &TEXT[..at], &TEXT[at..]);
        let (strip, ruler) = super::file::change_decorations(&Rope::from(now.as_str()), &edit::change_runs(TEXT, &now));
        assert!(!strip.is_empty());
        for mark in strip.iter().map(|m| m.range()).chain(ruler.iter().map(|m| m.range())) {
            whole(&now, mark);
        }
        let gone = format!("{}{}", &TEXT[..at], TEXT[at..].split_once('\n').map_or("", |(_, rest)| rest));
        let (strip, _) = super::file::change_decorations(&Rope::from(gone.as_str()), &edit::change_runs(TEXT, &gone));
        for mark in strip.iter().map(|m| m.range()) {
            whole(&gone, mark);
        }
    }
}

/// A KeePass reference is cut at its `#`s: a file and an entry named in any script, a `#` cut in at each place of
/// them, come back whole.
#[test]
fn a_keepass_reference_in_any_script() {
    for at in places(TEXT) {
        let (before, after) = TEXT.split_at(at);
        let k = db::secret_ref::Kdbx { file: format!("/секреты/{}#{}.kdbx", before.replace('\n', " "), "файл").into(), entry: format!("Группа/{}", after.replace('\n', " ").trim().trim_matches('/')) };
        let reference = k.reference();
        let back = db::secret_ref::Kdbx::parse(&reference).expect("parsed");
        assert_eq!(back.file, k.file, "{reference}");
        assert_eq!(back.entry, k.entry.trim().trim_matches('/'), "{reference}");
    }
}

#[test]
fn a_chat_s_text() {
    for at in places(TEXT) {
        let (before, after) = TEXT.split_at(at);
        let query: String = after.chars().take(2).flat_map(char::to_lowercase).collect();
        super::chat::cut_all(before, &query);
        super::chat::cut_all(after, &query);
        super::chat::cut_all(&before.repeat(8), &query);
    }
}
