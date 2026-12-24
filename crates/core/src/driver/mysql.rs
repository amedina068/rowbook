use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use mysql_async::{
    Conn, DriverError, Opts, OptsBuilder, SslOpts,
    consts::{ColumnType, StatusFlags},
    prelude::Queryable,
};
use tokio::sync::Mutex;

use super::{
    Conflicts, Driver, Endpoint, NO_STOP, check_affected, group_foreign_keys, group_indexes,
    list_databases,
};
use crate::{
    ColumnInfo, ConnectionConfig, Databases, DbObject, Dialect, Error, ForeignKey, IndexInfo,
    ObjectKind, Result, ResultSet, RowCheck, SafeMode, TableRef, TlsMode, Value,
    export::FileWriter,
};

pub struct MySql {
    connection: Mutex<Conn>,
    connection_id: u32,
    options: Opts,
    in_transaction: AtomicBool,
    _endpoint: Endpoint,
}

impl MySql {
    pub async fn open(
        config: &ConnectionConfig,
        password: Option<&str>,
        endpoint: Endpoint,
    ) -> Result<Self> {
        let (host, port) = match &endpoint.tunnel {
            Some(tunnel) => ("127.0.0.1", tunnel.port),
            None => (config.host.as_str(), config.port),
        };
        let mut init = Vec::new();
        if config.safe_mode == SafeMode::ReadOnly {
            init.push("SET SESSION TRANSACTION READ ONLY");
        }
        let some = |text: &str| (!text.is_empty()).then(|| text.to_string());
        let builder = OptsBuilder::default()
            .ip_or_hostname(host)
            .tcp_port(port)
            .prefer_socket(false)
            .user(some(&config.user))
            .pass(password.map(String::from))
            .db_name(some(&config.database))
            // Without this flag, an UPDATE that sets the same value reports 0 rows.
            .client_found_rows(true)
            .stmt_cache_size(0)
            .tcp_keepalive(Some(std::time::Duration::from_secs(30)))
            .init(init);
        let tls = SslOpts::default()
            .with_danger_accept_invalid_certs(config.tls != TlsMode::VerifyFull)
            .with_danger_tls_hostname_override(Some(config.host.clone()));

        let encrypted = config.tls != TlsMode::Disabled;
        let mut options = Opts::from(builder.clone().ssl_opts(encrypted.then_some(tls)));
        let mut connection = Conn::new(options.clone()).await;
        if config.tls == TlsMode::Preferred
            && matches!(
                &connection,
                Err(mysql_async::Error::Driver(
                    DriverError::NoClientSslFlagFromServer
                ))
            )
        {
            options = builder.into();
            connection = Conn::new(options.clone()).await;
        }
        let connection = connection?;
        Ok(Self {
            connection_id: connection.id(),
            connection: Mutex::new(connection),
            options,
            in_transaction: AtomicBool::new(false),
            _endpoint: endpoint,
        })
    }
}

fn value(value: mysql_async::Value, column: ColumnType) -> Value {
    match value {
        mysql_async::Value::NULL => Value::Null,
        // The server sends BIT as bytes, but the user reads and writes a number.
        mysql_async::Value::Bytes(bytes) if column == ColumnType::MYSQL_TYPE_BIT => {
            let number = bytes.iter().fold(0u64, |n, byte| n << 8 | u64::from(*byte));
            Value::Number(number.to_string())
        }
        // The text protocol returns all values as bytes.
        mysql_async::Value::Bytes(bytes) => match String::from_utf8(bytes) {
            Ok(text) if !text.contains(is_binary) => Value::Text(text),
            Ok(text) => Value::Blob(text.into_bytes()),
            Err(error) => Value::Blob(error.into_bytes()),
        },
        other => Value::Text(other.as_sql(true).trim_matches('\'').into()),
    }
}

/// The server runs all statements of a text. A prepared statement can contain only one, so use it
/// to examine the text. As a result, a fault in `sql::split` cannot hide a statement.
async fn check_single(connection: &mut Conn, sql: &str) -> Result<()> {
    /// The server knows the statement, but it cannot prepare it.
    const NOT_SUPPORTED: u16 = 1295;
    match connection.prep(sql).await {
        Ok(statement) => Ok(connection.close(statement).await?),
        Err(mysql_async::Error::Server(error)) if error.code == NOT_SUPPORTED => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Runs one statement. `stop` runs one time at the row limit. Then an error of the server only
/// ends the rows.
async fn run(
    connection: &mut Conn,
    sql: &str,
    max_rows: usize,
    stop: Option<impl AsyncFnOnce()>,
) -> Result<ResultSet> {
    let mut stop = stop;
    let can_stop = stop.is_some();
    let mut rows = connection.query_iter(sql).await?;
    let mut result = ResultSet::default();
    let mut types = Vec::new();
    match rows.columns() {
        Some(columns) if !columns.is_empty() => {
            types = columns.iter().map(|c| c.column_type()).collect();
            result.columns = columns.iter().map(|c| c.name_str().into()).collect();
        }
        _ => result.affected = Some(rows.affected_rows()),
    }
    loop {
        let row = match rows.next().await {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(mysql_async::Error::Server(_)) if result.truncated && can_stop => {
                return Ok(result);
            }
            Err(error) => return Err(error.into()),
        };
        if result.rows.len() >= max_rows {
            result.truncated = true;
            if let Some(stop) = stop.take() {
                stop().await;
            }
        } else {
            let values = row.unwrap().into_iter().zip(&types);
            result
                .rows
                .push(values.map(|(v, t)| value(v, *t)).collect());
        }
    }
    // A CALL can return more results. Rowbook shows only the first one.
    rows.drop_result().await?;
    Ok(result)
}

impl MySql {
    /// Runs a query of Rowbook.
    async fn metadata(&self, sql: &str) -> Result<ResultSet> {
        let mut connection = self.connection.lock().await;
        run(&mut connection, sql, usize::MAX, NO_STOP).await
    }
}

/// A control character that text does not contain.
fn is_binary(c: char) -> bool {
    c < ' ' && !matches!(c, '\t' | '\n' | '\r' | '\x1b')
}

fn text(value: &Value) -> String {
    value.display().unwrap_or_default()
}

#[async_trait]
impl Driver for MySql {
    async fn version(&self) -> Result<String> {
        let version = text(&self.metadata("SELECT VERSION()").await?.rows[0][0]);
        Ok(match version.split_once("-MariaDB") {
            Some((number, _)) => format!("MariaDB {number}"),
            None => format!("MySQL {version}"),
        })
    }

    async fn databases(&self) -> Result<Databases> {
        let sql = "SELECT schema_name, COALESCE(schema_name = DATABASE(), 0)
            FROM information_schema.schemata
            WHERE schema_name = DATABASE() OR schema_name NOT IN
                ('information_schema', 'mysql', 'performance_schema', 'sys')
            ORDER BY schema_name";
        Ok(list_databases(&self.metadata(sql).await?.rows, "1"))
    }

    async fn objects(&self) -> Result<Vec<DbObject>> {
        let sql = "SELECT table_schema, table_name, table_type LIKE '%VIEW'
            FROM information_schema.tables
            WHERE table_schema = DATABASE() OR (DATABASE() IS NULL AND table_schema NOT IN
                ('information_schema', 'mysql', 'performance_schema', 'sys'))
            ORDER BY table_schema, table_name";
        let result = self.metadata(sql).await?;
        let object = |row: &Vec<Value>| DbObject {
            table: TableRef::new(Some(&text(&row[0])), &text(&row[1])),
            kind: match text(&row[2]).as_str() {
                "1" => ObjectKind::View,
                _ => ObjectKind::Table,
            },
        };
        Ok(result.rows.iter().map(object).collect())
    }

    async fn columns(&self, table: &TableRef) -> Result<Vec<ColumnInfo>> {
        let schema = match &table.schema {
            Some(schema) => Dialect::MySql.quote_text(schema)?,
            None => "DATABASE()".into(),
        };
        let sql = format!(
            "SELECT column_name, column_type, is_nullable, column_default, column_key,
                COALESCE(generation_expression, '') <> ''
            FROM information_schema.columns
            WHERE table_schema = {schema} AND table_name = {}
            ORDER BY ordinal_position",
            Dialect::MySql.quote_text(&table.name)?,
        );
        let result = self.metadata(&sql).await?;
        let is_key = |row: &&Vec<Value>| text(&row[4]) == "PRI";
        let mut key: Vec<_> = result
            .rows
            .iter()
            .filter(is_key)
            .map(|row| text(&row[0]))
            .collect();
        if key.len() > 1 {
            let sql = format!(
                "SELECT column_name FROM information_schema.statistics
                WHERE table_schema = {schema} AND table_name = {} AND index_name = 'PRIMARY'
                ORDER BY seq_in_index",
                Dialect::MySql.quote_text(&table.name)?,
            );
            key = self
                .metadata(&sql)
                .await?
                .rows
                .iter()
                .map(|row| text(&row[0]))
                .collect();
        }
        let column = |row: &Vec<Value>| ColumnInfo {
            name: text(&row[0]),
            data_type: text(&row[1]),
            nullable: text(&row[2]) == "YES",
            default: row[3].display(),
            primary_key: key
                .iter()
                .position(|name| *name == text(&row[0]))
                .map(|index| index as u16 + 1),
            generated: text(&row[5]) == "1",
        };
        Ok(result.rows.iter().map(column).collect())
    }

    async fn foreign_keys(&self, table: &TableRef) -> Result<Vec<ForeignKey>> {
        let schema = match &table.schema {
            Some(schema) => Dialect::MySql.quote_text(schema)?,
            None => "DATABASE()".into(),
        };
        let sql = format!(
            "SELECT constraint_name, column_name, referenced_table_schema, referenced_table_name,
                referenced_column_name
            FROM information_schema.key_column_usage
            WHERE table_schema = {schema} AND table_name = {} AND referenced_table_name IS NOT NULL
            ORDER BY constraint_name, ordinal_position",
            Dialect::MySql.quote_text(&table.name)?,
        );
        let rows = self.metadata(&sql).await?.rows;
        Ok(group_foreign_keys(rows.iter().map(|row| {
            let part = |index: usize| text(&row[index]);
            (part(0), part(1), Some(part(2)), part(3), part(4))
        })))
    }

    async fn indexes(&self, table: &TableRef) -> Result<Vec<IndexInfo>> {
        let schema = match &table.schema {
            Some(schema) => Dialect::MySql.quote_text(schema)?,
            None => "DATABASE()".into(),
        };
        // A part that is an expression has no column name.
        let sql = format!(
            "SELECT index_name, COALESCE(column_name, '(expression)'), non_unique = 0,
                index_name = 'PRIMARY', NULL
            FROM information_schema.statistics
            WHERE table_schema = {schema} AND table_name = {}
            ORDER BY index_name, seq_in_index",
            Dialect::MySql.quote_text(&table.name)?,
        );
        let rows = self.metadata(&sql).await?.rows;
        Ok(group_indexes(rows.iter().map(|row| IndexInfo {
            name: text(&row[0]),
            columns: vec![text(&row[1])],
            unique: text(&row[2]) == "1",
            primary: text(&row[3]) == "1",
            condition: row[4].display(),
        })))
    }

    async fn query(&self, sql: &str, max_rows: usize, stop_early: bool) -> Result<ResultSet> {
        let mut connection = self.connection.lock().await;
        check_single(&mut connection, sql).await?;
        let stop = async || _ = self.cancel().await;
        let result = run(&mut connection, sql, max_rows, stop_early.then_some(stop)).await;
        // With `autocommit = 0`, each change opens a transaction.
        if let Some(packet) = connection.last_ok_packet() {
            let flags = packet.status_flags();
            let open = flags.contains(StatusFlags::SERVER_STATUS_IN_TRANS);
            self.in_transaction.store(open, Ordering::SeqCst);
        }
        result
    }

    async fn run(&self, sql: &str) -> Result<u64> {
        let mut connection = self.connection.lock().await;
        connection.query_drop(sql).await?;
        Ok(connection.get_warnings().into())
    }

    async fn export(&self, sql: &str, mut out: FileWriter) -> Result<u64> {
        let mut connection = self.connection.lock().await;
        check_single(&mut connection, sql).await?;
        let mut rows = connection.query_iter(sql).await?;
        let columns = rows.columns().unwrap_or_default();
        let types: Vec<_> = columns.iter().map(|c| c.column_type()).collect();
        let names = columns.iter().map(|c| c.name_str().into());
        let mut problem = out.columns(names.collect()).err();
        loop {
            match rows.next().await {
                Ok(Some(row)) if problem.is_none() => {
                    let values = row.unwrap().into_iter().zip(&types);
                    let values: Vec<_> = values.map(|(v, t)| value(v, *t)).collect();
                    problem = out.row(&values).err();
                    if problem.is_some() {
                        // The server would send all the other rows.
                        _ = self.cancel().await;
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) if problem.is_some() => break,
                Err(error) => return Err(error.into()),
            }
        }
        match problem {
            Some(error) => Err(error),
            None => out.finish(),
        }
    }

    async fn commit(&self, checks: &[RowCheck], statements: &[String]) -> Result<()> {
        let mut connection = self.connection.lock().await;
        // If another session has a lock on a row, an error is better than an app that waits.
        connection
            .query_drop("SET SESSION innodb_lock_wait_timeout = 5, lock_wait_timeout = 5")
            .await?;
        connection.query_drop("START TRANSACTION").await?;
        let result: Result<()> = async {
            let mut conflicts = Conflicts::default();
            for check in checks {
                conflicts.add(check, run(&mut connection, &check.sql, 1, NO_STOP).await?)?;
            }
            conflicts.finish()?;
            for statement in statements {
                let result = connection.query_drop(statement).await;
                result.map_err(|error| Error::from(error).in_statement(statement))?;
                check_affected(connection.affected_rows(), statement)?;
            }
            Ok(())
        }
        .await;
        if let Err(error) = result {
            // If the connection is lost, the server does the rollback.
            let rollback = connection.query_drop("ROLLBACK").await;
            // The server warns if a table, for example with MyISAM, ignores the rollback.
            if rollback.is_ok() && connection.get_warnings() > 0 {
                return Err(Error::PartialCommit(error.to_string()));
            }
            return Err(error);
        }
        match connection.query_drop("COMMIT").await.map_err(Error::from) {
            Err(Error::ConnectionLost) => Err(Error::UnknownCommit),
            result => result,
        }
    }

    fn in_transaction(&self) -> Option<bool> {
        Some(self.in_transaction.load(Ordering::SeqCst))
    }

    async fn cancel(&self) -> Result<()> {
        let mut connection = Conn::new(self.options.clone()).await?;
        connection
            .query_drop(format!("KILL QUERY {}", self.connection_id))
            .await?;
        Ok(connection.disconnect().await?)
    }
}
