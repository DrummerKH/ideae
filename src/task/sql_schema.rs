//! What a `.sql` file's editor offers as it is typed, from the schema of its
//! database, and the statement that reads a table.

use std::{cell::RefCell, collections::HashMap, rc::Weak as RcWeak};

use super::*;
use crate::db::{
    schema::{self, Schema, SuggestionKind},
    statement,
};

/// The schema a file's session read; the editor's completions look at it.
pub(super) type SharedSchema = Rc<RefCell<Option<Arc<Schema>>>>;

thread_local! {
    /// By file: the provider is made before the file's view, and again when
    /// language servers stop, and both have to find the same schema.
    static SCHEMAS: RefCell<HashMap<PathBuf, RcWeak<RefCell<Option<Arc<Schema>>>>>> = RefCell::default();
}

pub(super) fn shared_schema(path: &std::path::Path) -> SharedSchema {
    SCHEMAS.with(|all| {
        let mut all = all.borrow_mut();
        all.retain(|_, schema| schema.strong_count() > 0);
        if let Some(schema) = all.get(path).and_then(RcWeak::upgrade) {
            return schema;
        }
        let schema: SharedSchema = Rc::default();
        all.insert(path.to_path_buf(), Rc::downgrade(&schema));
        schema
    })
}

/// What a `.sql` file's editor completes with; none for any other file.
pub(super) fn completions(path: &std::path::Path) -> Option<Rc<dyn CompletionProvider>> {
    super::sql::is_sql(path).then(|| Rc::new(SqlCompletions { schema: shared_schema(path) }) as Rc<dyn CompletionProvider>)
}

struct SqlCompletions {
    schema: SharedSchema,
}

/// The items for the statement around `offset`.
fn items(schema: &Schema, text: &Rope, offset: usize) -> Vec<lsp_types::CompletionItem> {
    use lsp_types::{CompletionItem, CompletionItemKind, CompletionTextEdit, Range, TextEdit};
    let whole = text.to_string();
    let Some(head) = whole.get(..offset) else { return Vec::new() };
    let statements = statement::split(&whole);
    let around = statements.iter().find(|s| s.start <= offset && offset <= s.end).cloned().unwrap_or(offset..offset);
    let before = &whole[around.start..offset];
    let statement_text = &whole[around.clone()];
    let typed = head.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$').map(char::len_utf8).sum::<usize>();
    let edit_range = Range { start: text.offset_to_position(offset - typed), end: text.offset_to_position(offset) };
    schema::suggest(schema, before, statement_text)
        .into_iter()
        .enumerate()
        .map(|(ix, s)| CompletionItem {
            kind: Some(match s.kind {
                SuggestionKind::Join => CompletionItemKind::REFERENCE,
                SuggestionKind::Function => CompletionItemKind::FUNCTION,
                SuggestionKind::Column => CompletionItemKind::FIELD,
                SuggestionKind::Table => CompletionItemKind::CLASS,
                SuggestionKind::Keyword => CompletionItemKind::KEYWORD,
            }),
            detail: Some(s.detail),
            sort_text: Some(format!("{ix:05}")),
            filter_text: Some(s.text.clone()),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit { range: edit_range, new_text: s.text.clone() })),
            label: s.text,
            ..Default::default()
        })
        .collect()
}

impl CompletionProvider for SqlCompletions {
    fn completions(&self, text: &Rope, offset: usize, _: lsp_types::CompletionContext, _: &mut Window, cx: &mut App) -> Task<anyhow::Result<lsp_types::CompletionResponse>> {
        let Some(schema) = self.schema.borrow().clone() else {
            return Task::ready(Ok(lsp_types::CompletionResponse::Array(Vec::new())));
        };
        let text = text.clone();
        cx.background_spawn(async move { Ok(lsp_types::CompletionResponse::Array(items(&schema, &text, offset))) })
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        let Some(last) = new_text.chars().last() else { return false };
        self.schema.borrow().is_some() && crate::state::with_settings(|s| s.complete_as_typed) && (last.is_alphanumeric() || last == '_' || last == '.')
    }
}

/// What reads a table, or a Redis key's value by its type.
pub(super) fn whole_table(driver: crate::db::config::Driver, name: &str, kind: &str) -> String {
    if driver != crate::db::config::Driver::Redis {
        return format!("SELECT * FROM {}", driver.quoted(name));
    }
    let key = crate::db::redis_keys::quoted(&crate::db::redis_keys::raw(name));
    match kind {
        "hash" => format!("HGETALL {key}"),
        "list" => format!("LRANGE {key} 0 499"),
        "set" => format!("SSCAN {key} 0 COUNT 500"),
        "zset" => format!("ZRANGE {key} 0 499 WITHSCORES"),
        "stream" => format!("XRANGE {key} - + COUNT 500"),
        _ => format!("GET {key}"),
    }
}

impl FileView {
    /// What shows a table's rows, or a Redis key's value by its type.
    pub(super) fn table_data_statement(&self, name: &str) -> String {
        use crate::db::config::{self, Driver};
        let sql = self.sql.as_ref();
        let driver = sql.and_then(|s| s.connection_id()).and_then(|id| config::find(id)).map_or(Driver::MySql, |c| c.driver);
        if driver != Driver::Redis {
            return format!("SELECT * FROM {} LIMIT 500", driver.quoted(name));
        }
        let kind = sql.and_then(|s| s.schema.borrow().as_ref().and_then(|schema| schema.table(name).and_then(|t| t.columns.first().map(|c| c.kind.clone())))).unwrap_or_default();
        whole_table(driver, name, &kind)
    }
}
