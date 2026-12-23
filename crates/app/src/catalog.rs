//! The names that the editor suggests.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::component::input::{CompletionProvider, Rope};
use gpui_kit::{App, Task, Window};
use lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse};
use rowbook_core::{ColumnInfo, DbObject, Dialect, TableRef, sql::ends_in_comment_or_text};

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

    /// `true` if the next word can be an alias, for example after `FROM users`.
    fn names_alias(&self, head: &str) -> bool {
        let last = head.trim_end().rsplit(|c| !is_word(c)).next().unwrap_or("");
        head.ends_with(char::is_whitespace)
            && (last.eq_ignore_ascii_case("as") || !self.mentioned(last).is_empty())
    }

    fn suggest(&self, text: &str, before: &str) -> Vec<Suggestion> {
        const MIN_KEYWORD: usize = 3;
        let head = before.trim_end_matches(is_word);
        let prefix = before[head.len()..].to_lowercase();
        // Enter accepts a suggestion, so a suggestion here replaces the alias of the user.
        let is_alias = self.names_alias(head);
        if is_alias && prefix.len() < MIN_KEYWORD {
            return Vec::new();
        }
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
            if !is_alias {
                found.extend(self.mentioned(text).iter().flat_map(columns));
                found.extend(self.objects.iter().map(table_suggestion));
            }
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

/// The text that replaces the word, if it is different from the name. The server can contain a name
/// with SQL in it, so a name that is not plain needs quotes.
fn insert_text(item: &Suggestion, dialect: Dialect) -> Option<String> {
    let mut chars = item.label.chars();
    let is_plain = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    let is_reserved = KEYWORDS.contains(&item.label.to_uppercase().as_str());
    // PostgreSQL changes a name without quotes to lowercase. The other databases accept each case.
    let is_mixed = dialect != Dialect::Postgres
        && item.label.starts_with(|c: char| c.is_ascii_alphabetic())
        && item
            .label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    let is_name = item.kind != CompletionItemKind::KEYWORD;
    (is_name && (is_reserved || !(is_plain || is_mixed))).then(|| dialect.quote_ident(&item.label))
}

fn table_suggestion(object: &DbObject) -> Suggestion {
    Suggestion {
        label: object.table.name.clone(),
        detail: object.table.schema.clone(),
        kind: CompletionItemKind::CLASS,
    }
}

pub struct Completions(pub SharedCatalog, pub Dialect);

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
        // In a comment, Enter must add a line. It must not accept a suggestion.
        if ends_in_comment_or_text(before, self.1) {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        }
        let items = self.0.borrow().suggest(&text, before);
        let items = items.into_iter().map(|item| CompletionItem {
            insert_text: insert_text(&item, self.1),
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
    use rowbook_core::ObjectKind;

    use super::*;

    fn catalog() -> Catalog {
        let table = |name| TableRef::new(Some("public"), name);
        let column = |name: &str| ColumnInfo {
            name: name.into(),
            data_type: "text".into(),
            nullable: true,
            default: None,
            primary_key: None,
            generated: false,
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
    fn a_name_that_is_not_plain_gets_quotes() {
        let inserted = |label: &str, dialect| {
            let item = Suggestion {
                label: label.into(),
                detail: None,
                kind: CompletionItemKind::CLASS,
            };
            insert_text(&item, dialect)
        };
        assert_eq!(inserted("users_2", Dialect::Postgres), None);
        assert_eq!(inserted("Users", Dialect::Postgres).unwrap(), "\"Users\"");
        assert_eq!(inserted("Users", Dialect::Sqlite), None);
        assert_eq!(inserted("order by", Dialect::MySql).unwrap(), "`order by`");
        assert_eq!(inserted("end", Dialect::Postgres).unwrap(), "\"end\"");
        assert_eq!(
            inserted("a; select 1 --", Dialect::Postgres).unwrap(),
            "\"a; select 1 --\""
        );
    }

    #[test]
    fn suggests_tables_columns_and_keywords() {
        assert_eq!(labels("select * from public.|"), ["users", "orders"]);
        assert_eq!(labels("select * from us|")[0], "users");
        assert!(labels("select ema| from users").contains(&"email".into()));
        assert!(!labels("select ema| from orders").contains(&"email".into()));
        assert_eq!(labels("sel|"), ["SELECT"]);
        assert!(labels("select * from orders o|").is_empty());
        assert!(labels("select total as o|").is_empty());
        assert_eq!(labels("select * from orders wher|"), ["WHERE"]);
        assert!(labels("select |").is_empty());
    }
}
