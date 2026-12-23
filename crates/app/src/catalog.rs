//! The names that the editor suggests.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::component::input::{CompletionProvider, Rope};
use gpui_kit::{App, Task, Window};
use lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse};
use tablero_core::{ColumnInfo, DbObject, TableRef};

const KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "AND",
    "OR",
    "NOT",
    "NULL",
    "IS",
    "IN",
    "LIKE",
    "BETWEEN",
    "EXISTS",
    "JOIN",
    "LEFT JOIN",
    "INNER JOIN",
    "ON",
    "GROUP BY",
    "ORDER BY",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "ASC",
    "DESC",
    "DISTINCT",
    "AS",
    "WITH",
    "UNION",
    "UNION ALL",
    "INSERT INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE",
    "CREATE TABLE",
    "ALTER TABLE",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "COUNT",
    "SUM",
    "AVG",
    "MIN",
    "MAX",
    "COALESCE",
];
const MAX_ITEMS: usize = 50;

#[derive(Default)]
pub struct Catalog {
    pub objects: Vec<DbObject>,
    pub columns: HashMap<TableRef, Vec<ColumnInfo>>,
}

pub type SharedCatalog = Rc<RefCell<Catalog>>;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c| !is_word(c))
        .filter(|word| !word.is_empty())
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
struct Suggestion {
    label: String,
    detail: Option<String>,
    kind: CompletionItemKind,
}

impl Catalog {
    /// The tables that the text names.
    pub fn mentioned(&self, text: &str) -> Vec<TableRef> {
        let words: HashSet<_> = words(text).iter().map(|word| word.to_lowercase()).collect();
        self.objects
            .iter()
            .map(|object| &object.table)
            .filter(|table| words.contains(&table.name.to_lowercase()))
            .cloned()
            .collect()
    }

    /// `u` and `users` both name the table in `FROM users u` and in `FROM users AS u`.
    fn resolve(&self, text: &str, name: &str) -> Option<TableRef> {
        let same = |table: &TableRef, word: &str| table.name.eq_ignore_ascii_case(word);
        let words = words(text);
        let mentioned = self.mentioned(text);
        if let Some(table) = mentioned.iter().find(|table| same(table, name)) {
            return Some(table.clone());
        }
        words.iter().enumerate().find_map(|(index, word)| {
            let table = mentioned.iter().find(|table| same(table, word))?;
            let mut next = words[index + 1..].iter();
            let mut alias = next.next()?;
            if alias.eq_ignore_ascii_case("as") {
                alias = next.next()?;
            }
            alias.eq_ignore_ascii_case(name).then(|| table.clone())
        })
    }

    fn suggest(&self, text: &str, before: &str) -> Vec<Suggestion> {
        // In a comment, Enter must add a line. It must not accept a suggestion.
        let line = before.rsplit('\n').next().unwrap_or(before);
        if line.contains("--") {
            return Vec::new();
        }
        let head = before.trim_end_matches(is_word);
        let prefix = before[head.len()..].to_lowercase();
        let columns = |table: &TableRef| {
            let columns = self.columns.get(table).into_iter().flatten();
            columns.map(|column| Suggestion {
                label: column.name.clone(),
                detail: Some(column.data_type.clone()),
                kind: CompletionItemKind::FIELD,
            })
        };

        let mut found: Vec<Suggestion> = Vec::new();
        if let Some(head) = head.strip_suffix('.') {
            let owner = head.rsplit(|c| !is_word(c)).next().unwrap_or("");
            if let Some(table) = self.resolve(text, owner) {
                found.extend(columns(&table));
            }
            let in_schema = |object: &&DbObject| {
                let schema = object.table.schema.as_deref();
                schema.is_some_and(|schema| schema.eq_ignore_ascii_case(owner))
            };
            found.extend(self.objects.iter().filter(in_schema).map(table_suggestion));
        } else if !prefix.is_empty() {
            found.extend(self.mentioned(text).iter().flat_map(columns));
            found.extend(self.objects.iter().map(table_suggestion));
            found.extend(KEYWORDS.iter().map(|keyword| Suggestion {
                label: keyword.to_string(),
                detail: None,
                kind: CompletionItemKind::KEYWORD,
            }));
        }
        let position = |item: &Suggestion| item.label.to_lowercase().find(&prefix);
        found.retain(|item| position(item).is_some() && item.label.to_lowercase() != prefix);
        // A name that starts with the text comes before a name that contains it.
        found.sort_by_key(|item| position(item) != Some(0));
        let mut seen = HashSet::new();
        found
            .into_iter()
            .filter(|item| seen.insert(item.label.clone()))
            .take(MAX_ITEMS)
            .collect()
    }
}

fn table_suggestion(object: &DbObject) -> Suggestion {
    Suggestion {
        label: object.table.name.clone(),
        detail: object.table.schema.clone(),
        kind: CompletionItemKind::CLASS,
    }
}

pub struct Completions(pub SharedCatalog);

impl CompletionProvider for Completions {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        _: &mut App,
    ) -> Task<gpui_kit::Result<CompletionResponse>> {
        let text = text.to_string();
        let before = text.get(..offset).unwrap_or(&text);
        let items = self.0.borrow().suggest(&text, before);
        let items = items.into_iter().map(|item| CompletionItem {
            label: item.label,
            detail: item.detail,
            kind: Some(item.kind),
            ..Default::default()
        });
        Task::ready(Ok(CompletionResponse::Array(items.collect())))
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text
            .chars()
            .last()
            .is_some_and(|c| is_word(c) || c == '.')
    }
}

#[cfg(test)]
mod tests {
    use tablero_core::ObjectKind;

    use super::*;

    fn catalog() -> Catalog {
        let table = |name| TableRef::new(Some("public"), name);
        let column = |name: &str| ColumnInfo {
            name: name.into(),
            data_type: "text".into(),
            nullable: true,
            default: None,
            primary_key: false,
        };
        Catalog {
            objects: ["users", "orders"]
                .map(|name| DbObject {
                    table: table(name),
                    kind: ObjectKind::Table,
                })
                .to_vec(),
            columns: HashMap::from([
                (table("users"), vec![column("id"), column("email")]),
                (table("orders"), vec![column("total")]),
            ]),
        }
    }

    /// `|` is the position of the cursor.
    fn labels(sql: &str) -> Vec<String> {
        let (before, after) = sql.split_once('|').unwrap();
        let found = catalog().suggest(&format!("{before}{after}"), before);
        found.into_iter().map(|item| item.label).collect()
    }

    #[test]
    fn suggests_nothing_in_a_comment() {
        assert!(labels("-- Late ord|").is_empty());
        assert!(!labels("-- Late\nselect * from ord|").is_empty());
    }

    #[test]
    fn suggests_the_columns_of_an_alias() {
        for sql in [
            "select u.| from users u",
            "select u.| from users AS u",
            "select users.| from users",
        ] {
            assert_eq!(labels(sql), ["id", "email"], "{sql}");
        }
        assert_eq!(labels("select u.em| from public.users u"), ["email"]);
        assert!(labels("select x.| from users u").is_empty());
    }

    #[test]
    fn suggests_tables_columns_and_keywords() {
        assert_eq!(labels("select * from public.|"), ["users", "orders"]);
        assert_eq!(labels("select * from us|")[0], "users");
        assert!(labels("select ema| from users").contains(&"email".into()));
        assert!(!labels("select ema| from orders").contains(&"email".into()));
        assert_eq!(labels("sel|"), ["SELECT"]);
        assert!(labels("select |").is_empty());
    }
}
