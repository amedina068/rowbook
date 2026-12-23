use std::net::{IpAddr, Ipv4Addr};

use async_trait::async_trait;
use futures_util::{StreamExt, pin_mut};
use tokio::sync::Mutex;
use tokio_postgres::{CancelToken, Client, SimpleQueryMessage, config::SslMode};
use tokio_postgres_rustls::MakeRustlsConnect;

use super::{Driver, Endpoint, check_affected};
use crate::{
    ColumnInfo, ConnectionConfig, DbObject, Dialect, ObjectKind, Result, ResultSet, SafeMode,
    TableRef, TlsMode, Value, tls,
};

pub struct Postgres {
    /// The lock keeps the statements of one commit together.
    client: Mutex<Client>,
    cancel: CancelToken,
    connector: MakeRustlsConnect,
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
            .application_name("Tablero")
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
        let (client, connection) = options.connect(connector.clone()).await?;
        // The next query reports a lost connection, so this task has nothing to report.
        tokio::spawn(async move { drop(connection.await) });

        client
            .batch_execute("SET standard_conforming_strings = on")
            .await?;
        if config.safe_mode == SafeMode::ReadOnly {
            client
                .batch_execute("SET default_transaction_read_only = on")
                .await?;
        }
        Ok(Self {
            cancel: client.cancel_token(),
            client: Mutex::new(client),
            connector,
            _endpoint: endpoint,
        })
    }
}

/// The simple query protocol returns all values as text, so all data types work.
async fn run(client: &Client, sql: &str, max_rows: usize) -> Result<ResultSet> {
    let stream = client.simple_query_raw(sql).await?;
    pin_mut!(stream);
    let mut result = ResultSet::default();
    let mut has_rows = false;
    while let Some(message) = stream.next().await {
        match message? {
            SimpleQueryMessage::RowDescription(columns) => {
                has_rows = true;
                result.columns = columns.iter().map(|column| column.name().into()).collect();
            }
            // Read all rows. If the client stops early, the server can undo a statement such as
            // `INSERT ... RETURNING`.
            SimpleQueryMessage::Row(_) if result.rows.len() >= max_rows => result.truncated = true,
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
    Ok(result)
}

fn text(value: &Value) -> String {
    value.display().unwrap_or_default()
}

#[async_trait]
impl Driver for Postgres {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    async fn version(&self) -> Result<String> {
        let result = self.query("SHOW server_version", 1).await?;
        Ok(format!("PostgreSQL {}", text(&result.rows[0][0])))
    }

    async fn objects(&self) -> Result<Vec<DbObject>> {
        let sql = "SELECT n.nspname, c.relname, c.relkind IN ('v', 'm')
            FROM pg_catalog.pg_class c
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relkind IN ('r', 'p', 'f', 'v', 'm')
              AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_'
            ORDER BY n.nspname <> 'public', n.nspname, c.relname";
        let result = self.query(sql, usize::MAX).await?;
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
                COALESCE(a.attnum = ANY(i.indkey), false)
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
        let result = self.query(&sql, usize::MAX).await?;
        let column = |row: &Vec<Value>| ColumnInfo {
            name: text(&row[0]),
            data_type: text(&row[1]),
            nullable: text(&row[2]) == "f",
            default: row[3].display(),
            primary_key: text(&row[4]) == "t",
        };
        Ok(result.rows.iter().map(column).collect())
    }

    async fn query(&self, sql: &str, max_rows: usize) -> Result<ResultSet> {
        run(&*self.client.lock().await, sql, max_rows).await
    }

    async fn commit(&self, statements: &[String]) -> Result<()> {
        let client = self.client.lock().await;
        client.batch_execute("BEGIN").await?;
        let result = async {
            for statement in statements {
                let result = run(&client, statement, 0).await?;
                check_affected(result.affected.unwrap_or(0), statement)?;
            }
            Ok(client.batch_execute("COMMIT").await?)
        }
        .await;
        if result.is_err() {
            // If the connection is lost, the server does the rollback.
            let _ = client.batch_execute("ROLLBACK").await;
        }
        result
    }

    async fn cancel(&self) -> Result<()> {
        Ok(self.cancel.cancel_query(self.connector.clone()).await?)
    }
}
