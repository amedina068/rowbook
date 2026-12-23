//! Rows as text for other programs.

use std::{
    fs::File,
    io::{BufWriter, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use crate::{Dialect, Error, Result, TableRef, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Columns with a tab between them. A spreadsheet reads this format from the clipboard.
    Text,
    Csv,
    Json,
}

/// Writes the rows. `numeric` marks the columns that contain only numbers.
pub fn rows_to_text(
    format: Format,
    columns: &[String],
    numeric: &[bool],
    rows: &[Vec<Value>],
) -> String {
    match format {
        Format::Text => {
            let line = |row: &Vec<Value>| {
                let cells = row.iter().map(|value| {
                    let text = value.display().unwrap_or_default();
                    // A tab or a line break in a value would move the next values.
                    text.replace(['\t', '\n', '\r'], " ")
                });
                cells.collect::<Vec<_>>().join("\t")
            };
            rows.iter().map(line).collect::<Vec<_>>().join("\n")
        }
        Format::Csv => {
            let mut lines = vec![csv_header(columns)];
            lines.extend(rows.iter().map(|row| csv_line(row)));
            lines.join("\n") + "\n"
        }
        Format::Json => {
            let objects = rows.iter().map(|row| json_object(columns, numeric, row));
            let objects = objects.collect::<Vec<_>>();
            if objects.is_empty() {
                return "[]".into();
            }
            format!("[\n{}\n]", objects.join(",\n"))
        }
    }
}

/// One INSERT for each row.
pub fn rows_to_inserts(
    dialect: Dialect,
    table: &TableRef,
    columns: &[String],
    rows: &[Vec<Value>],
) -> Result<String> {
    let target = table.quoted(dialect);
    let names = columns.iter().map(|name| dialect.quote_ident(name));
    let names = names.collect::<Vec<_>>().join(", ");
    let mut lines = Vec::new();
    for row in rows {
        let values = row.iter().map(|value| value.literal(dialect));
        let values = values.collect::<Result<Vec<_>>>()?.join(", ");
        lines.push(format!("INSERT INTO {target} ({names}) VALUES ({values});"));
    }
    Ok(lines.join("\n"))
}

fn csv_header(columns: &[String]) -> String {
    let names = columns.iter().map(|name| csv_text(name));
    names.collect::<Vec<_>>().join(",")
}

fn csv_line(row: &[Value]) -> String {
    let cells = row.iter().map(|value| match value.display() {
        // NULL has no quotes, and an empty text has quotes.
        None => String::new(),
        Some(text) if text.is_empty() => "\"\"".into(),
        Some(text) => csv_text(&text),
    });
    cells.collect::<Vec<_>>().join(",")
}

fn json_object(columns: &[String], numeric: &[bool], row: &[Value]) -> String {
    let fields = row.iter().enumerate().map(|(index, value)| {
        let name = json_text(columns.get(index).map_or("", String::as_str));
        let is_numeric = numeric.get(index).copied().unwrap_or(false);
        format!("    {name}: {}", json_value(value, is_numeric))
    });
    format!("  {{\n{}\n  }}", fields.collect::<Vec<_>>().join(",\n"))
}

/// The state of a long work with a file. The app reads it while the work runs.
#[derive(Debug, Default)]
pub struct Progress {
    rows: AtomicU64,
    stopped: AtomicBool,
}

impl Progress {
    pub fn rows(&self) -> u64 {
        self.rows.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub(crate) fn add(&self, rows: u64) {
        self.rows.fetch_add(rows, Ordering::Relaxed);
    }

    pub(crate) fn check(&self) -> Result<()> {
        match self.is_stopped() {
            true => Err(Error::Stopped),
            false => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileFormat {
    Csv,
    Json,
    /// INSERT statements for this table.
    Sql(Dialect, TableRef),
}

/// One INSERT with many rows is faster than one INSERT for each row.
const ROWS_IN_INSERT: u64 = 100;

/// Writes rows to a file, one by one, so the size of the table is not a limit.
///
/// The file gets its name only when it is complete. As a result, a fault never leaves a part of the
/// rows, and it never removes the file that was there.
pub struct FileWriter {
    out: Option<BufWriter<File>>,
    path: PathBuf,
    temporary: PathBuf,
    format: FileFormat,
    numeric: Vec<bool>,
    columns: Vec<String>,
    progress: Arc<Progress>,
}

impl FileWriter {
    /// `numeric` marks the columns that contain only numbers.
    pub fn create(
        path: &Path,
        format: FileFormat,
        numeric: Vec<bool>,
        progress: Arc<Progress>,
    ) -> Result<Self> {
        let temporary = path.with_file_name(format!(".{}.part", uuid::Uuid::new_v4()));
        let file = File::create_new(&temporary).map_err(|source| Error::File {
            path: path.display().to_string(),
            source,
        })?;
        Ok(Self {
            out: Some(BufWriter::new(file)),
            path: path.into(),
            temporary,
            format,
            numeric,
            columns: Vec::new(),
            progress,
        })
    }

    fn write(&mut self, text: &str) -> Result<()> {
        let Some(out) = &mut self.out else {
            return Ok(());
        };
        out.write_all(text.as_bytes())
            .map_err(|error| self.error(error))
    }

    fn error(&self, source: std::io::Error) -> Error {
        Error::File {
            path: self.path.display().to_string(),
            source,
        }
    }

    /// Call this one time, before the first row.
    pub fn columns(&mut self, columns: Vec<String>) -> Result<()> {
        self.columns = columns;
        match &self.format {
            FileFormat::Csv => self.write(&(csv_header(&self.columns) + "\n")),
            _ => Ok(()),
        }
    }

    pub fn row(&mut self, row: &[Value]) -> Result<()> {
        self.progress.check()?;
        let count = self.progress.rows();
        let text = match &self.format {
            FileFormat::Csv => csv_line(row) + "\n",
            FileFormat::Json => {
                let start = if count == 0 { "[\n" } else { ",\n" };
                format!("{start}{}", json_object(&self.columns, &self.numeric, row))
            }
            FileFormat::Sql(dialect, table) => {
                let values = row.iter().map(|value| value.literal(*dialect));
                let values = values.collect::<Result<Vec<_>>>()?.join(", ");
                if count.is_multiple_of(ROWS_IN_INSERT) {
                    let end = if count == 0 { "" } else { ";\n" };
                    let table = match dialect {
                        // The schema is the name of the database. With it, an import into a copy
                        // would change the original database.
                        Dialect::MySql => dialect.quote_ident(&table.name),
                        _ => table.quoted(*dialect),
                    };
                    let start = insert_start(*dialect, &table, &self.columns);
                    format!("{end}{start}\n({values})")
                } else {
                    format!(",\n({values})")
                }
            }
        };
        self.write(&text)?;
        self.progress.add(1);
        Ok(())
    }

    /// Gives the file its name. Returns the number of rows.
    pub fn finish(mut self) -> Result<u64> {
        self.progress.check()?;
        let count = self.progress.rows();
        self.write(match (&self.format, count) {
            (FileFormat::Csv, _) => "",
            (FileFormat::Json, 0) => "[]\n",
            (FileFormat::Json, _) => "\n]\n",
            (FileFormat::Sql(..), 0) => "-- The table has no rows.\n",
            (FileFormat::Sql(..), _) => ";\n",
        })?;
        if let Some(out) = self.out.take() {
            // The buffer can still find a full disk here.
            let file = out.into_inner().map_err(|e| self.error(e.into_error()))?;
            file.sync_all().map_err(|error| self.error(error))?;
        }
        std::fs::rename(&self.temporary, &self.path).map_err(|error| self.error(error))?;
        Ok(count)
    }
}

impl Drop for FileWriter {
    fn drop(&mut self) {
        // After `finish`, this file does not exist.
        _ = std::fs::remove_file(&self.temporary);
    }
}

/// `table` is the name with its quotes.
pub(crate) fn insert_start(dialect: Dialect, table: &str, columns: &[String]) -> String {
    let names = columns.iter().map(|name| dialect.quote_ident(name));
    let names = names.collect::<Vec<_>>().join(", ");
    // Without this, PostgreSQL refuses a value for `GENERATED ALWAYS AS IDENTITY`.
    let identity = match dialect {
        Dialect::Postgres => " OVERRIDING SYSTEM VALUE",
        _ => "",
    };
    format!("INSERT INTO {table} ({names}){identity} VALUES")
}

fn csv_text(text: &str) -> String {
    let needs_quotes = text.contains([',', '"', '\n', '\r']) || text.trim() != text;
    if needs_quotes {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.into()
    }
}

fn json_text(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

fn json_value(value: &Value, is_numeric: bool) -> String {
    match value {
        Value::Null => "null".into(),
        // The text stays the same, because a parser can change a large number.
        Value::Number(text) | Value::Text(text)
            if (is_numeric || matches!(value, Value::Number(_)))
                && serde_json::from_str::<serde_json::Number>(text).is_ok() =>
        {
            text.clone()
        }
        value => json_text(&value.display().unwrap_or_default()),
    }
}

/// Adds line breaks and spaces to a JSON object or array. The other characters do not change, so
/// large numbers and the order of the keys stay correct.
pub fn indent_json(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.starts_with(['{', '[']) {
        return None;
    }
    serde_json::from_str::<serde::de::IgnoredAny>(text).ok()?;
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0;
    let mut chars = text.chars().peekable();
    let new_line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '"' => {
                out.push('"');
                let mut escaped = false;
                for c in chars.by_ref() {
                    out.push(c);
                    if c == '"' && !escaped {
                        break;
                    }
                    escaped = c == '\\' && !escaped;
                }
            }
            '{' | '[' => {
                out.push(c);
                while chars.next_if(|c| c.is_whitespace()).is_some() {}
                if let Some(end) = chars.next_if(|c| matches!(c, '}' | ']')) {
                    out.push(end);
                } else {
                    depth += 1;
                    new_line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth -= 1;
                new_line(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(',');
                new_line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> (Vec<String>, Vec<Vec<Value>>) {
        let text = |text: &str| Value::Text(text.into());
        (
            vec!["id".into(), "a \"b\"".into()],
            vec![
                vec![text("12345678901234567890"), text("x,\ty\n\"z\"")],
                vec![text("2"), Value::Null],
                vec![text("007"), text("")],
            ],
        )
    }

    #[test]
    fn writes_each_format() {
        let (columns, rows) = rows();
        let write = |format| rows_to_text(format, &columns, &[true, false], &rows);
        assert_eq!(
            write(Format::Text),
            "12345678901234567890\tx, y \"z\"\n2\t\n007\t"
        );
        assert_eq!(
            write(Format::Csv),
            "id,\"a \"\"b\"\"\"\n12345678901234567890,\"x,\ty\n\"\"z\"\"\"\n2,\n007,\"\"\n"
        );
        let json = write(Format::Json);
        assert!(json.contains(r#""id": 12345678901234567890"#), "{json}");
        // 007 is not a JSON number.
        assert!(json.contains(r#""id": "007""#), "{json}");
        assert!(json.contains(r#""a \"b\"": null"#), "{json}");
        assert!(serde_json::from_str::<serde_json::Value>(&json).is_ok());
        assert_eq!(rows_to_text(Format::Json, &columns, &[], &[]), "[]");
    }

    #[test]
    fn writes_inserts() {
        let (columns, rows) = rows();
        let table = TableRef::new(Some("s"), "t");
        let sql = rows_to_inserts(Dialect::Postgres, &table, &columns, &rows[1..]).unwrap();
        assert_eq!(
            sql,
            "INSERT INTO \"s\".\"t\" (\"id\", \"a \"\"b\"\"\") VALUES ('2', NULL);\n\
             INSERT INTO \"s\".\"t\" (\"id\", \"a \"\"b\"\"\") VALUES ('007', '');"
        );
    }

    #[test]
    fn writes_a_file_only_when_it_is_complete() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("out");
        let (columns, rows) = rows();
        let export = |format: FileFormat, count: usize| {
            let progress = Arc::new(Progress::default());
            let numeric = vec![true, false];
            let mut file = FileWriter::create(&path, format, numeric, progress).unwrap();
            file.columns(columns.clone()).unwrap();
            for row in rows.iter().cycle().take(count) {
                file.row(row).unwrap();
            }
            file
        };
        let read = || std::fs::read_to_string(&path).unwrap();

        // The file has the same text as the clipboard.
        assert_eq!(export(FileFormat::Csv, 3).finish().unwrap(), 3);
        assert_eq!(read(), rows_to_text(Format::Csv, &columns, &[], &rows));
        export(FileFormat::Json, 3).finish().unwrap();
        let text = rows_to_text(Format::Json, &columns, &[true, false], &rows);
        assert_eq!(read(), text + "\n");
        export(FileFormat::Json, 0).finish().unwrap();
        assert_eq!(read(), "[]\n");

        // An export that stops keeps the old file, and it leaves no other file.
        drop(export(FileFormat::Csv, 2));
        let stopped = export(FileFormat::Csv, 2);
        stopped.progress.stop();
        assert!(matches!(stopped.finish(), Err(Error::Stopped)));
        assert_eq!(read(), "[]\n");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);

        let table = TableRef::new(Some("shop"), "t");
        export(FileFormat::Sql(Dialect::MySql, table), 101)
            .finish()
            .unwrap();
        let sql = read();
        let statements = crate::sql::split(&sql, Dialect::MySql);
        assert_eq!(statements.len(), 2);
        assert!(sql.starts_with("INSERT INTO `t` (`id`, `a \"b\"`) VALUES\n('1234"));
    }

    #[test]
    fn indents_json_without_a_change_of_the_values() {
        assert_eq!(
            indent_json(r#"{"b":1.10,"a":[ ],"t":"x: {,\" y","n":[1,{"k":null}]}"#).unwrap(),
            "{\n  \"b\": 1.10,\n  \"a\": [],\n  \"t\": \"x: {,\\\" y\",\n  \"n\": [\n    1,\n    {\n      \"k\": null\n    }\n  ]\n}"
        );
        for text in ["12", "{a:1}", "[1", "hello"] {
            assert_eq!(indent_json(text), None);
        }
    }
}
