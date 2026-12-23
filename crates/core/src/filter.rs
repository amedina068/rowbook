//! Builds the SELECT statement of the data grid.

use crate::{ColumnInfo, Dialect, Error, Result, TableRef, Value, sql};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOp {
    Contains,
    Equal,
    NotEqual,
    Less,
    Greater,
    LessOrEqual,
    GreaterOrEqual,
    NotContains,
    HasPrefix,
    HasSuffix,
    In,
    IsNull,
    IsNotNull,
}

impl FilterOp {
    pub const ALL: [FilterOp; 13] = [
        FilterOp::Contains,
        FilterOp::Equal,
        FilterOp::NotEqual,
        FilterOp::Less,
        FilterOp::Greater,
        FilterOp::LessOrEqual,
        FilterOp::GreaterOrEqual,
        FilterOp::NotContains,
        FilterOp::HasPrefix,
        FilterOp::HasSuffix,
        FilterOp::In,
        FilterOp::IsNull,
        FilterOp::IsNotNull,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterOp::Contains => "contains",
            FilterOp::Equal => "=",
            FilterOp::NotEqual => "≠",
            FilterOp::Less => "<",
            FilterOp::Greater => ">",
            FilterOp::LessOrEqual => "≤",
            FilterOp::GreaterOrEqual => "≥",
            FilterOp::NotContains => "does not contain",
            FilterOp::HasPrefix => "starts with",
            FilterOp::HasSuffix => "ends with",
            FilterOp::In => "is one of",
            FilterOp::IsNull => "is NULL",
            FilterOp::IsNotNull => "is not NULL",
        }
    }

    pub fn needs_value(self) -> bool {
        !matches!(self, FilterOp::IsNull | FilterOp::IsNotNull)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    Column {
        column: String,
        op: FilterOp,
        value: String,
    },
    /// The column contains exactly this value. The value keeps its type, so this also finds binary
    /// values.
    Value { column: String, value: Value },
    /// One of the columns contains this text.
    Any { columns: Vec<String>, value: String },
    /// A condition that the user wrote. It goes into the WHERE clause without changes.
    Raw(String),
}

impl Filter {
    fn to_sql(&self, dialect: Dialect) -> Result<String> {
        let (column, op, value) = match self {
            Filter::Raw(text) => {
                // The safe mode does not see a second statement here, so refuse it.
                if sql::split(&format!("{text}\n;x"), dialect).len() != 2 {
                    return Err(Error::InvalidFilter);
                }
                return Ok(format!("({text}\n)"));
            }
            Filter::Any { columns, value } => {
                let contains = |column: &String| {
                    let filter = Filter::Column {
                        column: column.clone(),
                        op: FilterOp::Contains,
                        value: value.clone(),
                    };
                    filter.to_sql(dialect)
                };
                let conditions = columns.iter().map(contains).collect::<Result<Vec<_>>>()?;
                return Ok(format!("({})", conditions.join(" OR ")));
            }
            Filter::Value { column, value } => {
                let column = dialect.quote_ident(column);
                return Ok(match value {
                    Value::Null => format!("{column} IS NULL"),
                    value => format!("{column} = {}", value.literal(dialect)?),
                });
            }
            Filter::Column { column, op, value } => (dialect.quote_ident(column), *op, value),
        };
        let compare = |operator: &str| {
            Ok(format!(
                "{column} {operator} {}",
                dialect.quote_text(value)?
            ))
        };
        let like = |not: &str, before: &str, after: &str| {
            let escaped = value
                .replace('!', "!!")
                .replace('%', "!%")
                .replace('_', "!_");
            let pattern = dialect.quote_text(&format!("{before}{escaped}{after}"))?;
            let (text, like) = match dialect {
                Dialect::Postgres => (format!("{column}::text"), "ILIKE"),
                Dialect::MySql => (format!("CAST({column} AS CHAR)"), "LIKE"),
                Dialect::Sqlite => (column.clone(), "LIKE"),
            };
            Ok(format!("{text} {not}{like} {pattern} ESCAPE '!'"))
        };
        match op {
            FilterOp::Equal => compare("="),
            FilterOp::NotEqual => compare("<>"),
            FilterOp::Less => compare("<"),
            FilterOp::Greater => compare(">"),
            FilterOp::LessOrEqual => compare("<="),
            FilterOp::GreaterOrEqual => compare(">="),
            FilterOp::Contains => like("", "%", "%"),
            FilterOp::NotContains => like("NOT ", "%", "%"),
            FilterOp::HasPrefix => like("", "", "%"),
            FilterOp::HasSuffix => like("", "%", ""),
            FilterOp::IsNull => Ok(format!("{column} IS NULL")),
            FilterOp::IsNotNull => Ok(format!("{column} IS NOT NULL")),
            FilterOp::In => {
                let values = value
                    .split(',')
                    .map(|item| dialect.quote_text(item.trim()))
                    .collect::<Result<Vec<_>>>()?;
                Ok(format!("{column} IN ({})", values.join(", ")))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sort {
    pub column: String,
    pub descending: bool,
}

#[derive(Debug, Clone)]
pub struct TableQuery {
    pub table: TableRef,
    pub filters: Vec<Filter>,
    pub sort: Option<Sort>,
    pub limit: usize,
    pub offset: usize,
    /// The last row before this page, with the values in the order of the columns. It replaces
    /// `offset`. Use it only if `can_continue` is true.
    pub after: Option<Vec<Value>>,
}

impl TableQuery {
    pub fn new(table: TableRef) -> Self {
        Self {
            table,
            filters: Vec::new(),
            sort: None,
            limit: 300,
            offset: 0,
            after: None,
        }
    }

    fn where_clause(&self, dialect: Dialect) -> Result<String> {
        if self.filters.is_empty() {
            return Ok(String::new());
        }
        let conditions = self
            .filters
            .iter()
            .map(|filter| filter.to_sql(dialect))
            .collect::<Result<Vec<_>>>()?;
        Ok(format!(" WHERE {}", conditions.join(" AND ")))
    }

    fn descending(&self) -> bool {
        self.sort.as_ref().is_some_and(|sort| sort.descending)
    }

    /// The columns of ORDER BY, as indexes: the sort of the user, then the primary key. Without the
    /// key, pages can repeat or skip rows. The order of the key is not always the order of the
    /// columns, and only the order of the key can use its index.
    fn order(&self, columns: &[ColumnInfo]) -> Vec<usize> {
        let sorted =
            |index: &usize| Some(&columns[*index].name) == self.sort.as_ref().map(|s| &s.column);
        let mut key: Vec<_> = (0..columns.len())
            .filter(|i| columns[*i].is_key())
            .collect();
        key.sort_by_key(|index| columns[*index].primary_key);
        let first = (0..columns.len()).find(sorted);
        key.retain(|index| Some(*index) != first);
        first.into_iter().chain(key).collect()
    }

    /// `true` if a page can start after the values of the last row. Then the server reads only the
    /// rows of the page, and other users cannot move them.
    pub fn can_continue(&self, dialect: Dialect, columns: &[ColumnInfo]) -> bool {
        let keys = columns.iter().filter(|column| column.is_key()).count();
        keys > 0
            && self.order(columns).into_iter().all(|index| {
                let column = &columns[index];
                let data_type = column.data_type.to_lowercase();
                // SQLite says that this column can be NULL, but it is the id of the row.
                let is_row_id = dialect == Dialect::Sqlite
                    && keys == 1
                    && column.is_key()
                    && data_type == "integer";
                // The text of these types is not exact, or it has another order.
                let is_exact = !["float", "real", "double", "enum", "set", "json"]
                    .iter()
                    .any(|name| data_type.contains(name));
                // MySQL compares a decimal with a text as two inexact numbers.
                let is_exact =
                    is_exact && !(dialect == Dialect::MySql && data_type.contains("decimal"));
                is_row_id || (!column.nullable && is_exact)
            })
    }

    fn after_clause(
        &self,
        dialect: Dialect,
        columns: &[ColumnInfo],
        row: &[Value],
    ) -> Result<String> {
        let operator = if self.descending() { "<" } else { ">" };
        let mut parts = Vec::new();
        for index in self.order(columns) {
            let name = dialect.quote_ident(&columns[index].name);
            parts.push((name, row[index].literal(dialect)?));
        }
        if dialect != Dialect::MySql {
            let (names, values): (Vec<_>, Vec<_>) = parts.into_iter().unzip();
            return Ok(format!(
                "({}) {operator} ({})",
                names.join(", "),
                values.join(", ")
            ));
        }
        // MySQL does not use an index for the short form.
        let mut condition = String::new();
        for (name, value) in parts.iter().rev() {
            condition = if condition.is_empty() {
                format!("{name} {operator} {value}")
            } else {
                format!(
                    "{name} {operator}= {value} AND ({name} {operator} {value} OR ({condition}))"
                )
            };
        }
        Ok(format!("({condition})"))
    }

    pub fn select(&self, dialect: Dialect, columns: &[ColumnInfo]) -> Result<String> {
        // One direction for all columns, so the server can read the index backward.
        let direction = if self.descending() { " DESC" } else { "" };
        let order: Vec<_> = self
            .order(columns)
            .into_iter()
            .map(|index| format!("{}{direction}", dialect.quote_ident(&columns[index].name)))
            .collect();
        let order = if order.is_empty() {
            String::new()
        } else {
            format!(" ORDER BY {}", order.join(", "))
        };
        let mut conditions = self.where_clause(dialect)?;
        let mut offset = self.offset;
        if let Some(row) = &self.after {
            let word = if conditions.is_empty() {
                "WHERE"
            } else {
                "AND"
            };
            conditions.push_str(&format!(
                " {word} {}",
                self.after_clause(dialect, columns, row)?
            ));
            offset = 0;
        }
        // An explicit column list keeps the result in the same order as `columns`.
        let list = if columns.is_empty() {
            "*".to_string()
        } else {
            let names: Vec<_> = columns
                .iter()
                .map(|column| dialect.quote_ident(&column.name))
                .collect();
            names.join(", ")
        };
        Ok(format!(
            "SELECT {list} FROM {}{conditions}{order} LIMIT {} OFFSET {offset}",
            self.table.quoted(dialect),
            self.limit,
        ))
    }

    pub fn count(&self, dialect: Dialect) -> Result<String> {
        Ok(format!(
            "SELECT COUNT(*) FROM {}{}",
            self.table.quoted(dialect),
            self.where_clause(dialect)?
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, primary_key: Option<u16>) -> ColumnInfo {
        ColumnInfo {
            name: name.into(),
            data_type: "text".into(),
            nullable: primary_key.is_none(),
            default: None,
            primary_key,
            generated: false,
        }
    }

    fn filter(column: &str, op: FilterOp, value: &str) -> Filter {
        Filter::Column {
            column: column.into(),
            op,
            value: value.into(),
        }
    }

    #[test]
    fn builds_a_stable_page() {
        let mut query = TableQuery::new(TableRef::new(Some("public"), "a\"b"));
        query.sort = Some(Sort {
            column: "name".into(),
            descending: true,
        });
        query.offset = 300;
        let columns = [column("id", Some(1)), column("name", None)];
        assert_eq!(
            query.select(Dialect::Postgres, &columns).unwrap(),
            r#"SELECT "id", "name" FROM "public"."a""b" ORDER BY "name" DESC, "id" DESC LIMIT 300 OFFSET 300"#
        );
    }

    #[test]
    fn a_page_can_start_after_a_row() {
        let columns = [
            column("a", Some(2)),
            column("n", None),
            column("b", Some(1)),
        ];
        let mut query = TableQuery::new(TableRef::new(None, "t"));
        query.filters = vec![filter("n", FilterOp::Equal, "x")];
        query.after = Some(vec![
            Value::Text("1".into()),
            Value::Null,
            Value::Text("2".into()),
        ]);
        assert!(query.can_continue(Dialect::Postgres, &columns));
        assert!(query.select(Dialect::Postgres, &columns).unwrap().ends_with(
            r#"WHERE "n" = 'x' AND ("b", "a") > ('2', '1') ORDER BY "b", "a" LIMIT 300 OFFSET 0"#
        ));
        assert!(
            query
                .select(Dialect::MySql, &columns)
                .unwrap()
                .contains("AND (`b` >= '2' AND (`b` > '2' OR (`a` > '1'))) ORDER BY")
        );
        // NULL has no position in a comparison.
        query.sort = Some(Sort {
            column: "n".into(),
            descending: false,
        });
        assert!(!query.can_continue(Dialect::Postgres, &columns));
        assert!(!query.can_continue(Dialect::Postgres, &[column("n", None)]));
    }

    #[test]
    fn escapes_filter_values() {
        let mut query = TableQuery::new(TableRef::new(None, "t"));
        query.filters = vec![
            filter("a", FilterOp::Contains, "5%'!"),
            filter("b", FilterOp::In, "1, 2"),
            Filter::Raw("c > ';' -- note".into()),
            Filter::Any {
                columns: vec!["a".into(), "b".into()],
                value: "x".into(),
            },
        ];
        assert_eq!(
            query.count(Dialect::Sqlite).unwrap(),
            "SELECT COUNT(*) FROM \"t\" WHERE \"a\" LIKE '%5!%''!!%' ESCAPE '!' AND \"b\" IN ('1', '2') AND (c > ';' -- note\n) AND (\"a\" LIKE '%x%' ESCAPE '!' OR \"b\" LIKE '%x%' ESCAPE '!')"
        );
    }

    #[test]
    fn a_raw_filter_cannot_start_a_second_statement() {
        let mut query = TableQuery::new(TableRef::new(None, "t"));
        for raw in [
            "1=1); delete from t; --",
            "1=1); delete from t where (1=1",
            "1=1) /*",
            "",
        ] {
            query.filters = vec![Filter::Raw(raw.into())];
            let result = query.count(Dialect::Postgres);
            assert!(matches!(result, Err(Error::InvalidFilter)), "{raw}");
        }
    }
}
