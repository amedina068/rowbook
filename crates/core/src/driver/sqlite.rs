use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use rusqlite::{Connection, InterruptHandle, OpenFlags, TransactionBehavior, types::ValueRef};

use super::{Conflicts, Driver, check_affected, group_foreign_keys, group_indexes};
use crate::{
    ColumnInfo, ConnectionConfig, Databases, DbObject, Error, ForeignKey, IndexInfo, ObjectKind,
    Result, ResultSet, RowCheck, SafeMode, TableRef, Value, export::FileWriter, sql,
};

pub struct Sqlite {
    connection: Arc<Mutex<Connection>>,
    interrupt: InterruptHandle,
    in_transaction: Arc<AtomicBool>,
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
            if !std::path::Path::new(&path).is_file() {
                return Err(Error::NoFile(path));
            }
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
            in_transaction: Arc::default(),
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
    async fn version(&self) -> Result<String> {
        Ok(format!("SQLite {}", rusqlite::version()))
    }

    async fn databases(&self) -> Result<Databases> {
        Ok(Databases::default())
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
                "SELECT name, type, \"notnull\", dflt_value, pk, hidden > 1 FROM pragma_table_xinfo(?1)
                WHERE hidden <> 1 ORDER BY cid",
            )?;
            let columns = statement.query_map([table], |row| {
                Ok(ColumnInfo {
                    name: row.get(0)?,
                    data_type: row.get(1)?,
                    nullable: !row.get::<_, bool>(2)?,
                    default: row.get(3)?,
                    primary_key: row.get(4).ok().filter(|position| *position > 0),
                    generated: row.get(5)?,
                })
            })?;
            Ok(columns.collect::<Result<_, _>>()?)
        })
        .await
    }

    async fn foreign_keys(&self, table: &TableRef) -> Result<Vec<ForeignKey>> {
        let table = table.name.clone();
        self.with(move |connection| {
            // The key can name its table in another case, and it can omit the column.
            let mut statement = connection.prepare(
                "SELECT f.id, f.\"from\", COALESCE(m.name, f.\"table\"), COALESCE(f.\"to\", p.name)
                FROM pragma_foreign_key_list(?1) f
                JOIN sqlite_master m ON m.type = 'table' AND m.name = f.\"table\" COLLATE NOCASE
                LEFT JOIN pragma_table_info(m.name) p ON f.\"to\" IS NULL AND p.pk = f.seq + 1
                WHERE COALESCE(f.\"to\", p.name) IS NOT NULL
                ORDER BY f.id, f.seq",
            )?;
            let rows = statement.query_map([table], |row| {
                let id: i64 = row.get(0)?;
                Ok((id.to_string(), row.get(1)?, None, row.get(2)?, row.get(3)?))
            })?;
            Ok(group_foreign_keys(rows.collect::<Result<Vec<_>, _>>()?))
        })
        .await
    }

    async fn indexes(&self, table: &TableRef) -> Result<Vec<IndexInfo>> {
        let table = table.name.clone();
        self.with(move |connection| {
            // SQLite keeps the condition only in the text of the index.
            let mut statement = connection.prepare(
                "SELECT l.name, COALESCE(i.name, '(expression)'), l.\"unique\", l.origin = 'pk',
                    CASE WHEN l.partial THEN m.sql END
                FROM pragma_index_list(?1) l
                JOIN pragma_index_info(l.name) i
                LEFT JOIN sqlite_master m ON m.type = 'index' AND m.name = l.name
                ORDER BY l.name, i.seqno",
            )?;
            let rows = statement.query_map([table], |row| {
                let sql: Option<String> = row.get(4)?;
                Ok(IndexInfo {
                    name: row.get(0)?,
                    columns: vec![row.get(1)?],
                    unique: row.get(2)?,
                    primary: row.get(3)?,
                    condition: sql.and_then(|sql| sql::last_condition(&sql)),
                })
            })?;
            Ok(group_indexes(rows.collect::<Result<Vec<_>, _>>()?))
        })
        .await
    }

    /// SQLite makes each row on request, so a stop at the limit needs no command.
    async fn query(&self, sql: &str, max_rows: usize, _: bool) -> Result<ResultSet> {
        let sql = sql.to_string();
        let in_transaction = self.in_transaction.clone();
        self.with(move |connection| {
            let result = run(connection, &sql, max_rows);
            in_transaction.store(!connection.is_autocommit(), Ordering::SeqCst);
            result
        })
        .await
    }

    async fn run(&self, sql: &str) -> Result<u64> {
        let sql = sql.to_string();
        self.with(move |connection| {
            connection.execute_batch(&sql)?;
            Ok(0)
        })
        .await
    }

    async fn export(&self, sql: &str, mut out: FileWriter) -> Result<u64> {
        let sql = sql.to_string();
        self.with(move |connection| {
            let mut statement = connection.prepare(&sql)?;
            let names = statement.column_names().map(Into::into);
            out.columns(names.collect())?;
            let count = statement.column_count();
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let values = (0..count).map(|index| Ok(value(row.get_ref(index)?)));
                out.row(&values.collect::<Result<Vec<_>>>()?)?;
            }
            out.finish()
        })
        .await
    }

    async fn commit(&self, checks: &[RowCheck], statements: &[String]) -> Result<()> {
        let (checks, statements) = (checks.to_vec(), statements.to_vec());
        self.with(move |connection| {
            // The transaction does a rollback if this function returns before `commit`.
            // It takes the write lock first, so no other program can write after the checks.
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut conflicts = Conflicts::default();
            for check in &checks {
                conflicts.add(check, run(&transaction, &check.sql, 1)?)?;
            }
            conflicts.finish()?;
            for statement in &statements {
                // `execute` does not count the rows that triggers change.
                let affected = transaction
                    .execute(statement, [])
                    .map_err(|error| Error::from(error).in_statement(statement))?;
                check_affected(affected as u64, statement)?;
            }
            Ok(transaction.commit()?)
        })
        .await
    }

    fn in_transaction(&self) -> Option<bool> {
        Some(self.in_transaction.load(Ordering::SeqCst))
    }

    async fn cancel(&self) -> Result<()> {
        self.interrupt.interrupt();
        Ok(())
    }
}
