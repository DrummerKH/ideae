//! What a search finds by its words, field by field: a thing is found when
//! each word is in one of its fields (its title, note, prompt, links…), and
//! a row shows where a word was found that the row does not show already,
//! with the text around it. The archived tasks' list and the sidebar's
//! search find so.

use std::ops::Range;

use gpui_kit::component::label::folded_matches;

/// Characters of a found piece before the word, at most; the rest after it.
const BEFORE: usize = 40;
const PIECE: usize = 160;

/// A thing's text by fields, each with its name as a row would say it.
#[derive(Clone, Default, Debug)]
pub struct Fields(Vec<Field>);

#[derive(Clone, Debug)]
struct Field {
    name: &'static str,
    text: String,
    lower: String,
}

/// Where a word was found: the field's name, a piece of its text on one
/// line, and the words' places in that piece.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub field: &'static str,
    pub piece: String,
    pub marks: Vec<Range<usize>>,
}

/// A search's words, as they are matched.
pub fn words(query: &str) -> Vec<String> {
    query.to_lowercase().split_whitespace().map(str::to_string).collect()
}

impl Fields {
    pub fn new() -> Self {
        Self::default()
    }

    /// A field; an empty one is left out.
    pub fn add(&mut self, name: &'static str, text: impl Into<String>) -> &mut Self {
        let text = text.into();
        if !text.trim().is_empty() {
            let lower = text.to_lowercase();
            self.0.push(Field { name, text, lower });
        }
        self
    }

    pub fn with(mut self, name: &'static str, text: impl Into<String>) -> Self {
        self.add(name, text);
        self
    }

    /// Each word in one field or another; no words, everything.
    pub fn matches(&self, words: &[String]) -> bool {
        words.iter().all(|w| self.0.iter().any(|f| f.lower.contains(w.as_str())))
    }

    /// Where the first word was found that none of the fields `shown`
    /// has: what a row that shows those must tell of why it is there.
    /// None when the row shows every word already, or a word is nowhere.
    pub fn hit(&self, words: &[String], shown: &[&str]) -> Option<Hit> {
        let word = words.iter().find(|w| !self.0.iter().any(|f| shown.contains(&f.name) && f.lower.contains(w.as_str())))?;
        let field = self.0.iter().find(|f| !shown.contains(&f.name) && f.lower.contains(word.as_str()))?;
        let piece = piece(&field.text, word)?;
        let marks = words.iter().flat_map(|w| folded_matches(&piece, w, false)).collect();
        Some(Hit { field: field.name, piece, marks })
    }
}

/// The text around the first place of `word` in `text`, on one line: its
/// line breaks and runs of spaces made one space, `…` where it is cut.
pub fn piece(text: &str, word: &str) -> Option<String> {
    let at = folded_matches(text, word, false).into_iter().next()?;
    let before: Vec<char> = text.get(..at.start)?.chars().rev().take(BEFORE + 1).collect();
    let cut_before = before.len() > BEFORE;
    let head: String = before.into_iter().take(BEFORE).collect::<Vec<_>>().into_iter().rev().collect();
    let rest = text.get(at.start..)?;
    let room = PIECE.saturating_sub(head.chars().count());
    let tail: String = rest.chars().take(room).collect();
    let cut_after = rest.chars().nth(room).is_some();
    let mut piece = String::new();
    if cut_before {
        piece.push('…');
    }
    let mut space = false;
    for c in head.chars().chain(tail.chars()) {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if space && !piece.is_empty() && !piece.ends_with('…') {
            piece.push(' ');
        }
        space = false;
        piece.push(c);
    }
    if cut_after {
        piece.push('…');
    }
    Some(piece)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Fields {
        Fields::new().with("title", "Fix SEPA timeout").with("note", "Acme, Jane <jane@acme.example>\n#support").with("prompt", "Письмо клиента:\n\nПлатёж завис на три дня, ошибка E-4012 в логах.")
    }

    #[test]
    fn each_word_in_a_field_of_its_own() {
        let f = fields();
        assert!(f.matches(&words("sepa ACME")));
        assert!(f.matches(&words("#support завис")));
        assert!(!f.matches(&words("sepa globex")));
        assert!(f.matches(&[]));
    }

    #[test]
    fn a_row_tells_where_a_word_it_does_not_show_was_found() {
        let f = fields();
        assert_eq!(f.hit(&words("sepa"), &["title"]), None);
        let hit = f.hit(&words("sepa e-4012"), &["title"]).unwrap();
        assert_eq!(hit.field, "prompt");
        assert_eq!(hit.piece, "…иента: Платёж завис на три дня, ошибка E-4012 в логах.", "cut a little before the word");
        assert_eq!(hit.marks.iter().map(|r| &hit.piece[r.clone()]).collect::<Vec<_>>(), ["E-4012"]);
        assert_eq!(f.hit(&words("jane"), &["title"]).unwrap().field, "note");
    }

    #[test]
    fn a_long_text_is_cut_around_the_word() {
        let text = format!("{} needle {}", "а".repeat(300), "б".repeat(300));
        let piece = piece(&text, "NEEDLE").unwrap();
        assert!(piece.starts_with('…') && piece.ends_with('…'));
        assert!(piece.contains("needle"));
        assert!(piece.chars().count() <= PIECE + 2);
    }
}
