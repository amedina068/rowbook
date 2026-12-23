pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Database(String),
    #[error(
        "The server did not answer in {0} seconds. Make sure that the host and the port are correct."
    )]
    Timeout(u64),
    #[error("The connection to the server was lost. Try again to open a new one.")]
    ConnectionLost,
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
    #[error("The filter must be one condition, without a semicolon.")]
    InvalidFilter,
    #[error("The value contains a NUL character. The database cannot store it as text.")]
    NulCharacter,
    #[error(
        "The table {0} has no primary key. Tablero cannot identify its rows, so they are read-only."
    )]
    NoPrimaryKey(String),
    #[error(
        "The statement changed {actual} rows, but it must change exactly 1. Tablero rolled back all changes.\n{statement}"
    )]
    UnexpectedRowCount { actual: u64, statement: String },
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
            let mut text = db.message().to_string();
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
            mysql_async::Error::Server(server) => Error::Database(server.message),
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
        Error::Database(error.to_string())
    }
}
