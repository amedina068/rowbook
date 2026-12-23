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
    /// A numeric literal. Only SQLite uses it, because each SQLite value has its own type.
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
    pub primary_key: bool,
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
