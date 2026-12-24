use std::{
    io::Cursor,
    net::{IpAddr, Ipv4Addr},
    time::Duration,
};

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt, pin_mut};
use tokio::sync::Mutex;
use tokio_postgres::{CancelToken, Client, SimpleQueryMessage, config::SslMode, error::SqlState};
use tokio_postgres_rustls::MakeRustlsConnect;

use super::{
    Conflicts, Driver, Endpoint, NO_STOP, check_affected, group_foreign_keys, group_indexes,
    list_databases,
};
use crate::{
    ColumnInfo, ConnectionConfig, Databases, DbObject, Dialect, Error, ForeignKey, IndexInfo,
    ObjectKind, Result, ResultSet, RowCheck, SafeMode, TableRef, TlsMode, Value,
    export::{FileWriter, Progress},
    tls,
};

pub struct Postgres {
    /// The lock keeps the statements of one commit together.
    client: Mutex<Client>,
    cancel: CancelToken,
    connector: MakeRustlsConnect,
    read_only: bool,
    _endpoint: Endpoint,
}

impl Postgres {
    pub async fn open(
        config: &ConnectionConfig,
        password: Option<&str>,
        endpoint: Endpoint,
    ) -> Result<Self> {
        let mut options = tokio_postgres::Config::new();
        options
            .host(&config.host)
            .application_name("Rowbook")
            // Without these, a lost network shows only after two hours.
            .keepalives_idle(Duration::from_secs(30))
            .keepalives_interval(Duration::from_secs(10))
            .keepalives_retries(3)
            .ssl_mode(match config.tls {
                TlsMode::Disabled => SslMode::Disable,
                TlsMode::Preferred => SslMode::Prefer,
                TlsMode::Required | TlsMode::VerifyFull => SslMode::Require,
            });
        match &endpoint.tunnel {
            // `host` stays the name for the TLS certificate. `hostaddr` is the address to open.
            Some(tunnel) => options
                .hostaddr(IpAddr::V4(Ipv4Addr::LOCALHOST))
                .port(tunnel.port),
            None => options.port(config.port),
        };
        if !config.user.is_empty() {
            options.user(&config.user);
        }
        if !config.database.is_empty() {
            options.dbname(&config.database);
        }
        if let Some(password) = password {
            options.password(password);
        }

        let verify = config.tls == TlsMode::VerifyFull;
        let connector = MakeRustlsConnect::new(tls::client_config(verify)?);
        let mut result = options.connect(connector.clone()).await;
        // Without a name, the server uses the name of the user, but this database is not always
        // there. The database `postgres` is there by default.
        let is_missing =
            |error: &tokio_postgres::Error| error.code() == Some(&SqlState::INVALID_CATALOG_NAME);
        if config.database.is_empty() && result.as_ref().is_err_and(is_missing) {
            options.dbname("postgres");
            result = options.connect(connector.clone()).await;
        }
        let (client, connection) = result?;
        // The next query reports a lost connection, so this task has nothing to report.
        tokio::spawn(async move { drop(connection.await) });

        client
            .batch_execute("SET standard_conforming_strings = on")
            .await?;
        Ok(Self {
            cancel: client.cancel_token(),
            client: Mutex::new(client),
            connector,
            read_only: config.safe_mode == SafeMode::ReadOnly,
            _endpoint: endpoint,
        })
    }
}

/// The simple query protocol returns all values as text, so all data types work.
///
/// `stop` runs one time at the row limit. Then an error of the server only ends the rows.
async fn run(
    client: &Client,
    sql: &str,
    max_rows: usize,
    stop: Option<impl AsyncFnOnce()>,
) -> Result<ResultSet> {
    let mut stop = stop;
    let can_stop = stop.is_some();
    let mut stopped = false;
    let stream = client.simple_query_raw(sql).await?;
    pin_mut!(stream);
    let mut result = ResultSet::default();
    let mut has_rows = false;
    while let Some(message) = stream.next().await {
        let message = match message {
            Err(error) if result.truncated && can_stop && error.as_db_error().is_some() => {
                stopped = true;
                break;
            }
            message => message?,
        };
        match message {
            SimpleQueryMessage::RowDescription(columns) => {
                has_rows = true;
                result.columns = columns.iter().map(|column| column.name().into()).collect();
            }
            // Read all rows. If the client stops early, the server can undo a statement such as
            // `INSERT ... RETURNING`.
            SimpleQueryMessage::Row(_) if result.rows.len() >= max_rows => {
                result.truncated = true;
                if let Some(stop) = stop.take() {
                    stop().await;
                }
            }
            SimpleQueryMessage::Row(row) => {
                let values = (0..row.len()).map(|index| {
                    row.get(index)
                        .map_or(Value::Null, |v| Value::Text(v.into()))
                });
                result.rows.push(values.collect());
            }
            SimpleQueryMessage::CommandComplete(count) if !has_rows => {
                result.affected = Some(count);
            }
            _ => {}
        }
    }
    if result.truncated && can_stop && !stopped {
        // The rows ended before the stop arrived. This statement receives the stop, so the next
        // statement of the user does not.
        let _ = client
            .simple_query("SELECT pg_catalog.pg_sleep(0.05)")
            .await;
    }
    Ok(result)
}

/// The simple protocol runs all statements of a text. The other protocol refuses more than one, so
/// use it to examine the text. As a result, a fault in `sql::split` cannot hide a statement.
async fn check_single(client: &Client, sql: &str) -> Result<()> {
    match client.prepare(sql).await {
        Ok(_) => Ok(()),
        // A pool between the app and the server can mix the names of prepared statements. The
        // server read the text before it returned one of these codes.
        Err(error)
            if error
                .code()
                .is_some_and(|c| matches!(c.code(), "26000" | "42P05")) =>
        {
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

impl Postgres {
    async fn write_rows(&self, client: &Client, sql: &str, mut out: FileWriter) -> Result<u64> {
        check_single(client, sql).await?;
        let stream = client.simple_query_raw(sql).await?;
        pin_mut!(stream);
        let mut problem = None;
        while let Some(message) = stream.next().await {
            let result = match message {
                // The stop below causes this error.
                Err(_) if problem.is_some() => break,
                message => match message? {
                    SimpleQueryMessage::RowDescription(columns) => {
                        out.columns(columns.iter().map(|column| column.name().into()).collect())
                    }
                    SimpleQueryMessage::Row(row) if problem.is_none() => {
                        let values: Vec<_> = (0..row.len())
                            .map(|index| {
                                row.get(index)
                                    .map_or(Value::Null, |v| Value::Text(v.into()))
                            })
                            .collect();
                        out.row(&values)
                    }
                    _ => Ok(()),
                },
            };
            if let Err(error) = result {
                problem = Some(error);
                // The server would send all the other rows.
                _ = self.cancel().await;
            }
        }
        match problem {
            Some(error) => Err(error),
            None => out.finish(),
        }
    }

    /// Runs a query of Rowbook.
    async fn metadata(&self, sql: &str) -> Result<ResultSet> {
        let client = self.client.lock().await;
        run(&client, sql, usize::MAX, NO_STOP).await
    }
}

fn text(value: &Value) -> String {
    value.display().unwrap_or_default()
}

#[async_trait]
impl Driver for Postgres {
    async fn version(&self) -> Result<String> {
        let result = self.metadata("SHOW server_version").await?;
        Ok(format!("PostgreSQL {}", text(&result.rows[0][0])))
    }

    async fn databases(&self) -> Result<Databases> {
        let sql = "SELECT datname, datname = pg_catalog.current_database()
            FROM pg_catalog.pg_database
            WHERE datallowconn AND NOT datistemplate
              AND pg_catalog.has_database_privilege(oid, 'CONNECT')
            ORDER BY datname";
        Ok(list_databases(&self.metadata(sql).await?.rows, "t"))
    }

    async fn objects(&self) -> Result<Vec<DbObject>> {
        let sql = "SELECT n.nspname, c.relname, c.relkind IN ('v', 'm')
            FROM pg_catalog.pg_class c
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relkind IN ('r', 'p', 'f', 'v', 'm') AND NOT c.relispartition
              AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_'
              AND pg_catalog.has_schema_privilege(n.oid, 'USAGE')
              AND (pg_catalog.has_table_privilege(c.oid, 'SELECT')
                OR pg_catalog.has_any_column_privilege(c.oid, 'SELECT'))
            ORDER BY n.nspname <> 'public', n.nspname, c.relname";
        let result = self.metadata(sql).await?;
        let object = |row: &Vec<Value>| DbObject {
            table: TableRef::new(Some(&text(&row[0])), &text(&row[1])),
            kind: match text(&row[2]).as_str() {
                "t" => ObjectKind::View,
                _ => ObjectKind::Table,
            },
        };
        Ok(result.rows.iter().map(object).collect())
    }

    async fn columns(&self, table: &TableRef) -> Result<Vec<ColumnInfo>> {
        let schema = table.schema.as_deref().unwrap_or("public");
        let sql = format!(
            "SELECT a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull,
                pg_catalog.pg_get_expr(d.adbin, d.adrelid),
                array_position((i.indkey::int2[])[0:i.indnkeyatts - 1], a.attnum),
                to_jsonb(a)->>'attgenerated' <> ''
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum
            LEFT JOIN pg_catalog.pg_index i ON i.indrelid = c.oid AND i.indisprimary
            WHERE n.nspname = {} AND c.relname = {} AND a.attnum > 0 AND NOT a.attisdropped
            ORDER BY a.attnum",
            Dialect::Postgres.quote_text(schema)?,
            Dialect::Postgres.quote_text(&table.name)?,
        );
        let result = self.metadata(&sql).await?;
        let column = |row: &Vec<Value>| ColumnInfo {
            name: text(&row[0]),
            data_type: text(&row[1]),
            nullable: text(&row[2]) == "f",
            default: row[3].display(),
            primary_key: text(&row[4]).parse().ok(),
            generated: text(&row[5]) == "t",
        };
        Ok(result.rows.iter().map(column).collect())
    }

    async fn foreign_keys(&self, table: &TableRef) -> Result<Vec<ForeignKey>> {
        // Each partition has its own copy of the key. The last condition removes the copies.
        let sql = format!(
            "SELECT c.conname, a.attname, fn.nspname, f.relname, fa.attname
            FROM pg_catalog.pg_constraint c
            JOIN pg_catalog.pg_class r ON r.oid = c.conrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = r.relnamespace
            JOIN pg_catalog.pg_class f ON f.oid = c.confrelid
            JOIN pg_catalog.pg_namespace fn ON fn.oid = f.relnamespace
            CROSS JOIN LATERAL unnest(c.conkey, c.confkey) WITH ORDINALITY AS k(col, fcol, ord)
            JOIN pg_catalog.pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.col
            JOIN pg_catalog.pg_attribute fa ON fa.attrelid = c.confrelid AND fa.attnum = k.fcol
            WHERE c.contype = 'f' AND n.nspname = {} AND r.relname = {}
              AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint p
                WHERE p.oid = c.conparentid AND p.conrelid = c.conrelid)
            ORDER BY c.conname, k.ord",
            Dialect::Postgres.quote_text(table.schema.as_deref().unwrap_or("public"))?,
            Dialect::Postgres.quote_text(&table.name)?,
        );
        let rows = self.metadata(&sql).await?.rows;
        Ok(group_foreign_keys(rows.iter().map(|row| {
            let part = |index: usize| text(&row[index]);
            (part(0), part(1), Some(part(2)), part(3), part(4))
        })))
    }

    async fn indexes(&self, table: &TableRef) -> Result<Vec<IndexInfo>> {
        let sql = format!(
            "SELECT c.relname, pg_catalog.pg_get_indexdef(i.indexrelid, k.n, true), i.indisunique,
                i.indisprimary, pg_catalog.pg_get_expr(i.indpred, i.indrelid, true)
            FROM pg_catalog.pg_index i
            JOIN pg_catalog.pg_class c ON c.oid = i.indexrelid
            JOIN pg_catalog.pg_class r ON r.oid = i.indrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = r.relnamespace
            CROSS JOIN LATERAL generate_series(1, i.indnkeyatts::int) AS k(n)
            WHERE n.nspname = {} AND r.relname = {}
            ORDER BY c.relname, k.n",
            Dialect::Postgres.quote_text(table.schema.as_deref().unwrap_or("public"))?,
            Dialect::Postgres.quote_text(&table.name)?,
        );
        let rows = self.metadata(&sql).await?.rows;
        Ok(group_indexes(rows.iter().map(|row| IndexInfo {
            name: text(&row[0]),
            columns: vec![text(&row[1])],
            unique: text(&row[2]) == "t",
            primary: text(&row[3]) == "t",
            condition: row[4].display(),
        })))
    }

    async fn query(&self, sql: &str, max_rows: usize, stop_early: bool) -> Result<ResultSet> {
        let client = self.client.lock().await;
        if self.read_only {
            // The user cannot change the mode of a transaction that already runs.
            client.batch_execute("BEGIN TRANSACTION READ ONLY").await?;
        }
        let result = async {
            check_single(&client, sql).await?;
            let stop = async || _ = self.cancel().await;
            run(&client, sql, max_rows, stop_early.then_some(stop)).await
        }
        .await;
        if self.read_only {
            client.batch_execute("ROLLBACK").await?;
        }
        result
    }

    async fn run(&self, sql: &str) -> Result<u64> {
        self.client.lock().await.batch_execute(sql).await?;
        Ok(0)
    }

    async fn copy_in(&self, sql: &str, data: &[u8], progress: &Progress) -> Result<()> {
        const PART: usize = 64 * 1024;
        let client = self.client.lock().await;
        let sink = client.copy_in::<_, Cursor<Vec<u8>>>(sql).await?;
        pin_mut!(sink);
        for part in data.chunks(PART) {
            // Without `finish`, the server removes the rows of this COPY.
            progress.check()?;
            sink.send(Cursor::new(part.to_vec())).await?;
        }
        sink.finish().await?;
        Ok(())
    }

    async fn export(&self, sql: &str, out: FileWriter) -> Result<u64> {
        let client = self.client.lock().await;
        if self.read_only {
            client.batch_execute("BEGIN TRANSACTION READ ONLY").await?;
        }
        let result = self.write_rows(&client, sql, out).await;
        if self.read_only {
            client.batch_execute("ROLLBACK").await?;
        }
        result
    }

    async fn commit(&self, checks: &[RowCheck], statements: &[String]) -> Result<()> {
        let client = self.client.lock().await;
        // If another session has a lock on a row, an error is better than an app that waits.
        client
            .batch_execute("BEGIN; SET LOCAL lock_timeout = '5s'")
            .await?;
        let result = async {
            let mut conflicts = Conflicts::default();
            for check in checks {
                conflicts.add(check, run(&client, &check.sql, 1, NO_STOP).await?)?;
            }
            conflicts.finish()?;
            for statement in statements {
                let result = run(&client, statement, 0, NO_STOP)
                    .await
                    .map_err(|error| error.in_statement(statement))?;
                check_affected(result.affected.unwrap_or(0), statement)?;
            }
            Ok(())
        }
        .await;
        if result.is_err() {
            // If the connection is lost, the server does the rollback.
            let _ = client.batch_execute("ROLLBACK").await;
            return result;
        }
        match client.batch_execute("COMMIT").await.map_err(Error::from) {
            Err(Error::ConnectionLost) => Err(Error::UnknownCommit),
            result => result,
        }
    }

    fn in_transaction(&self) -> Option<bool> {
        None
    }

    async fn cancel(&self) -> Result<()> {
        Ok(self.cancel.cancel_query(self.connector.clone()).await?)
    }
}
