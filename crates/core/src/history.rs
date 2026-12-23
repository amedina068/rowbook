//! The statements that the user ran in one connection. The file has one JSON object in each line.

use std::{
    collections::HashSet,
    io::Write as _,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{Dialect, Result, config::write_private, queries::file_error, sql};

pub(crate) const FILE: &str = "history.jsonl";
/// The largest statement that the history keeps. A larger one is usually data, not a query.
const MAX_SQL: usize = 64 * 1024;
/// If the file is larger, Rowbook removes the oldest half.
const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// The number of rows on the screen, and `true` if there are more.
    Rows(u64, bool),
    Changed(u64),
    Failed,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Seconds since 1970.
    pub time: u64,
    /// Empty for SQLite.
    pub database: String,
    pub sql: String,
    pub outcome: Outcome,
}

pub fn now() -> u64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.map_or(0, |time| time.as_secs())
}

/// `true` if the statement can contain a password. The history is a text file, so such a statement
/// must not go there.
fn has_secret(statement: &str, dialect: Dialect) -> bool {
    let text = statement.to_lowercase();
    let names_secret = ["password", "identified", "secret", "pragma key"]
        .iter()
        .any(|word| text.contains(word));
    // `SELECT password FROM users` is a normal query.
    names_secret && (!sql::can_stop_early(statement, dialect) || text.contains("password="))
}

/// Adds the statement at the end. Two windows can write at the same time.
pub(crate) fn add(path: &Path, entry: &HistoryEntry, dialect: Dialect) -> Result<()> {
    if entry.sql.len() > MAX_SQL || has_secret(&entry.sql, dialect) {
        return Ok(());
    }
    let line = serde_json::to_string(entry).expect("the entry is valid JSON") + "\n";
    let write = || {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(path)?;
        file.write_all(line.as_bytes())?;
        if file.metadata()?.len() > MAX_FILE {
            let text = std::fs::read_to_string(path)?;
            let half = text.len() - MAX_FILE as usize / 2;
            let start = text.as_bytes()[half..].iter().position(|b| *b == b'\n');
            write_private(path, &text[start.map_or(0, |start| half + start + 1)..])?;
        }
        Ok(())
    };
    write().map_err(|error| file_error(path, error))
}

/// The newest statement comes first. A statement that ran many times is there one time.
pub(crate) fn load(path: &Path) -> Result<Vec<HistoryEntry>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(file_error(path, error)),
    };
    let mut seen = HashSet::new();
    // A line that is not complete does not hide the other lines.
    let entries = text.lines().rev().filter_map(|line| {
        let entry: HistoryEntry = serde_json::from_str(line).ok()?;
        let is_new = seen.insert((entry.sql.clone(), entry.database.clone()));
        is_new.then_some(entry)
    });
    Ok(entries.take(MAX_ENTRIES).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(sql: &str) -> HistoryEntry {
        HistoryEntry {
            time: now(),
            database: "shop".into(),
            sql: sql.into(),
            outcome: Outcome::Rows(3, false),
        }
    }

    #[test]
    fn the_newest_statement_is_first() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new").join(FILE);
        assert_eq!(load(&path).unwrap(), []);
        for sql in ["select 1", "select 'a\nb'", "select 1"] {
            add(&path, &entry(sql), Dialect::Sqlite).unwrap();
        }
        let mut file = std::fs::OpenOptions::new();
        let mut file = file.append(true).open(&path).unwrap();
        file.write_all(b"{\"time\": 1, \"da").unwrap();
        let found: Vec<_> = load(&path).unwrap().into_iter().map(|e| e.sql).collect();
        assert_eq!(found, ["select 1", "select 'a\nb'"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_password_does_not_go_to_the_file() {
        let secret = |sql| has_secret(sql, Dialect::MySql);
        assert!(secret("CREATE USER ana IDENTIFIED BY 'x'"));
        assert!(secret("alter role ana password 'x'"));
        assert!(secret("UPDATE users SET password = 'x'"));
        assert!(secret("SELECT dblink('host=a password=x', 'select 1')"));
        assert!(!secret("SELECT id, password FROM users"));
        assert!(!secret("UPDATE users SET name = 'x'"));
    }

    #[test]
    fn a_large_file_loses_its_oldest_half() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(FILE);
        let sql = |n: usize| format!("select {n}, '{}'", "é".repeat(30_000));
        for n in 0..80 {
            add(&path, &entry(&sql(n)), Dialect::Sqlite).unwrap();
        }
        assert!(std::fs::metadata(&path).unwrap().len() <= MAX_FILE);
        let found = load(&path).unwrap();
        assert!(found.len() > 25 && found.len() < 80, "{}", found.len());
        assert_eq!(found[0].sql, sql(79));

        // A very large statement does not remove the others.
        add(&path, &entry(&"x".repeat(MAX_SQL + 1)), Dialect::Sqlite).unwrap();
        assert_eq!(load(&path).unwrap().len(), found.len());
    }
}
