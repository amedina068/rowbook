use std::path::{Path, PathBuf};

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::{Dialect, Error, QueryStore, Result, secrets, sql};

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
        let changes_data = statements
            .iter()
            .zip(&risks)
            .any(|(s, risk)| risk.writes && !sql::changes_only_session(s, dialect));
        let no_where = risks.iter().any(|risk| risk.no_where);
        match self {
            SafeMode::ReadOnly if writes => Decision::Refuse,
            SafeMode::ConfirmWrites if changes_data => Decision::Confirm { no_where },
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

/// A mark that helps the user to recognize a connection, for example red for production.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectionColor {
    Red,
    Orange,
    Green,
    Blue,
    Purple,
}

impl ConnectionColor {
    pub fn label(self) -> &'static str {
        match self {
            ConnectionColor::Red => "Red",
            ConnectionColor::Orange => "Orange",
            ConnectionColor::Green => "Green",
            ConnectionColor::Blue => "Blue",
            ConnectionColor::Purple => "Purple",
        }
    }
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
    #[serde(default)]
    pub color: Option<ConnectionColor>,
    /// An agent can read this database through `rowbook mcp`.
    #[serde(default)]
    pub agent_access: bool,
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
            color: None,
            agent_access: false,
        }
    }

    /// Reads a connection URL. Returns the password apart from the configuration.
    ///
    /// `postgres+ssh://deploy@server/user:password@host/database` also contains the SSH server.
    /// The host after the slash is the host that the SSH server sees.
    pub fn from_url(text: &str) -> Result<(Self, Option<String>)> {
        if let Some((scheme, rest)) = text.trim().split_once("+ssh://") {
            let missing = || Error::Url("Add the database after the SSH server.".into());
            let (server, database) = rest.split_once('/').ok_or_else(missing)?;
            let server = Url::parse(&format!("ssh://{server}"))
                .map_err(|error| Error::Url(error.to_string()))?;
            if server.password().is_some() {
                return Err(Error::Url(
                    "Rowbook signs in to SSH with a key. Remove the SSH password from the URL."
                        .into(),
                ));
            }
            let (mut config, password) = Self::from_url(&format!("{scheme}://{database}"))?;
            if config.dialect == Dialect::Sqlite {
                return Err(Error::Url("SQLite does not use SSH.".into()));
            }
            config.ssh = Some(SshConfig {
                host: server.host_str().ok_or_else(missing)?.into(),
                user: server.username().into(),
                port: server.port(),
            });
            return Ok((config, password));
        }
        let url = Url::parse(text.trim()).map_err(|error| Error::Url(error.to_string()))?;
        let dialect = match url.scheme() {
            "postgres" | "postgresql" => Dialect::Postgres,
            "mysql" | "mariadb" => Dialect::MySql,
            "sqlite" | "file" => Dialect::Sqlite,
            other => return Err(Error::Url(format!("Rowbook does not support {other}://."))),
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
            match (key.to_lowercase().as_str(), value.as_ref()) {
                ("name", name) => config.name = name.into(),
                // PostgreSQL uses `sslmode`, and MySQL uses `ssl-mode`.
                ("sslmode" | "ssl-mode" | "ssl_mode", mode) => config.tls = tls_mode(mode)?,
                // Without this, the connection could be less safe than the URL says.
                (key, _) if key.contains("ssl") || key.contains("tls") => {
                    return Err(Error::Url(format!(
                        "Rowbook does not know the option {key}. Use sslmode=require or \
                         sslmode=verify-full."
                    )));
                }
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
            format!("{} on {}", self.dialect.label(), self.host)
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
        // The password goes through this server.
        if let Some(ssh) = &self.ssh {
            text.push_str(&format!(" via {}", ssh.host));
        }
        text
    }

    /// `true` if the two connections open the same database in the same way.
    pub fn has_same_target(&self, other: &Self) -> bool {
        secrets::is_same(self, other) && self.database == other.database
    }
}

/// The names of the servers in `~/.ssh/config`. A pattern such as `*.example.com` is not a name.
pub fn ssh_hosts() -> Vec<String> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let text = std::fs::read_to_string(home.join(".ssh/config")).unwrap_or_default();
    read_ssh_hosts(&text)
}

fn read_ssh_hosts(text: &str) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for line in text.lines() {
        // Both `Host web` and `Host=web` are correct.
        let mut words = line.split(|c: char| c.is_whitespace() || c == '=');
        let mut words = words.by_ref().filter(|word| !word.is_empty());
        if !words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("host"))
        {
            continue;
        }
        for host in words {
            let is_name = !host.contains(['*', '?', '!', '"', '#']);
            if is_name && !hosts.iter().any(|known| known == host) {
                hosts.push(host.into());
            }
        }
    }
    hosts
}

/// An unknown value is an error. Without it, the connection could be less safe than the URL says.
fn tls_mode(text: &str) -> Result<TlsMode> {
    Ok(match text.to_lowercase().replace('_', "-").as_str() {
        "disable" | "disabled" => TlsMode::Disabled,
        "allow" | "prefer" | "preferred" => TlsMode::Preferred,
        "require" | "required" => TlsMode::Required,
        "verify-ca" | "verify-full" | "verify-identity" => TlsMode::VerifyFull,
        _ => {
            return Err(Error::Url(format!(
                "Rowbook does not know the TLS mode “{text}”."
            )));
        }
    })
}

const AGENT_SETTINGS: &str = "agents.json";

#[derive(Serialize, Deserialize)]
struct AgentSettings {
    manage_connections: bool,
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

    /// `ROWBOOK_CONFIG_DIR` replaces the default directory.
    pub fn default_location() -> Self {
        let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let directory = match std::env::var_os("ROWBOOK_CONFIG_DIR") {
            Some(directory) => directory.into(),
            None if cfg!(target_os = "macos") => home().join("Library/Application Support/Rowbook"),
            None => home().join(".config/rowbook"),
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

    /// Changes the list. A second window or an agent can change it at the same time, so this
    /// function locks the file and reads it again. Returns the new list.
    pub fn change(
        &self,
        change: impl FnOnce(&mut Vec<ConnectionConfig>),
    ) -> Result<Vec<ConnectionConfig>> {
        let path = self.path.with_extension("lock");
        let lock = || {
            if let Some(directory) = path.parent() {
                std::fs::create_dir_all(directory)?;
            }
            let file = std::fs::File::create(&path)?;
            file.lock()?;
            Ok(file)
        };
        // The lock ends when this value goes away.
        let _lock = lock().map_err(|error| self.file_error(error))?;
        let mut connections = self.load()?;
        change(&mut connections);
        self.save(&connections)?;
        Ok(connections)
    }

    /// Adds a connection, or replaces the one with the same ID. Returns the new list.
    ///
    /// This does not share a database with agents. The user shared one database, so a different
    /// one needs a new decision.
    pub fn put(&self, config: &ConnectionConfig) -> Result<Vec<ConnectionConfig>> {
        self.change(|connections| {
            let old = connections.iter_mut().find(|item| item.id == config.id);
            let new = ConnectionConfig {
                agent_access: old
                    .as_ref()
                    .is_some_and(|old| old.agent_access && old.has_same_target(config)),
                ..config.clone()
            };
            match old {
                Some(old) => *old = new,
                None => connections.push(new),
            }
        })
    }

    /// Writes a copy of a connection in the folder `removed`, so the user can get it back.
    /// Returns the new folder of the copy.
    pub fn keep_copy(&self, config: &ConnectionConfig) -> Result<PathBuf> {
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis());
        let folder = self
            .path
            .with_file_name("removed")
            .join(format!("{time}-{}", config.id));
        let text = serde_json::to_string_pretty(config).expect("the config is valid JSON");
        write_private(&folder.join("connection.json"), &text)
            .map_err(|error| self.file_error(error))?;
        Ok(folder)
    }

    /// Removes a connection from the list, but keeps a copy of it and its queries.
    pub fn set_aside(&self, config: &ConnectionConfig) -> Result<PathBuf> {
        let folder = self.keep_copy(config)?;
        let queries = self
            .path
            .with_file_name("queries")
            .join(config.id.to_string());
        match std::fs::rename(queries, folder.join("queries")) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(self.file_error(error));
            }
            _ => {}
        }
        self.change(|connections| connections.retain(|item| item.id != config.id))?;
        Ok(folder)
    }

    /// `true` if the user lets agents add, change, and remove connections. A file that is missing
    /// or damaged gives no permission.
    pub fn agents_can_manage(&self) -> bool {
        std::fs::read_to_string(self.path.with_file_name(AGENT_SETTINGS))
            .ok()
            .and_then(|text| serde_json::from_str::<AgentSettings>(&text).ok())
            .is_some_and(|settings| settings.manage_connections)
    }

    pub fn set_agents_can_manage(&self, on: bool) -> Result<()> {
        let settings = AgentSettings {
            manage_connections: on,
        };
        let text = serde_json::to_string(&settings).expect("the settings are valid JSON");
        write_private(&self.path.with_file_name(AGENT_SETTINGS), &text)
            .map_err(|error| self.file_error(error))
    }

    /// Lets agents read a connection, or stops them. Returns the new list.
    pub fn set_agent_access(&self, id: Uuid, on: bool) -> Result<Vec<ConnectionConfig>> {
        self.change(|connections| {
            for config in connections.iter_mut().filter(|config| config.id == id) {
                config.agent_access = on;
            }
        })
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
    // Two processes can write at the same time.
    let temporary = path.with_extension(format!("{}.new", Uuid::new_v4().simple()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let result = options
        .open(&temporary)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_names_of_the_ssh_servers() {
        let text =
            "Host web db\n  HostName 10.0.0.1\nhost=jump\n# Host no\nHost *.corp !x\nHost web";
        assert_eq!(read_ssh_hosts(text), ["web", "db", "jump"]);
    }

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

        for (query, expected) in [
            ("sslmode=require", TlsMode::Required),
            ("ssl-mode=REQUIRED", TlsMode::Required),
            ("ssl-mode=VERIFY_IDENTITY", TlsMode::VerifyFull),
            ("ssl_mode=VERIFY_IDENTITY", TlsMode::VerifyFull),
            ("SslMode=verify-ca", TlsMode::VerifyFull),
            ("sslmode=prefer", TlsMode::Preferred),
        ] {
            let url = format!("mysql://root@db.example.com/a?{query}");
            assert_eq!(ConnectionConfig::from_url(&url).unwrap().0.tls, expected);
        }
        for query in ["ssl-mode=stricter", "ssl=true", "tlsMode=1"] {
            let url = format!("mysql://a/b?{query}");
            assert!(ConnectionConfig::from_url(&url).is_err(), "{query}");
        }

        let (config, password) = ConnectionConfig::from_url(
            "postgres+ssh://deploy@web.example.com:2222/ana:secret@10.0.0.5/shop?sslmode=require",
        )
        .unwrap();
        let ssh = config.ssh.unwrap();
        assert_eq!(
            (ssh.host.as_str(), ssh.user.as_str(), ssh.port),
            ("web.example.com", "deploy", Some(2222))
        );
        assert_eq!(
            (config.host.as_str(), config.user.as_str(), config.port),
            ("10.0.0.5", "ana", 5432)
        );
        assert_eq!(password.as_deref(), Some("secret"));
        assert!(ConnectionConfig::from_url("mysql+ssh://web.example.com").is_err());
        assert!(ConnectionConfig::from_url("mysql+ssh://a:b@web/root@db/x").is_err());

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
    fn two_writers_do_not_lose_a_change() {
        let directory = tempfile::tempdir().unwrap();
        let store = ConnectionStore::new(directory.path().join("sub/connections.json"));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..10 {
                        store.put(&ConnectionConfig::new(Dialect::MySql)).unwrap();
                    }
                });
            }
        });
        assert_eq!(store.load().unwrap().len(), 80);
    }

    #[test]
    fn an_old_copy_does_not_share_a_removed_connection() {
        let directory = tempfile::tempdir().unwrap();
        let store = ConnectionStore::new(directory.path().join("connections.json"));
        let mut config = ConnectionConfig::new(Dialect::MySql);
        config.agent_access = true;
        assert!(!store.put(&config).unwrap()[0].agent_access);
        assert!(store.set_agent_access(config.id, true).unwrap()[0].agent_access);
        assert!(store.put(&config).unwrap()[0].agent_access);
        config.database = "other".into();
        assert!(!store.put(&config).unwrap()[0].agent_access);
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
