use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use async_trait::async_trait;
use tokio::sync::Mutex;

use crate::{
    ColumnInfo, Conflict, ConnectionConfig, Databases, DbObject, Dialect, Error, ForeignKey,
    IndexInfo, Result, ResultSet, RowCheck, SafeMode, TableRef, Value,
    export::{FileWriter, Progress},
    import::{CsvImport, SqlImport},
    sql,
    tunnel::Tunnel,
};

mod mysql;
mod postgres;
mod sqlite;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// After this time without work, the server or the network can have closed the session.
const IDLE: Duration = Duration::from_secs(30);
const PING_TIMEOUT: Duration = Duration::from_secs(5);

/// One session on one server.
#[async_trait]
pub(crate) trait Driver: Send + Sync {
    async fn version(&self) -> Result<String>;

    async fn databases(&self) -> Result<Databases>;

    async fn objects(&self) -> Result<Vec<DbObject>>;

    async fn columns(&self, table: &TableRef) -> Result<Vec<ColumnInfo>>;

    async fn foreign_keys(&self, table: &TableRef) -> Result<Vec<ForeignKey>>;

    /// The indexes, with the primary key first.
    async fn indexes(&self, table: &TableRef) -> Result<Vec<IndexInfo>>;

    /// Runs one statement. Keeps a maximum of `max_rows` rows. If `stop_early` is set, it stops the
    /// server at the limit. Without it, a server driver reads the other rows and drops them.
    async fn query(&self, sql: &str, max_rows: usize, stop_early: bool) -> Result<ResultSet>;

    /// Runs one statement of an import. Returns the number of warnings, which only MySQL has.
    async fn run(&self, sql: &str) -> Result<u64>;

    /// Runs `COPY ... FROM stdin` with its data.
    async fn copy_in(&self, _sql: &str, _data: &[u8], _progress: &Progress) -> Result<()> {
        Err(Error::Import("Only PostgreSQL has COPY.".into()))
    }

    /// Runs one query and writes all its rows. Returns the number of rows.
    async fn export(&self, sql: &str, out: FileWriter) -> Result<u64>;

    /// Reads the rows of `checks` again, and stops if one has a conflict. Then runs the statements
    /// in the same transaction.
    async fn commit(&self, checks: &[RowCheck], statements: &[String]) -> Result<()>;

    /// `true` if the last statement left a transaction open. `None` if the server does not say it.
    fn in_transaction(&self) -> Option<bool>;

    async fn cancel(&self) -> Result<()>;
}

/// For a query that must run to its end.
const NO_STOP: Option<fn() -> std::future::Ready<()>> = None;

/// The SSH tunnel to the server, if the config has one. The driver connects to its local port.
struct Endpoint {
    tunnel: Option<Tunnel>,
}

/// A session that opens again after the server or the network closed it.
///
/// It never runs a statement of the user again, because the first one can have had an effect.
pub struct Connection {
    config: ConnectionConfig,
    /// The database that the session uses. `USE` changes it, and a new session must keep it.
    database: std::sync::Mutex<String>,
    password: Option<String>,
    session: Mutex<Option<Arc<dyn Driver>>>,
    last_use: std::sync::Mutex<Instant>,
    running: AtomicUsize,
    /// `true` from the start of a statement until its end. It stays `true` if the caller dropped
    /// the statement, because the server can still work on it.
    unfinished: AtomicBool,
    committing: AtomicBool,
    in_transaction: AtomicBool,
    /// `true` if a statement of the user can have changed the session, for example `SET`.
    has_state: AtomicBool,
    /// `true` if that session is gone and the user does not know it.
    lost_state: AtomicBool,
}

/// Counts the statements that run now, also if the future goes away.
struct Running<'a>(&'a Connection);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        *self.0.last_use.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        self.0.running.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Opens a connection. An error in the address or in the password comes back immediately.
pub async fn connect(config: &ConnectionConfig, password: Option<&str>) -> Result<Arc<Connection>> {
    let connection = Connection::closed(config, password);
    match connection.session().await {
        Err(Error::Open(error)) => Err(*error),
        result => result.map(|_| connection),
    }
}

impl Connection {
    /// A connection that opens with its first statement.
    pub fn closed(config: &ConnectionConfig, password: Option<&str>) -> Arc<Self> {
        Arc::new(Self {
            config: config.clone(),
            database: std::sync::Mutex::new(config.database.clone()),
            password: password.map(Into::into),
            session: Mutex::new(None),
            last_use: std::sync::Mutex::new(Instant::now()),
            running: AtomicUsize::new(0),
            unfinished: AtomicBool::new(false),
            committing: AtomicBool::new(false),
            in_transaction: AtomicBool::new(false),
            has_state: AtomicBool::new(false),
            lost_state: AtomicBool::new(false),
        })
    }

    pub fn dialect(&self) -> Dialect {
        self.config.dialect
    }

    /// The database where the next statement runs.
    pub fn database(&self) -> String {
        self.database
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// `true` while a statement runs or waits.
    pub fn is_busy(&self) -> bool {
        self.running.load(Ordering::SeqCst) > 0
    }

    /// `true` if the user started a transaction and did not end it.
    pub fn in_transaction(&self) -> bool {
        self.in_transaction.load(Ordering::SeqCst)
    }

    fn start(&self) -> Running<'_> {
        self.running.fetch_add(1, Ordering::SeqCst);
        Running(self)
    }

    async fn session(&self) -> Result<Arc<dyn Driver>> {
        let mut session = self.session.lock().await;
        if let Some(session) = &*session {
            return Ok(session.clone());
        }
        let config = ConnectionConfig {
            database: self.database(),
            ..self.config.clone()
        };
        let opened = open(&config, self.password.as_deref()).await;
        let opened = opened.map_err(|error| {
            Error::Open(Box::new(match error {
                // There was no connection before, so the server was not lost.
                Error::ConnectionLost => Error::Unreachable,
                error => error,
            }))
        })?;
        *session = Some(opened.clone());
        Ok(opened)
    }

    /// The session, after a check that the server still answers.
    async fn live_session(&self) -> Result<Arc<dyn Driver>> {
        let session = self.session().await?;
        let is_old = {
            let last_use = self.last_use.lock().unwrap_or_else(|e| e.into_inner());
            last_use.elapsed() > IDLE
        };
        // A session that works on another statement answers late, but it is not lost.
        if !is_old || self.running.load(Ordering::SeqCst) > 1 {
            return Ok(session);
        }
        match tokio::time::timeout(PING_TIMEOUT, session.version()).await {
            Ok(Ok(_)) => Ok(session),
            _ => {
                self.lose().await;
                self.session().await
            }
        }
    }

    async fn lose(&self) {
        if self.has_state.swap(false, Ordering::SeqCst) {
            self.lost_state.store(true, Ordering::SeqCst);
        }
        *self.session.lock().await = None;
    }

    /// Notes a lost session, so the next statement opens a new one.
    async fn check<T>(&self, result: Result<T>) -> Result<T> {
        if matches!(result, Err(Error::ConnectionLost | Error::UnknownCommit)) {
            self.lose().await;
            self.in_transaction.store(false, Ordering::SeqCst);
        }
        result
    }

    /// Runs a read of Rowbook. It has no effect on the server, so it can run a second time.
    async fn read<T, F: Future<Output = Result<T>> + Send>(
        &self,
        work: impl Fn(Arc<dyn Driver>) -> F + Send + Sync,
    ) -> Result<T> {
        let _running = self.start();
        let session = self.live_session().await?;
        match self.check(work(session).await).await {
            Err(Error::ConnectionLost) => {
                let session = self.session().await?;
                self.check(work(session).await).await
            }
            result => result,
        }
    }

    pub async fn version(&self) -> Result<String> {
        self.read(|session| async move { session.version().await })
            .await
    }

    pub async fn databases(&self) -> Result<Databases> {
        self.read(|session| async move { session.databases().await })
            .await
    }

    pub async fn objects(&self) -> Result<Vec<DbObject>> {
        self.read(|session| async move { session.objects().await })
            .await
    }

    pub async fn columns(&self, table: &TableRef) -> Result<Vec<ColumnInfo>> {
        self.read(|session| async move { session.columns(table).await })
            .await
    }

    pub async fn foreign_keys(&self, table: &TableRef) -> Result<Vec<ForeignKey>> {
        self.read(|session| async move { session.foreign_keys(table).await })
            .await
    }

    pub async fn indexes(&self, table: &TableRef) -> Result<Vec<IndexInfo>> {
        self.read(|session| async move { session.indexes(table).await })
            .await
    }

    /// Runs one statement. Keeps a maximum of `max_rows` rows.
    pub async fn query(&self, sql: &str, max_rows: usize) -> Result<ResultSet> {
        let _running = self.start();
        let session = if self.in_transaction() {
            // A new session does not have the changes of the transaction, so do not change to it
            // without an error.
            self.session().await?
        } else {
            self.live_session().await?
        };
        // The statement can depend on `SET search_path` or on a temporary table.
        if self.lost_state.swap(false, Ordering::SeqCst) {
            return Err(Error::NewSession);
        }
        let is_plain_read = sql::can_stop_early(sql, self.dialect());
        if !is_plain_read {
            self.has_state.store(true, Ordering::SeqCst);
        }
        // A stop is an error for the server, and an error ends the work of a transaction.
        let stop_early = !self.in_transaction() && is_plain_read;
        self.unfinished.store(true, Ordering::SeqCst);
        let result = session.query(sql, max_rows, stop_early).await;
        self.unfinished.store(false, Ordering::SeqCst);
        if result.is_ok() && sql::can_change_database(sql, self.dialect()) {
            let current = session.databases().await?.current.unwrap_or_default();
            *self.database.lock().unwrap_or_else(|e| e.into_inner()) = current;
        }
        let open = match session.in_transaction() {
            None if result.is_ok() => sql::transaction_after(sql, self.dialect()),
            open => open,
        };
        // A read-only connection has nothing to commit.
        if self.config.safe_mode != SafeMode::ReadOnly
            && let Some(open) = open
        {
            self.in_transaction.store(open, Ordering::SeqCst);
        }
        let result = self.check(result).await;
        if matches!(result, Err(Error::ConnectionLost)) {
            // This error tells the user.
            self.lost_state.store(false, Ordering::SeqCst);
        }
        result
    }

    /// Writes all the rows of a query to a file. The query must only read, because the user does not
    /// expect that an export changes data.
    pub async fn export(&self, sql: &str, out: FileWriter) -> Result<u64> {
        let _running = self.start();
        let session = if self.in_transaction() {
            self.session().await?
        } else {
            self.live_session().await?
        };
        if self.lost_state.swap(false, Ordering::SeqCst) {
            return Err(Error::NewSession);
        }
        let result = session.export(sql, out).await;
        self.check(result).await
    }

    /// Adds the rows of a CSV file. If one row has a fault, no row goes to the table.
    pub async fn import_csv(&self, import: &CsvImport, progress: &Progress) -> Result<u64> {
        let _running = self.start();
        let session = self.live_session().await?;
        let commit = |on| self.committing.store(on, Ordering::SeqCst);
        let result = import
            .run(&*session, self.dialect(), progress, commit)
            .await;
        self.check(result).await
    }

    /// Runs the statements of a file. Use a connection that has no other work, because the file can
    /// change the settings of the session.
    pub async fn import_sql(&self, import: &SqlImport, progress: &Progress) -> Result<u64> {
        let _running = self.start();
        let session = self.live_session().await?;
        let commit = |on| self.committing.store(on, Ordering::SeqCst);
        let result = import.run(&*session, progress, commit).await;
        self.check(result).await
    }

    /// Runs all statements in one transaction. Each one must change exactly one row. If one
    /// statement fails, no statement has an effect. If a row of `checks` has other values now, the
    /// result is `Error::Conflicts`. Without checks, the statements replace the other values.
    pub async fn commit(&self, checks: &[RowCheck], statements: &[String]) -> Result<()> {
        let _running = self.start();
        let session = self.live_session().await?;
        self.committing.store(true, Ordering::SeqCst);
        let result = session.commit(checks, statements).await;
        self.committing.store(false, Ordering::SeqCst);
        self.check(result).await
    }

    /// `true` if the caller dropped a statement before its end.
    pub(crate) fn is_stopped(&self) -> bool {
        self.unfinished.load(Ordering::SeqCst) && !self.is_busy()
    }

    /// Stops the work on the server and closes the session.
    pub(crate) async fn stop(&self) -> Result<()> {
        match self.session.lock().await.take() {
            Some(session) => session.cancel().await,
            None => Ok(()),
        }
    }

    /// Stops the statement that runs now. It does not stop a commit.
    pub async fn cancel(&self) -> Result<()> {
        if !self.is_busy() || self.committing.load(Ordering::SeqCst) {
            return Ok(());
        }
        let session = self.session.lock().await.clone();
        match session {
            Some(session) => session.cancel().await,
            None => Ok(()),
        }
    }
}

async fn open(config: &ConnectionConfig, password: Option<&str>) -> Result<Arc<dyn Driver>> {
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

/// Collects all the conflicts, so the user can decide one time.
#[derive(Default)]
struct Conflicts(Vec<Conflict>);

impl Conflicts {
    fn add(&mut self, check: &RowCheck, result: ResultSet) -> Result<()> {
        self.0.extend(check.compare(result.rows)?);
        Ok(())
    }

    fn finish(self) -> Result<()> {
        match self.0.is_empty() {
            true => Ok(()),
            false => Err(Error::Conflicts(self.0)),
        }
    }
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

/// Reads rows with two columns: the name of a database, and `yes` if the session uses it.
fn list_databases(rows: &[Vec<Value>], yes: &str) -> Databases {
    let text = |value: &Value| value.display().unwrap_or_default();
    Databases {
        current: rows
            .iter()
            .find(|row| text(&row[1]) == yes)
            .map(|row| text(&row[0])),
        names: rows.iter().map(|row| text(&row[0])).collect(),
    }
}

/// Joins the rows of a catalog query, one for each column, into foreign keys. The order of a row
/// is: name of the key, column, schema, table, referenced column.
fn group_foreign_keys(
    rows: impl IntoIterator<Item = (String, String, Option<String>, String, String)>,
) -> Vec<ForeignKey> {
    let mut keys: Vec<(String, ForeignKey)> = Vec::new();
    for (name, column, schema, table, referenced) in rows {
        if keys.last().is_none_or(|(last, _)| *last != name) {
            let table = TableRef::new(schema.as_deref(), &table);
            let key = ForeignKey {
                columns: Vec::new(),
                table,
                references: Vec::new(),
            };
            keys.push((name, key));
        }
        if let Some((_, key)) = keys.last_mut() {
            key.columns.push(column);
            key.references.push(referenced);
        }
    }
    keys.into_iter().map(|(_, key)| key).collect()
}

/// Joins the rows of a catalog query, one for each column, into indexes. Each row has the index
/// with one column.
fn group_indexes(rows: impl IntoIterator<Item = IndexInfo>) -> Vec<IndexInfo> {
    let mut indexes: Vec<IndexInfo> = Vec::new();
    for row in rows {
        match indexes.last_mut() {
            Some(last) if last.name == row.name => last.columns.extend(row.columns),
            _ => indexes.push(row),
        }
    }
    // The sort keeps the order of the other indexes.
    indexes.sort_by_key(|index| !index.primary);
    indexes
}
