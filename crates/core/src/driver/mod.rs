use std::{sync::Arc, time::Duration};

use async_trait::async_trait;

use crate::{
    ColumnInfo, ConnectionConfig, DbObject, Dialect, Error, Result, ResultSet, TableRef,
    tunnel::Tunnel,
};

mod mysql;
mod postgres;
mod sqlite;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// One session on one server.
#[async_trait]
pub trait Driver: Send + Sync {
    fn dialect(&self) -> Dialect;

    async fn version(&self) -> Result<String>;

    async fn objects(&self) -> Result<Vec<DbObject>>;

    async fn columns(&self, table: &TableRef) -> Result<Vec<ColumnInfo>>;

    /// Runs one statement. Keeps a maximum of `max_rows` rows.
    async fn query(&self, sql: &str, max_rows: usize) -> Result<ResultSet>;

    /// Runs all statements in one transaction. Each one must change exactly one row. If one
    /// statement fails, no statement has an effect.
    async fn commit(&self, statements: &[String]) -> Result<()>;

    /// Stops the statement that runs now.
    async fn cancel(&self) -> Result<()>;
}

/// The address to open. It is different from the host in the config if there is an SSH tunnel.
struct Endpoint {
    tunnel: Option<Tunnel>,
}

pub async fn connect(config: &ConnectionConfig, password: Option<&str>) -> Result<Arc<dyn Driver>> {
    if config.dialect == Dialect::Sqlite {
        return Ok(Arc::new(sqlite::Sqlite::open(config).await?));
    }
    let tunnel = match &config.ssh {
        Some(ssh) => Some(Tunnel::open(ssh, &config.host, config.port).await?),
        None => None,
    };
    let endpoint = Endpoint { tunnel };
    let open = async {
        Ok::<Arc<dyn Driver>, Error>(match config.dialect {
            Dialect::Postgres => {
                Arc::new(postgres::Postgres::open(config, password, endpoint).await?)
            }
            _ => Arc::new(mysql::MySql::open(config, password, endpoint).await?),
        })
    };
    tokio::time::timeout(CONNECT_TIMEOUT, open)
        .await
        .map_err(|_| Error::Timeout(CONNECT_TIMEOUT.as_secs()))?
}

fn check_affected(actual: u64, statement: &str) -> Result<()> {
    if actual == 1 {
        return Ok(());
    }
    Err(Error::UnexpectedRowCount {
        actual,
        statement: statement.into(),
    })
}
