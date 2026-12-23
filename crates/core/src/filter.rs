//! Builds the SELECT statement of the data grid.

use crate::{ColumnInfo, Dialect, Error, Result, TableRef, sql};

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
}

impl TableQuery {
    pub fn new(table: TableRef) -> Self {
        Self {
            table,
            filters: Vec::new(),
            sort: None,
            limit: 300,
            offset: 0,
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

    /// The primary key is always the last sort key. Without it, pages can repeat or skip rows.
    pub fn select(&self, dialect: Dialect, columns: &[ColumnInfo]) -> Result<String> {
        let mut order = Vec::new();
        if let Some(sort) = &self.sort {
            let direction = if sort.descending { "DESC" } else { "ASC" };
            order.push(format!("{} {direction}", dialect.quote_ident(&sort.column)));
        }
        for column in columns.iter().filter(|column| column.primary_key) {
            if self
                .sort
                .as_ref()
                .is_none_or(|sort| sort.column != column.name)
            {
                order.push(dialect.quote_ident(&column.name));
            }
        }
        let order = if order.is_empty() {
            String::new()
        } else {
            format!(" ORDER BY {}", order.join(", "))
        };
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
            "SELECT {list} FROM {}{}{order} LIMIT {} OFFSET {}",
            self.table.quoted(dialect),
            self.where_clause(dialect)?,
            self.limit,
            self.offset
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

    fn column(name: &str, primary_key: bool) -> ColumnInfo {
        ColumnInfo {
            name: name.into(),
            data_type: "text".into(),
            nullable: true,
            default: None,
            primary_key,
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
        let columns = [column("id", true), column("name", false)];
        assert_eq!(
            query.select(Dialect::Postgres, &columns).unwrap(),
            r#"SELECT "id", "name" FROM "public"."a""b" ORDER BY "name" DESC, "id" LIMIT 300 OFFSET 300"#
        );
    }

    #[test]
    fn escapes_filter_values() {
        let mut query = TableQuery::new(TableRef::new(None, "t"));
        query.filters = vec![
            filter("a", FilterOp::Contains, "5%'!"),
            filter("b", FilterOp::In, "1, 2"),
            Filter::Raw("c > ';' -- note".into()),
        ];
        assert_eq!(
            query.count(Dialect::Sqlite).unwrap(),
            "SELECT COUNT(*) FROM \"t\" WHERE \"a\" LIKE '%5!%''!!%' ESCAPE '!' AND \"b\" IN ('1', '2') AND (c > ';' -- note\n)"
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
