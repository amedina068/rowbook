use std::path::{Path, PathBuf};

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::{Dialect, Error, QueryStore, Result, sql};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TlsMode {
    Disabled,
    /// Uses TLS if the server supports it. Does not examine the certificate.
    #[default]
    Preferred,
    /// Always uses TLS. Does not examine the certificate.
    Required,
    /// Always uses TLS. The certificate must be valid for the host.
    VerifyFull,
}

impl TlsMode {
    pub const ALL: [TlsMode; 4] = [
        TlsMode::Preferred,
        TlsMode::Required,
        TlsMode::VerifyFull,
        TlsMode::Disabled,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TlsMode::Preferred => "If available",
            TlsMode::Required => "Always",
            TlsMode::VerifyFull => "Always, verify server",
            TlsMode::Disabled => "Never",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SafeMode {
    /// Runs all statements immediately.
    Off,
    /// Asks before each statement that writes.
    #[default]
    ConfirmWrites,
    /// Refuses all writes. The server session is also read-only.
    ReadOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Run,
    Confirm { no_where: bool },
    Refuse,
}

impl SafeMode {
    pub const ALL: [SafeMode; 3] = [SafeMode::ConfirmWrites, SafeMode::ReadOnly, SafeMode::Off];

    pub fn label(self) -> &'static str {
        match self {
            SafeMode::Off => "Run immediately",
            SafeMode::ConfirmWrites => "Ask before changes",
            SafeMode::ReadOnly => "Read-only",
        }
    }

    /// An UPDATE or a DELETE without WHERE always needs a confirmation.
    pub fn decide(self, statements: &[&str], dialect: Dialect) -> Decision {
        let risks: Vec<_> = statements.iter().map(|s| sql::risk(s, dialect)).collect();
        let writes = risks.iter().any(|risk| risk.writes);
        let no_where = risks.iter().any(|risk| risk.no_where);
        match self {
            SafeMode::ReadOnly if writes => Decision::Refuse,
            SafeMode::ConfirmWrites if writes => Decision::Confirm { no_where },
            _ if no_where => Decision::Confirm { no_where },
            _ => Decision::Run,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshConfig {
    /// A host name, or an alias from `~/.ssh/config`.
    pub host: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub port: Option<u16>,
}

/// A saved connection. The password is not here. See `secrets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionConfig {
    pub id: Uuid,
    pub name: String,
    pub dialect: Dialect,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub user: String,
    /// The database name. For SQLite, the path of the file.
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub tls: TlsMode,
    #[serde(default)]
    pub safe_mode: SafeMode,
    #[serde(default)]
    pub ssh: Option<SshConfig>,
}

impl ConnectionConfig {
    pub fn new(dialect: Dialect) -> Self {
        let sqlite = dialect == Dialect::Sqlite;
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            dialect,
            host: if sqlite { "" } else { "127.0.0.1" }.into(),
            port: dialect.default_port(),
            user: String::new(),
            database: String::new(),
            tls: TlsMode::default(),
            safe_mode: SafeMode::default(),
            ssh: None,
        }
    }

    /// Reads a connection URL. Returns the password apart from the configuration.
    pub fn from_url(text: &str) -> Result<(Self, Option<String>)> {
        let url = Url::parse(text.trim()).map_err(|error| Error::Url(error.to_string()))?;
        let dialect = match url.scheme() {
            "postgres" | "postgresql" => Dialect::Postgres,
            "mysql" | "mariadb" => Dialect::MySql,
            "sqlite" | "file" => Dialect::Sqlite,
            other => return Err(Error::Url(format!("Tablero does not support {other}://."))),
        };
        let decode = |text: &str| percent_decode_str(text).decode_utf8_lossy().into_owned();
        let mut config = Self::new(dialect);
        if dialect == Dialect::Sqlite {
            config.database = format!("{}{}", url.host_str().unwrap_or(""), decode(url.path()));
        } else {
            // The brackets of an IPv6 address are part of the URL, not of the address.
            let host = url.host_str().unwrap_or("127.0.0.1");
            config.host = decode(host.trim_start_matches('[').trim_end_matches(']'));
            config.port = url.port().unwrap_or(dialect.default_port());
            config.user = decode(url.username());
            config.database = decode(url.path().trim_start_matches('/'));
        }
        for (key, value) in url.query_pairs() {
            match (key.as_ref(), value.as_ref()) {
                ("name", name) => config.name = name.into(),
                ("sslmode", "disable") => config.tls = TlsMode::Disabled,
                ("sslmode", "require") => config.tls = TlsMode::Required,
                ("sslmode", "verify-ca" | "verify-full") => config.tls = TlsMode::VerifyFull,
                _ => {}
            }
        }
        Ok((config, url.password().map(decode)))
    }

    /// The name, or a description of the target if the name is empty.
    pub fn title(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.trim().into();
        }
        if self.dialect == Dialect::Sqlite {
            let path = Path::new(&self.database);
            return path
                .file_name()
                .map_or("SQLite".into(), |name| name.to_string_lossy().into_owned());
        }
        if self.database.is_empty() {
            self.host.clone()
        } else {
            self.database.clone()
        }
    }

    pub fn subtitle(&self) -> String {
        if self.dialect == Dialect::Sqlite {
            return self.database.clone();
        }
        let mut text = self.host.clone();
        if self.port != self.dialect.default_port() {
            text.push_str(&format!(":{}", self.port));
        }
        if !self.database.is_empty() {
            text.push_str(&format!("/{}", self.database));
        }
        text
    }
}

/// The file that contains the saved connections.
#[derive(Debug, Clone)]
pub struct ConnectionStore {
    path: PathBuf,
}

impl ConnectionStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// `TABLERO_CONFIG_DIR` replaces the default directory.
    pub fn default_location() -> Self {
        let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let directory = match std::env::var_os("TABLERO_CONFIG_DIR") {
            Some(directory) => directory.into(),
            None if cfg!(target_os = "macos") => home().join("Library/Application Support/Tablero"),
            None => home().join(".config/tablero"),
        };
        Self::new(directory.join("connections.json"))
    }

    fn file_error(&self, source: std::io::Error) -> Error {
        Error::File {
            path: self.path.display().to_string(),
            source,
        }
    }

    pub fn load(&self) -> Result<Vec<ConnectionConfig>> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(self.file_error(error)),
        };
        serde_json::from_str(&text).map_err(|error| Error::InvalidFile {
            path: self.path.display().to_string(),
            message: error.to_string(),
        })
    }

    /// Writes a new file and then replaces the old one, so a crash cannot damage the list.
    pub fn save(&self, connections: &[ConnectionConfig]) -> Result<()> {
        let text = serde_json::to_string_pretty(connections).expect("the config is valid JSON");
        write_private(&self.path, &text).map_err(|error| self.file_error(error))
    }

    /// The saved queries of a connection.
    pub fn queries(&self, id: Uuid) -> QueryStore {
        QueryStore::new(self.path.with_file_name("queries").join(id.to_string()))
    }
}

/// Writes a new file and then replaces the old one. Only the user can read the file.
pub(crate) fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let temporary = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(&temporary)?.write_all(text.as_bytes())?;
    std::fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_urls() {
        let (config, password) = ConnectionConfig::from_url(
            "postgresql://ana:p%40ss@db.example.com:6543/shop?sslmode=verify-full&name=Shop",
        )
        .unwrap();
        assert_eq!(password.as_deref(), Some("p@ss"));
        assert_eq!(
            (config.host.as_str(), config.port, config.user.as_str()),
            ("db.example.com", 6543, "ana")
        );
        assert_eq!(
            (config.title(), config.tls),
            ("Shop".into(), TlsMode::VerifyFull)
        );

        let (config, password) = ConnectionConfig::from_url("mysql://root@[::1]/a").unwrap();
        assert_eq!(
            (config.host.as_str(), config.port, password),
            ("::1", 3306, None)
        );

        let (config, _) = ConnectionConfig::from_url("sqlite:///tmp/a%20b.db").unwrap();
        assert_eq!(
            (config.database.as_str(), config.title()),
            ("/tmp/a b.db", "a b.db".into())
        );

        assert!(ConnectionConfig::from_url("redis://localhost").is_err());
        assert!(ConnectionConfig::from_url("localhost").is_err());
    }

    #[test]
    fn saves_and_loads_without_a_password() {
        let directory = tempfile::tempdir().unwrap();
        let store = ConnectionStore::new(directory.path().join("sub/connections.json"));
        assert!(store.load().unwrap().is_empty());
        let (config, _) = ConnectionConfig::from_url("mysql://root:hunter2@localhost/a").unwrap();
        store.save(std::slice::from_ref(&config)).unwrap();
        assert_eq!(store.load().unwrap(), [config]);
        assert!(
            !std::fs::read_to_string(&store.path)
                .unwrap()
                .contains("hunter2")
        );

        std::fs::write(&store.path, "{").unwrap();
        assert!(matches!(store.load(), Err(Error::InvalidFile { .. })));
    }

    #[test]
    fn safe_mode_decides() {
        let decide = |mode: SafeMode, sql| mode.decide(&[sql], Dialect::Postgres);
        let write = "insert into a values (1)";
        assert_eq!(decide(SafeMode::ReadOnly, "select 1"), Decision::Run);
        assert_eq!(decide(SafeMode::ReadOnly, write), Decision::Refuse);
        assert_eq!(
            decide(SafeMode::ConfirmWrites, write),
            Decision::Confirm { no_where: false }
        );
        assert_eq!(decide(SafeMode::Off, write), Decision::Run);
        assert_eq!(
            decide(SafeMode::Off, "update a set b = 1"),
            Decision::Confirm { no_where: true }
        );
    }
}
