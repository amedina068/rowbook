pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Database(String),
    #[error(
        "The server did not answer in {0} seconds. Make sure that the host and the port are correct."
    )]
    Timeout(u64),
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
        Error::Database(match error {
            mysql_async::Error::Server(server) => server.message,
            other => other.to_string(),
        })
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error::Database(error.to_string())
    }
}
