use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use async_trait::async_trait;
use rusqlite::{Connection, InterruptHandle, OpenFlags, types::ValueRef};

use super::{Driver, check_affected};
use crate::{
    ColumnInfo, ConnectionConfig, DbObject, Dialect, ObjectKind, Result, ResultSet, SafeMode,
    TableRef, Value,
};

pub struct Sqlite {
    connection: Arc<Mutex<Connection>>,
    interrupt: InterruptHandle,
}

impl Sqlite {
    pub async fn open(config: &ConnectionConfig) -> Result<Self> {
        // There is no CREATE flag, so an incorrect path is an error and not a new empty file.
        let access = match config.safe_mode {
            SafeMode::ReadOnly => OpenFlags::SQLITE_OPEN_READ_ONLY,
            _ => OpenFlags::SQLITE_OPEN_READ_WRITE,
        };
        let path = match (config.database.strip_prefix("~/"), std::env::var("HOME")) {
            (Some(rest), Ok(home)) => format!("{home}/{rest}"),
            _ => config.database.clone(),
        };
        let connection = blocking(move || {
            let flags = access | OpenFlags::SQLITE_OPEN_NO_MUTEX;
            let connection = Connection::open_with_flags(path, flags)?;
            connection.busy_timeout(Duration::from_secs(5))?;
            // SQLite reads the file only now. This finds a file that is not a database.
            connection.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))?;
            Ok(connection)
        })
        .await?;
        Ok(Self {
            interrupt: connection.get_interrupt_handle(),
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    async fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let connection = self.connection.clone();
        blocking(move || work(&mut connection.lock().unwrap_or_else(PoisonError::into_inner))).await
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .expect("the SQLite task does not panic")
}

fn value(value: ValueRef) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => Value::Number(number.to_string()),
        // `9e999` is the SQLite literal for infinity.
        ValueRef::Real(number) if number.is_infinite() => {
            Value::Number(if number > 0.0 { "9e999" } else { "-9e999" }.into())
        }
        ValueRef::Real(number) => Value::Number(format!("{number:?}")),
        ValueRef::Text(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => Value::Text(text.into()),
            Err(_) => Value::Blob(bytes.into()),
        },
        ValueRef::Blob(bytes) => Value::Blob(bytes.into()),
    }
}

fn run(connection: &Connection, sql: &str, max_rows: usize) -> Result<ResultSet> {
    let changes = connection.total_changes();
    let mut statement = connection.prepare(sql)?;
    let count = statement.column_count();
    let mut result = ResultSet {
        columns: statement.column_names().map(Into::into).collect(),
        ..Default::default()
    };
    if count == 0 {
        statement.execute([])?;
        result.affected = Some(connection.total_changes() - changes);
        return Ok(result);
    }
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        // The first step does all changes of `INSERT ... RETURNING`, so an early stop is safe.
        if result.rows.len() >= max_rows {
            result.truncated = true;
            break;
        }
        let values = (0..count).map(|index| Ok(value(row.get_ref(index)?)));
        result.rows.push(values.collect::<Result<_>>()?);
    }
    Ok(result)
}

#[async_trait]
impl Driver for Sqlite {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    async fn version(&self) -> Result<String> {
        Ok(format!("SQLite {}", rusqlite::version()))
    }

    async fn objects(&self) -> Result<Vec<DbObject>> {
        self.with(|connection| {
            let mut statement = connection.prepare(
                "SELECT name, type FROM sqlite_master
                WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite!_%' ESCAPE '!'
                ORDER BY name COLLATE NOCASE",
            )?;
            let objects = statement.query_map([], |row| {
                Ok(DbObject {
                    table: TableRef::new(None, &row.get::<_, String>(0)?),
                    kind: match row.get::<_, String>(1)?.as_str() {
                        "view" => ObjectKind::View,
                        _ => ObjectKind::Table,
                    },
                })
            })?;
            Ok(objects.collect::<Result<_, _>>()?)
        })
        .await
    }

    async fn columns(&self, table: &TableRef) -> Result<Vec<ColumnInfo>> {
        let table = table.name.clone();
        self.with(move |connection| {
            // `hidden = 1` is an internal column of a virtual table.
            let mut statement = connection.prepare(
                "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_xinfo(?1)
                WHERE hidden <> 1 ORDER BY cid",
            )?;
            let columns = statement.query_map([table], |row| {
                Ok(ColumnInfo {
                    name: row.get(0)?,
                    data_type: row.get(1)?,
                    nullable: !row.get::<_, bool>(2)?,
                    default: row.get(3)?,
                    primary_key: row.get::<_, i64>(4)? > 0,
                })
            })?;
            Ok(columns.collect::<Result<_, _>>()?)
        })
        .await
    }

    async fn query(&self, sql: &str, max_rows: usize) -> Result<ResultSet> {
        let sql = sql.to_string();
        self.with(move |connection| run(connection, &sql, max_rows))
            .await
    }

    async fn commit(&self, statements: &[String]) -> Result<()> {
        let statements = statements.to_vec();
        self.with(move |connection| {
            // The transaction does a rollback if this function returns before `commit`.
            let transaction = connection.transaction()?;
            for statement in &statements {
                // `execute` does not count the rows that triggers change.
                let affected = transaction.execute(statement, [])?;
                check_affected(affected as u64, statement)?;
            }
            Ok(transaction.commit()?)
        })
        .await
    }

    async fn cancel(&self) -> Result<()> {
        self.interrupt.interrupt();
        Ok(())
    }
}
