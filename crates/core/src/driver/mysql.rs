use async_trait::async_trait;
use mysql_async::{Conn, DriverError, Opts, OptsBuilder, SslOpts, prelude::Queryable};
use tokio::sync::Mutex;

use super::{Driver, Endpoint, check_affected};
use crate::{
    ColumnInfo, ConnectionConfig, DbObject, Dialect, ObjectKind, Result, ResultSet, SafeMode,
    TableRef, TlsMode, Value,
};

pub struct MySql {
    connection: Mutex<Conn>,
    connection_id: u32,
    options: Opts,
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
            _endpoint: endpoint,
        })
    }
}

fn value(value: mysql_async::Value) -> Value {
    match value {
        mysql_async::Value::NULL => Value::Null,
        // The text protocol returns all values as bytes.
        mysql_async::Value::Bytes(bytes) => match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => Value::Text(text),
            Ok(text) => Value::Blob(text.into_bytes()),
            Err(error) => Value::Blob(error.into_bytes()),
        },
        other => Value::Text(other.as_sql(true).trim_matches('\'').into()),
    }
}

fn text(value: &Value) -> String {
    value.display().unwrap_or_default()
}

#[async_trait]
impl Driver for MySql {
    fn dialect(&self) -> Dialect {
        Dialect::MySql
    }

    async fn version(&self) -> Result<String> {
        let version = text(&self.query("SELECT VERSION()", 1).await?.rows[0][0]);
        Ok(match version.split_once("-MariaDB") {
            Some((number, _)) => format!("MariaDB {number}"),
            None => format!("MySQL {version}"),
        })
    }

    async fn objects(&self) -> Result<Vec<DbObject>> {
        let sql = "SELECT table_schema, table_name, table_type LIKE '%VIEW'
            FROM information_schema.tables
            WHERE table_schema = DATABASE() OR (DATABASE() IS NULL AND table_schema NOT IN
                ('information_schema', 'mysql', 'performance_schema', 'sys'))
            ORDER BY table_schema, table_name";
        let result = self.query(sql, usize::MAX).await?;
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
            "SELECT column_name, column_type, is_nullable, column_default, column_key
            FROM information_schema.columns
            WHERE table_schema = {schema} AND table_name = {}
            ORDER BY ordinal_position",
            Dialect::MySql.quote_text(&table.name)?,
        );
        let result = self.query(&sql, usize::MAX).await?;
        let column = |row: &Vec<Value>| ColumnInfo {
            name: text(&row[0]),
            data_type: text(&row[1]),
            nullable: text(&row[2]) == "YES",
            default: row[3].display(),
            primary_key: text(&row[4]) == "PRI",
        };
        Ok(result.rows.iter().map(column).collect())
    }

    async fn query(&self, sql: &str, max_rows: usize) -> Result<ResultSet> {
        let mut connection = self.connection.lock().await;
        let mut rows = connection.query_iter(sql).await?;
        let mut result = ResultSet::default();
        match rows.columns() {
            Some(columns) if !columns.is_empty() => {
                result.columns = columns.iter().map(|c| c.name_str().into()).collect();
            }
            _ => result.affected = Some(rows.affected_rows()),
        }
        while let Some(row) = rows.next().await? {
            if result.rows.len() >= max_rows {
                result.truncated = true;
            } else {
                result
                    .rows
                    .push(row.unwrap().into_iter().map(value).collect());
            }
        }
        // A CALL can return more results. Tablero shows only the first one.
        rows.drop_result().await?;
        Ok(result)
    }

    async fn commit(&self, statements: &[String]) -> Result<()> {
        let mut connection = self.connection.lock().await;
        connection.query_drop("START TRANSACTION").await?;
        let mut result = Ok(());
        for statement in statements {
            result = match connection.query_drop(statement).await {
                Ok(()) => check_affected(connection.affected_rows(), statement),
                Err(error) => Err(error.into()),
            };
            if result.is_err() {
                break;
            }
        }
        if result.is_ok() {
            result = connection.query_drop("COMMIT").await.map_err(Into::into);
        }
        if result.is_err() {
            // If the connection is lost, the server does the rollback.
            let _ = connection.query_drop("ROLLBACK").await;
        }
        result
    }

    async fn cancel(&self) -> Result<()> {
        let mut connection = Conn::new(self.options.clone()).await?;
        connection
            .query_drop(format!("KILL QUERY {}", self.connection_id))
            .await?;
        Ok(connection.disconnect().await?)
    }
}
