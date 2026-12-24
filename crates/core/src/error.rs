use crate::Conflict;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Database(String),
    #[error(
        "The server did not answer in {0} seconds. Make sure that the host and the port are correct."
    )]
    Timeout(u64),
    #[error(
        "Rowbook cannot reach the server. Make sure that the server runs, and that the host and the port are correct."
    )]
    Unreachable,
    #[error(
        "No database is selected. Choose one in the sidebar, or write the table as database.table."
    )]
    NoDatabase,
    #[error("There is no file at {0}. Select Choose… to find the database.")]
    NoFile(String),
    /// An error before the first statement. It can contain the address or the user name.
    #[error(transparent)]
    Open(Box<Error>),
    #[error("The connection to the server was lost. Try again to open a new one.")]
    ConnectionLost,
    #[error(
        "The connection was lost, and Rowbook opened a new one. This statement did not run. Temporary tables and the settings from SET are gone. Run the statement again if it does not need them."
    )]
    NewSession,
    #[error(
        "The connection was lost during the save, so the result is not known. Refresh the table before you save again."
    )]
    UnknownCommit,
    #[error(
        "{0}\nThis table does not support transactions, so a part of the changes can be in the database. Refresh the table."
    )]
    PartialCommit(String),
    #[error("The SSH tunnel failed. {0}")]
    Tunnel(String),
    #[error("The connection URL is not valid. {0}")]
    Url(String),
    /// The text already says where the fault is and what is in the database.
    #[error("{0}")]
    Import(String),
    #[error("You stopped this statement.")]
    Stopped,
    #[error("The filter must be one condition, without a semicolon.")]
    InvalidFilter,
    #[error("The value contains a NUL character. The database cannot store it as text.")]
    NulCharacter,
    #[error(
        "The table {0} has no primary key. Rowbook cannot identify its rows, so they are read-only."
    )]
    NoPrimaryKey(String),
    #[error(
        "The statement changed {actual} rows, but it must change exactly 1. Rowbook rolled back all changes.\n{statement}"
    )]
    UnexpectedRowCount { actual: u64, statement: String },
    /// Another program changed values that the user also changed.
    #[error("Another program changed the same rows after you loaded them.")]
    Conflicts(Vec<Conflict>),
    #[error(
        "The row with {0} is not in the table any more. Undo your change of this row, or discard all changes."
    )]
    RowGone(String),
    #[error("The keychain returned an error. {0}")]
    Keychain(String),
    #[error("{path}: {source}")]
    File {
        path: String,
        source: std::io::Error,
    },
    #[error("The file {path} is not valid. {message}")]
    InvalidFile { path: String, message: String },
}

impl Error {
    /// Adds the statement that failed, because a save can contain many.
    pub(crate) fn in_statement(self, statement: &str) -> Self {
        const MAX: usize = 300;
        let Error::Database(message) = self else {
            return self;
        };
        let start: String = statement.chars().take(MAX).collect();
        let end = if start.len() < statement.len() {
            "…"
        } else {
            ""
        };
        Error::Database(format!("{message}\n{start}{end}"))
    }
}

/// The databases say that something is locked, but not what the user can do.
fn with_lock_hint(mut text: String) -> String {
    let locks = ["database is locked", "lock timeout", "Lock wait timeout"];
    if locks.iter().any(|lock| text.contains(lock)) {
        text.push_str(
            ".\nAn open transaction uses these rows. If it is in one of your queries, commit it or \
             roll it back. Then try again.",
        );
    }
    text
}

impl From<tokio_postgres::Error> for Error {
    fn from(error: tokio_postgres::Error) -> Self {
        let source = std::error::Error::source(&error);
        let is_io = source.is_some_and(|source| source.is::<std::io::Error>());
        // The server sends these codes before it closes the session.
        let is_shutdown = error
            .code()
            .is_some_and(|code| matches!(code.code(), "57P01" | "57P02" | "57P05"));
        if error.is_closed() || is_io || is_shutdown {
            return Error::ConnectionLost;
        }
        // The Display text of the driver is only "db error". The useful text is in the source.
        if let Some(db) = error.as_db_error() {
            if db.message().contains("due to user request") {
                return Error::Stopped;
            }
            let mut text = with_lock_hint(db.message().to_string());
            for (label, part) in [("Detail", db.detail()), ("Hint", db.hint())] {
                if let Some(part) = part {
                    text.push_str(&format!("\n{label}: {part}"));
                }
            }
            return Error::Database(text);
        }
        let mut text = error.to_string();
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            text.push_str(&format!(": {cause}"));
            source = cause.source();
        }
        Error::Database(text)
    }
}

impl From<mysql_async::Error> for Error {
    fn from(error: mysql_async::Error) -> Self {
        match error {
            // ER_QUERY_INTERRUPTED
            mysql_async::Error::Server(server) if server.code == 1317 => Error::Stopped,
            // ER_NO_DB_ERROR
            mysql_async::Error::Server(server) if server.code == 1046 => Error::NoDatabase,
            mysql_async::Error::Server(server) => Error::Database(with_lock_hint(server.message)),
            mysql_async::Error::Io(_)
            | mysql_async::Error::Driver(mysql_async::DriverError::ConnectionClosed) => {
                Error::ConnectionLost
            }
            other => Error::Database(other.to_string()),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        if error.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
            return Error::Stopped;
        }
        let mut text = with_lock_hint(match &error {
            rusqlite::Error::SqlInputError {
                msg, sql, offset, ..
            } if sql.trim().contains('\n') => {
                let before = sql.bytes().take(usize::try_from(*offset).unwrap_or(0));
                let line = before.filter(|byte| *byte == b'\n').count() + 1;
                format!("{msg} (line {line})")
            }
            rusqlite::Error::SqlInputError { msg, .. } => msg.clone(),
            error => error.to_string(),
        });
        // Other databases name the table. SQLite gives only this text.
        if text.contains("FOREIGN KEY constraint failed") {
            text.push_str(
                ".\nAnother table still uses this row, or the new value is not in the table that \
                 the column refers to.",
            );
        }
        Error::Database(text)
    }
}
