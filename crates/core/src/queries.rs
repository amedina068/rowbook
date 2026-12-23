//! The saved queries. Each query is one `.sql` file, so other programs can also read it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Error, Result, config::write_private};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedQuery {
    pub id: String,
    pub sql: String,
}

impl SavedQuery {
    pub fn new() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            sql: String::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.sql.trim().is_empty()
    }

    /// The first line is the title, as in a note. A comment in the first line gives a name.
    pub fn title(&self) -> &str {
        title(&self.sql)
    }
}

impl Default for SavedQuery {
    fn default() -> Self {
        Self::new()
    }
}

pub fn title(sql: &str) -> &str {
    let mut lines = sql.lines().map(|line| {
        let line = line.trim();
        line.strip_prefix("--").unwrap_or(line).trim()
    });
    lines.find(|line| !line.is_empty()).unwrap_or("New query")
}

/// The folder with the queries of one connection.
#[derive(Debug, Clone)]
pub struct QueryStore {
    folder: PathBuf,
}

fn file_error(path: &Path, source: std::io::Error) -> Error {
    Error::File {
        path: path.display().to_string(),
        source,
    }
}

/// The item that was open when the user left the connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LastItem {
    Table {
        schema: Option<String>,
        name: String,
    },
    Query(String),
}

const LAST_ITEM: &str = "last.json";
const LAST_DATABASE: &str = "database.txt";

impl QueryStore {
    /// `None` also if the file is not readable, because the user can open the item again.
    pub fn last_item(&self) -> Option<LastItem> {
        let text = std::fs::read_to_string(self.folder.join(LAST_ITEM)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save_last_item(&self, item: &LastItem) -> Result<()> {
        let path = self.folder.join(LAST_ITEM);
        let text = serde_json::to_string(item).expect("the item is valid JSON");
        write_private(&path, &text).map_err(|error| file_error(&path, error))
    }

    /// The database that the user chose, for a connection that does not name one.
    pub fn last_database(&self) -> Option<String> {
        std::fs::read_to_string(self.folder.join(LAST_DATABASE)).ok()
    }

    pub fn save_last_database(&self, name: &str) -> Result<()> {
        let path = self.folder.join(LAST_DATABASE);
        write_private(&path, name).map_err(|error| file_error(&path, error))
    }

    pub(crate) fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.sql"))
    }

    fn ids(&self) -> Result<Vec<String>> {
        let entries = match std::fs::read_dir(&self.folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(file_error(&self.folder, error)),
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| file_error(&self.folder, error))?;
            let path = entry.path();
            let id = path.file_stem().and_then(|stem| stem.to_str());
            if let Some(id) = id
                && path.extension().is_some_and(|extension| extension == "sql")
            {
                let changed = entry.metadata().and_then(|data| data.modified()).ok();
                found.push((changed, id.to_string()));
            }
        }
        found.sort_by(|a, b| b.cmp(a));
        Ok(found.into_iter().map(|(_, id)| id).collect())
    }

    /// The queries, with the newest change first. A file that is not readable does not hide the
    /// other files: the error comes with the queries that are readable.
    pub fn load(&self) -> (Vec<SavedQuery>, Option<Error>) {
        let ids = match self.ids() {
            Ok(ids) => ids,
            Err(error) => return (Vec::new(), Some(error)),
        };
        let mut problem = None;
        let mut queries = Vec::new();
        for id in ids {
            let path = self.path(&id);
            match std::fs::read_to_string(&path) {
                Ok(sql) => queries.push(SavedQuery { id, sql }),
                Err(error) => problem = Some(file_error(&path, error)),
            }
        }
        (queries, problem)
    }

    /// Writes the query. An empty query has no file.
    pub fn save(&self, query: &SavedQuery) -> Result<()> {
        if query.is_empty() {
            return self.remove(&query.id);
        }
        let path = self.path(&query.id);
        write_private(&path, &query.sql).map_err(|error| file_error(&path, error))
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let path = self.path(id);
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(file_error(&path, error))
            }
            _ => Ok(()),
        }
    }

    /// Removes all the queries, but no other file of the folder.
    pub fn remove_all(&self) -> Result<()> {
        for id in self.ids()? {
            self.remove(&id)?;
        }
        for name in [LAST_ITEM, LAST_DATABASE] {
            _ = std::fs::remove_file(self.folder.join(name));
        }
        // This fails if the folder does not exist, or if it contains other files. Both are correct.
        _ = std::fs::remove_dir(&self.folder);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{QueryStore, SavedQuery, title};

    fn query(sql: &str) -> SavedQuery {
        SavedQuery {
            sql: sql.into(),
            ..SavedQuery::new()
        }
    }

    #[test]
    fn the_first_line_is_the_title() {
        assert_eq!(title(""), "New query");
        assert_eq!(title("\n  select 1\nfrom x"), "select 1");
        assert_eq!(title("-- Late orders\nselect 1"), "Late orders");
        assert_eq!(title("--\nselect 1"), "select 1");
    }

    #[test]
    fn queries_survive_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let store = QueryStore::new(folder.path().join("queries"));
        assert_eq!(store.load().0, []);
        let mut first = query("select 1");
        store.save(&first).unwrap();
        first.sql = "select 2".into();
        store.save(&first).unwrap();
        let (queries, problem) = store.load();
        assert!(problem.is_none());
        assert_eq!(queries, [first.clone()]);

        first.sql = " ".into();
        store.save(&first).unwrap();
        assert_eq!(store.load().0, []);
    }

    #[test]
    fn a_damaged_file_does_not_hide_the_others() {
        let folder = tempfile::tempdir().unwrap();
        let store = QueryStore::new(folder.path().into());
        let good = query("select 1");
        store.save(&good).unwrap();
        std::fs::write(folder.path().join("bad.sql"), [0xff, 0xfe]).unwrap();
        let (queries, problem) = store.load();
        assert_eq!(queries, [good]);
        assert!(problem.is_some());
    }

    #[test]
    fn remove_all_keeps_other_files() {
        let folder = tempfile::tempdir().unwrap();
        let store = QueryStore::new(folder.path().into());
        store.save(&query("select 1")).unwrap();
        std::fs::write(folder.path().join("notes.txt"), "keep").unwrap();
        store.remove_all().unwrap();
        assert_eq!(store.load().0, []);
        assert!(folder.path().join("notes.txt").exists());
    }
}
