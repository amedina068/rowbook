use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dialect {
    Postgres,
    MySql,
    Sqlite,
}

impl Dialect {
    pub const ALL: [Dialect; 3] = [Dialect::Postgres, Dialect::MySql, Dialect::Sqlite];

    pub fn label(self) -> &'static str {
        match self {
            Dialect::Postgres => "PostgreSQL",
            Dialect::MySql => "MySQL",
            Dialect::Sqlite => "SQLite",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Dialect::Postgres => 5432,
            Dialect::MySql => 3306,
            Dialect::Sqlite => 0,
        }
    }

    pub fn quote_ident(self, name: &str) -> String {
        match self {
            Dialect::MySql => format!("`{}`", name.replace('`', "``")),
            _ => format!("\"{}\"", name.replace('"', "\"\"")),
        }
    }

    pub fn quote_text(self, text: &str) -> Result<String> {
        if text.contains('\0') {
            return Err(Error::NulCharacter);
        }
        // The meaning of a backslash depends on the `sql_mode` of the MySQL session, and the user
        // can change it at any time. A hexadecimal literal has one meaning in all modes.
        if self == Dialect::MySql && text.contains('\\') {
            return Ok(format!("CONVERT(0x{} USING utf8mb4)", hex(text.as_bytes())));
        }
        Ok(format!("'{}'", text.replace('\'', "''")))
    }
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// A value that the server returned.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Text(String),
    /// A numeric literal. SQLite uses it, because each SQLite value has its own type. MySQL uses it
    /// for `BIT`.
    Number(String),
    Blob(Vec<u8>),
}

impl Value {
    /// The text for the user. NULL returns `None`.
    pub fn display(&self) -> Option<String> {
        match self {
            Value::Null => None,
            Value::Text(text) | Value::Number(text) => Some(text.clone()),
            Value::Blob(bytes) => Some(format!("0x{}", hex(bytes))),
        }
    }

    pub fn literal(&self, dialect: Dialect) -> Result<String> {
        Ok(match self {
            Value::Null => "NULL".into(),
            Value::Text(text) => dialect.quote_text(text)?,
            Value::Number(number) => number.clone(),
            Value::Blob(bytes) => match dialect {
                Dialect::Postgres => format!("'\\x{}'::bytea", hex(bytes)),
                _ => format!("x'{}'", hex(bytes)),
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TableRef {
    pub schema: Option<String>,
    pub name: String,
}

impl TableRef {
    pub fn new(schema: Option<&str>, name: &str) -> Self {
        Self {
            schema: schema.map(Into::into),
            name: name.into(),
        }
    }

    pub fn quoted(&self, dialect: Dialect) -> String {
        let name = dialect.quote_ident(&self.name);
        match &self.schema {
            Some(schema) => format!("{}.{name}", dialect.quote_ident(schema)),
            None => name,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    Table,
    View,
}

/// The databases of a server that the user can open. A SQLite file has none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Databases {
    /// MySQL can have a session without a database.
    pub current: Option<String>,
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbObject {
    pub table: TableRef,
    pub kind: ObjectKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default: Option<String>,
    /// The position in the primary key. The first position is 1.
    pub primary_key: Option<u16>,
    /// The server calculates the value, so nobody can write it.
    pub generated: bool,
}

impl ColumnInfo {
    pub fn is_key(&self) -> bool {
        self.primary_key.is_some()
    }

    /// `true` if the values are numbers, from the name of the type.
    pub fn is_numeric(&self) -> bool {
        let name = self.data_type.to_lowercase();
        let name = name.split(['(', ' ']).next().unwrap_or("");
        let is_array = self.data_type.ends_with("[]");
        !is_array
            && (matches!(
                name,
                "int" | "integer" | "tinyint" | "smallint" | "mediumint" | "bigint"
            ) || matches!(name, "numeric" | "decimal" | "real" | "double" | "float"))
    }
}

/// `columns` in one table contain the same values as `references` in another table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKey {
    pub columns: Vec<String>,
    pub table: TableRef,
    pub references: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexInfo {
    pub name: String,
    /// The columns in the order of the index. A part can also be an expression.
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
    /// The index contains only the rows with this condition.
    pub condition: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResultSet {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    /// The number of changed rows. A query that returns rows has `None`.
    pub affected: Option<u64>,
    /// `true` if the server had more rows than the limit.
    pub truncated: bool,
}
