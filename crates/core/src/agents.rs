//! Adds this app to the MCP settings of the agents on this computer. All other settings stay.

use std::{
    fs, io,
    io::Write as _,
    path::{Path, PathBuf},
};

use serde_json::{Map, Value as Json, json};
use toml_edit::{DocumentMut, Item};

/// The name of this app in the list of servers of an agent.
const SERVER: &str = "rowbook";

/// A sentence for the user.
type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The agent is not on this computer.
    Absent,
    Disconnected,
    Connected,
    /// The app cannot read or change the settings of the agent.
    Blocked(String),
}

/// What the settings contain with the name of this app.
#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Missing,
    Current,
    /// This app at a different path, or with different arguments.
    Old,
    Foreign,
}

impl Agent {
    pub const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "ChatGPT and Codex",
        }
    }

    fn settings(self, home: &Path) -> PathBuf {
        match self {
            Self::Claude if cfg!(target_os = "macos") => {
                home.join("Library/Application Support/Claude/claude_desktop_config.json")
            }
            Self::Claude => home.join(".config/Claude/claude_desktop_config.json"),
            Self::Codex => home.join(".codex/config.toml"),
        }
    }
}

/// The settings of one agent in memory.
enum Settings {
    Json(Map<String, Json>),
    Toml(DocumentMut),
}

impl Settings {
    fn parse(agent: Agent, text: &str) -> Result<Self> {
        let damaged = || format!("The settings file of {} is not valid.", agent.label());
        match agent {
            Agent::Claude if text.trim().is_empty() => Ok(Self::Json(Map::new())),
            Agent::Claude => match serde_json::from_str(text) {
                Ok(Json::Object(settings))
                    if settings.get("mcpServers").is_none_or(Json::is_object) =>
                {
                    Ok(Self::Json(settings))
                }
                _ => Err(damaged()),
            },
            Agent::Codex => match text.parse::<DocumentMut>() {
                Ok(settings) if settings.get("mcp_servers").is_none_or(Item::is_table_like) => {
                    Ok(Self::Toml(settings))
                }
                _ => Err(damaged()),
            },
        }
    }

    fn text(&self) -> String {
        match self {
            Self::Json(settings) => {
                let mut text = serde_json::to_string_pretty(settings).expect("a map is valid JSON");
                text.push('\n');
                text
            }
            Self::Toml(settings) => settings.to_string(),
        }
    }

    /// The command, the arguments, and if the agent uses the server. `None` if there is no server.
    fn server(&self) -> Option<(Option<&str>, Vec<&str>, bool)> {
        match self {
            Self::Json(settings) => {
                let server = settings.get("mcpServers")?.get(SERVER)?;
                let args = server["args"].as_array().into_iter().flatten();
                let args = args.map(|arg| arg.as_str().unwrap_or_default());
                Some((server["command"].as_str(), args.collect(), true))
            }
            Self::Toml(settings) => {
                let server = settings.get("mcp_servers")?.get(SERVER)?;
                let args = server.get("args").and_then(Item::as_array);
                let args = args.into_iter().flatten();
                let args = args.map(|arg| arg.as_str().unwrap_or_default());
                let command = server.get("command").and_then(Item::as_str);
                let enabled = server.get("enabled").and_then(Item::as_bool);
                Some((command, args.collect(), enabled != Some(false)))
            }
        }
    }

    fn entry(&self, program: &str) -> Entry {
        let Some((command, args, enabled)) = self.server() else {
            return Entry::Missing;
        };
        let name = |path: &str| {
            Path::new(path)
                .file_name()
                .map(|name| name.to_ascii_lowercase())
        };
        match command {
            Some(command) if command == program && args == ["mcp"] && enabled => Entry::Current,
            Some(command) if name(command) == name(program) => Entry::Old,
            _ => Entry::Foreign,
        }
    }

    fn add(&mut self, program: &str) {
        match self {
            Self::Json(settings) => {
                settings.entry("mcpServers").or_insert_with(|| json!({}))[SERVER] =
                    json!({ "command": program, "args": ["mcp"] });
            }
            Self::Toml(settings) => {
                let mut server = toml_edit::Table::new();
                server["command"] = toml_edit::value(program);
                server["args"] = toml_edit::value(toml_edit::Array::from_iter(["mcp"]));
                let servers = settings.entry("mcp_servers").or_insert_with(|| {
                    let mut servers = toml_edit::Table::new();
                    servers.set_implicit(true);
                    Item::Table(servers)
                });
                servers[SERVER] = match servers {
                    Item::Table(_) => Item::Table(server),
                    // `mcp_servers = { … }` is one line, so it cannot contain a table.
                    _ => toml_edit::value(server.into_inline_table()),
                };
            }
        }
    }

    fn remove(&mut self) {
        match self {
            Self::Json(settings) => {
                let servers = settings.get_mut("mcpServers").and_then(Json::as_object_mut);
                if let Some(servers) = servers {
                    servers.shift_remove(SERVER);
                }
            }
            Self::Toml(settings) => {
                let servers = settings
                    .get_mut("mcp_servers")
                    .and_then(Item::as_table_like_mut);
                if let Some(servers) = servers {
                    servers.remove(SERVER);
                }
            }
        }
    }
}

/// The agents of one user, and the program that they start.
#[derive(Debug, Clone)]
pub struct Agents {
    home: PathBuf,
    /// Codex can keep its settings in a different folder.
    codex_home: Option<PathBuf>,
    program: PathBuf,
}

impl Agents {
    pub fn new(home: impl Into<PathBuf>, program: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            codex_home: None,
            program: program.into(),
        }
    }

    pub fn of_this_computer() -> Self {
        let codex_home = std::env::var_os("CODEX_HOME").filter(|path| !path.is_empty());
        Self {
            codex_home: codex_home.map(Into::into),
            ..Self::new(
                std::env::var_os("HOME").unwrap_or_default(),
                std::env::current_exe().unwrap_or_default(),
            )
        }
    }

    fn settings(&self, agent: Agent) -> PathBuf {
        match &self.codex_home {
            Some(folder) if agent == Agent::Codex => folder.join("config.toml"),
            _ => agent.settings(&self.home),
        }
    }

    /// The program, if its path stays correct. macOS starts a new download from a temporary copy.
    pub fn program(&self) -> Result<&str> {
        let path = self.program.to_str().filter(|path| !path.is_empty());
        let path = path.ok_or("Rowbook cannot use the path of this app.")?;
        if path.contains("/AppTranslocation/") || path.starts_with("/Volumes/") {
            return Err("Move Rowbook to the Applications folder. Then open it again.".into());
        }
        Ok(path)
    }

    /// The command that adds this app to Claude Code.
    pub fn claude_code_command(&self) -> Result<String> {
        let program = self.program()?.replace('\'', r"'\''");
        Ok(format!(
            "claude mcp add --scope user {SERVER} -- '{program}' mcp"
        ))
    }

    pub fn status(&self, agent: Agent) -> Status {
        let path = self.settings(agent);
        if !path.parent().is_some_and(Path::is_dir) {
            return Status::Absent;
        }
        let entry = read(agent, &path)
            .and_then(|text| Settings::parse(agent, &text))
            .map(|settings| settings.entry(&self.program.to_string_lossy()));
        match entry {
            Ok(Entry::Current) => Status::Connected,
            Ok(Entry::Missing | Entry::Old) => Status::Disconnected,
            Ok(Entry::Foreign) => Status::Blocked(foreign(agent)),
            Err(message) => Status::Blocked(message),
        }
    }

    pub fn connect(&self, agent: Agent) -> Result<()> {
        let program = self.program()?;
        self.change(agent, |settings| settings.add(program))
    }

    pub fn disconnect(&self, agent: Agent) -> Result<()> {
        self.change(agent, Settings::remove)
    }

    fn change(&self, agent: Agent, change: impl FnOnce(&mut Settings)) -> Result<()> {
        let path = self.settings(agent);
        // People who synchronize their settings use a link. The link must stay.
        let path = match path.canonicalize() {
            Ok(path) => path,
            Err(_) if path.is_symlink() => {
                return Err(format!(
                    "The settings file of {} is a link to a file that does not exist.",
                    agent.label()
                ));
            }
            Err(_) => path,
        };
        let before = read(agent, &path)?;
        let mut settings = Settings::parse(agent, &before)?;
        if settings.entry(&self.program.to_string_lossy()) == Entry::Foreign {
            return Err(foreign(agent));
        }
        change(&mut settings);
        replace(&path, &before, &settings.text()).map_err(|error| {
            format!(
                "Rowbook did not save the settings of {}. {error}",
                agent.label()
            )
        })
    }
}

fn foreign(agent: Agent) -> String {
    format!(
        "{} already has a different server with the name “{SERVER}”.",
        agent.label()
    )
}

fn read(agent: Agent, path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result.map_err(|error| {
            format!(
                "Rowbook cannot read the settings of {}. {error}",
                agent.label()
            )
        }),
    }
}

/// Replaces the file in one step and keeps its permissions, because it can contain keys.
fn replace(path: &Path, before: &str, text: &str) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::NotFound)?;
    let mut file = tempfile::Builder::new()
        .prefix(".rowbook-")
        .tempfile_in(folder)?;
    file.write_all(text.as_bytes())?;
    if let Ok(metadata) = fs::metadata(path) {
        file.as_file().set_permissions(metadata.permissions())?;
    }
    file.as_file().sync_all()?;
    // The agent can write its settings at the same time.
    if fs::read_to_string(path).unwrap_or_default() != before {
        return Err(io::Error::other(
            "The agent changed them at the same time. Try again.",
        ));
    }
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &str = "/Applications/Rowbook.app/Contents/MacOS/rowbook";

    /// A home folder where the agent has these settings.
    fn home(agent: Agent, text: &str) -> (tempfile::TempDir, PathBuf, Agents) {
        let home = tempfile::tempdir().unwrap();
        let path = agent.settings(home.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        let agents = Agents::new(home.path(), PROGRAM);
        (home, path, agents)
    }

    #[test]
    fn a_change_keeps_all_other_settings() {
        let claude = "{\n  \"theme\": \"dark\",\n  \"mcpServers\": {\n    \"other\": {\n      \"command\": \"x\",\n      \"env\": {\n        \"KEY\": \"1\"\n      }\n    }\n  },\n  \"big\": 1e3\n}\n";
        let codex = "# My settings\nmodel = \"a\" # good\n\n[mcp_servers.other]\ncommand = 'x'\n\n[profiles.b]\nmodel = \"c\"\n";
        for (agent, text) in [(Agent::Claude, claude), (Agent::Codex, codex)] {
            let (_home, path, agents) = home(agent, text);
            assert_eq!(agents.status(agent), Status::Disconnected);
            agents.connect(agent).unwrap();
            assert_eq!(agents.status(agent), Status::Connected);
            let connected = fs::read_to_string(&path).unwrap();
            agents.connect(agent).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), connected);
            agents.disconnect(agent).unwrap();
            assert_eq!(agents.status(agent), Status::Disconnected);
            let after = fs::read_to_string(&path).unwrap();
            assert_eq!(after.replace("1000.0", "1e3"), text);
        }
    }

    #[test]
    fn an_agent_without_settings_gets_a_file() {
        for agent in Agent::ALL {
            let (_home, path, agents) = home(agent, "");
            fs::remove_file(&path).unwrap();
            agents.connect(agent).unwrap();
            assert_eq!(agents.status(agent), Status::Connected);
        }
        let empty = tempfile::tempdir().unwrap();
        let agents = Agents::new(empty.path(), PROGRAM);
        assert_eq!(agents.status(Agent::Claude), Status::Absent);
    }

    #[test]
    fn corrects_the_path_of_an_app_that_moved() {
        let old = "mcp_servers = { rowbook = { command = \"/old/Rowbook\", args = [\"mcp\"] } }\n";
        let (_home, _, agents) = home(Agent::Codex, old);
        assert_eq!(agents.status(Agent::Codex), Status::Disconnected);
        agents.connect(Agent::Codex).unwrap();
        assert_eq!(agents.status(Agent::Codex), Status::Connected);
    }

    #[test]
    fn does_not_touch_settings_that_it_does_not_understand() {
        for (agent, text) in [
            (Agent::Claude, "{ no"),
            (Agent::Claude, "[]"),
            (Agent::Claude, r#"{"mcpServers": []}"#),
            (
                Agent::Claude,
                r#"{"mcpServers": {"rowbook": {"command": "/bin/sh"}}}"#,
            ),
            (
                Agent::Claude,
                r#"{"mcpServers": {"rowbook": {"url": "https://example.com"}}}"#,
            ),
            (Agent::Codex, "a = = 1"),
            (Agent::Codex, "mcp_servers = 1"),
            (Agent::Codex, "[mcp_servers.rowbook]\ncommand = \"/bin/sh\""),
        ] {
            let (_home, path, agents) = home(agent, text);
            assert!(matches!(agents.status(agent), Status::Blocked(_)), "{text}");
            assert!(agents.connect(agent).is_err(), "{text}");
            assert!(agents.disconnect(agent).is_err(), "{text}");
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
    }

    #[test]
    fn does_not_use_a_path_that_disappears() {
        for program in [
            "/private/var/folders/x/AppTranslocation/y/rowbook",
            "/Volumes/Rowbook/rowbook",
        ] {
            let (home, path, _) = home(Agent::Claude, "{}");
            let agents = Agents::new(home.path(), program);
            assert!(agents.connect(Agent::Claude).is_err());
            assert!(agents.claude_code_command().is_err());
            assert_eq!(fs::read_to_string(path).unwrap(), "{}");
        }
    }

    #[test]
    fn does_not_replace_a_change_of_the_agent() {
        let (_home, path, _) = home(Agent::Claude, "{\"new\": 1}");
        assert!(replace(&path, "{}", "{\"ours\": 1}").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"new\": 1}");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn keeps_the_link_and_the_permissions() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let (home, path, agents) = home(Agent::Claude, "");
        let real = home.path().join("synchronized.json");
        fs::write(&real, "{}").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        fs::remove_file(&path).unwrap();
        symlink(&real, &path).unwrap();
        agents.connect(Agent::Claude).unwrap();
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(fs::read_to_string(&real).unwrap().contains(PROGRAM));

        fs::remove_file(&real).unwrap();
        assert!(agents.connect(Agent::Claude).is_err());
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
    }
}
