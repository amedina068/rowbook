//! Rows from a CSV file, and statements from a `.sql` file.

use std::{borrow::Cow, collections::HashSet, path::Path};

use crate::{
    ColumnInfo, Dialect, Error, Result, TableRef, Value,
    driver::Driver,
    export::{Progress, insert_start},
    sql::{Script, Step, first_words, transaction_after},
};

/// The file is in the memory during the import.
const MAX_FILE: u64 = 500 * 1024 * 1024;
const MAX_ROWS_IN_INSERT: usize = 500;
const MAX_INSERT: usize = 256 * 1024;

fn invalid(path: &Path, message: impl Into<String>) -> Error {
    Error::InvalidFile {
        path: path.display().to_string(),
        message: message.into(),
    }
}

fn read_text(path: &Path, hint: &str) -> Result<String> {
    let file_error = |source| Error::File {
        path: path.display().to_string(),
        source,
    };
    if std::fs::metadata(path).map_err(file_error)?.len() > MAX_FILE {
        return Err(invalid(path, "It is larger than 500 MB."));
    }
    let bytes = std::fs::read(path).map_err(file_error)?;
    let text = String::from_utf8(bytes).map_err(|error| {
        let good = &error.as_bytes()[..error.utf8_error().valid_up_to()];
        let line = good.iter().filter(|byte| **byte == b'\n').count() + 1;
        invalid(path, format!("Line {line} is not UTF-8 text. {hint}"))
    })?;
    // Excel writes this mark at the start.
    Ok(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.into(),
        None => text,
    })
}

/// A field without quotes and without text is `None`.
type Record<'a> = Vec<Option<Cow<'a, str>>>;

/// Reads the records of a CSV text, each with the number of its line.
struct Records<'a> {
    text: &'a str,
    delimiter: u8,
    at: usize,
    line: u64,
}

impl<'a> Records<'a> {
    fn field(&mut self) -> Result<Option<Cow<'a, str>>, String> {
        let bytes = self.text.as_bytes();
        let start = self.at;
        let is_end = |byte: u8| byte == self.delimiter || byte == b'\n' || byte == b'\r';
        if bytes.get(start) != Some(&b'"') {
            while self.at < bytes.len() && !is_end(bytes[self.at]) {
                self.at += 1;
            }
            let text = &self.text[start..self.at];
            return Ok((!text.is_empty()).then_some(Cow::Borrowed(text)));
        }
        let first_line = self.line;
        self.at += 1;
        let mut part = self.at;
        let mut text = Cow::Borrowed("");
        loop {
            match bytes.get(self.at) {
                None => return Err(format!("Line {first_line} opens a quote that has no end.")),
                Some(b'"') if bytes.get(self.at + 1) == Some(&b'"') => {
                    // Two quotes are one quote of the text.
                    text += &self.text[part..self.at + 1];
                    self.at += 2;
                    part = self.at;
                }
                Some(b'"') => break,
                Some(byte) => {
                    self.line += u64::from(*byte == b'\n');
                    self.at += 1;
                }
            }
        }
        text += &self.text[part..self.at];
        self.at += 1;
        if bytes.get(self.at).is_some_and(|byte| !is_end(*byte)) {
            return Err(format!("Line {} has text after a quote.", self.line));
        }
        Ok(Some(text))
    }
}

impl<'a> Iterator for Records<'a> {
    type Item = Result<(u64, Record<'a>), String>;

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.text.as_bytes();
        if self.at >= bytes.len() {
            return None;
        }
        let line = self.line;
        let mut record = Vec::new();
        loop {
            match self.field() {
                Ok(field) => record.push(field),
                Err(message) => {
                    self.at = bytes.len();
                    return Some(Err(message));
                }
            }
            match bytes.get(self.at) {
                Some(byte) if *byte == self.delimiter => self.at += 1,
                Some(b'\r') if bytes.get(self.at + 1) == Some(&b'\n') => {
                    self.at += 2;
                    break;
                }
                Some(_) => {
                    self.at += 1;
                    break;
                }
                None => break,
            }
        }
        self.line += 1;
        Some(Ok((line, record)))
    }
}

/// The delimiter that is most frequent in the first line. Excel uses a semicolon in many countries.
fn delimiter(text: &str) -> u8 {
    let mut counts = [(b',', 0), (b';', 0), (b'\t', 0)];
    let mut in_quotes = false;
    for byte in text.bytes() {
        match byte {
            b'"' => in_quotes = !in_quotes,
            b'\n' | b'\r' if !in_quotes => break,
            _ if !in_quotes => {
                for (delimiter, count) in &mut counts {
                    *count += usize::from(*delimiter == byte);
                }
            }
            _ => {}
        }
    }
    // The comma wins if the numbers are equal.
    counts.into_iter().rev().max_by_key(|(_, n)| *n).unwrap().0
}

/// A CSV file that fits a table. Rowbook read all of it, so the file has no faults.
#[derive(Debug)]
pub struct CsvImport {
    text: String,
    delimiter: u8,
    table: TableRef,
    /// The column of the table for each column of the file.
    columns: Vec<Option<ColumnInfo>>,
    /// The columns of the file that are not in the table.
    pub ignored: Vec<String>,
    pub rows: u64,
}

impl CsvImport {
    pub fn read(path: &Path, table: TableRef, columns: &[ColumnInfo]) -> Result<Self> {
        let text = read_text(path, "Save it as “CSV UTF-8”.")?;
        Self::new(text, table, columns).map_err(|message| invalid(path, message))
    }

    fn new(text: String, table: TableRef, columns: &[ColumnInfo]) -> Result<Self, String> {
        let delimiter = delimiter(&text);
        let mut import = Self {
            text: String::new(),
            delimiter,
            table,
            columns: Vec::new(),
            ignored: Vec::new(),
            rows: 0,
        };
        let mut records = Records {
            text: &text,
            delimiter,
            at: 0,
            line: 1,
        };
        let (_, header) = records.next().ok_or("It is empty.")??;
        let mut used = HashSet::new();
        for name in header {
            let name = name.unwrap_or_default();
            let name = name.trim();
            let exact = columns.iter().find(|column| column.name == name);
            let column = exact.or_else(|| {
                let same = |column: &&ColumnInfo| column.name.to_lowercase() == name.to_lowercase();
                columns.iter().find(same)
            });
            // The database calculates a generated column.
            let column = column.filter(|column| !column.generated);
            if let Some(column) = column
                && !used.insert(&column.name)
            {
                return Err(format!("The column {name} is there two times."));
            }
            if column.is_none() {
                import.ignored.push(name.into());
            }
            import.columns.push(column.cloned());
        }
        if used.is_empty() {
            return Err(
                "Its first line must have the names of the columns, but no name is in the table."
                    .into(),
            );
        }
        let width = import.columns.len();
        for record in records {
            let (line, record) = record?;
            if is_blank(&record, width) {
                continue;
            }
            if record.len() != width {
                return Err(format!(
                    "Line {line} has {} values, but the first line has {width} names.",
                    record.len()
                ));
            }
            import.rows += 1;
        }
        import.text = text;
        Ok(import)
    }

    /// The names of the columns that get values.
    pub fn names(&self) -> Vec<String> {
        let columns = self.columns.iter().flatten();
        columns.map(|column| column.name.clone()).collect()
    }

    /// Adds all the rows in one transaction.
    pub(crate) async fn run(
        &self,
        session: &dyn Driver,
        dialect: Dialect,
        progress: &Progress,
        commit: impl Fn(bool),
    ) -> Result<u64> {
        begin(session, dialect).await?;
        let result = self.add_rows(session, dialect, progress).await;
        finish(session, result, commit).await?;
        Ok(progress.rows())
    }

    async fn add_rows(
        &self,
        session: &dyn Driver,
        dialect: Dialect,
        progress: &Progress,
    ) -> Result<()> {
        let start = insert_start(dialect, &self.table.quoted(dialect), &self.names());
        let mut records = Records {
            text: &self.text,
            delimiter: self.delimiter,
            at: 0,
            line: 1,
        };
        records.next();
        let mut sql = String::new();
        let (mut count, mut first, mut last) = (0, 0, 0);
        loop {
            let record = match records.next() {
                None => None,
                Some(record) => Some(record.map_err(Error::Import)?),
            };
            if let Some((line, record)) = &record {
                if is_blank(record, self.columns.len()) {
                    continue;
                }
                sql.push_str(match count {
                    0 => &start,
                    _ => ",",
                });
                sql.push_str("\n(");
                let fields = record.iter().zip(&self.columns);
                let fields = fields.filter_map(|(field, column)| Some((field, column.as_ref()?)));
                for (index, (field, column)) in fields.enumerate() {
                    if index > 0 {
                        sql.push_str(", ");
                    }
                    let literal = literal(field.as_deref(), column, dialect);
                    sql.push_str(&literal.map_err(|error| at_line(*line, *line, error))?);
                }
                sql.push(')');
                if count == 0 {
                    first = *line;
                }
                last = *line;
                count += 1;
            }
            let is_full = count == MAX_ROWS_IN_INSERT || sql.len() > MAX_INSERT;
            if count > 0 && (is_full || record.is_none()) {
                progress.check()?;
                let result = session.run(&sql).await;
                result.map_err(|error| at_line(first, last, error))?;
                progress.add(count as u64);
                sql.clear();
                count = 0;
            }
            if record.is_none() {
                return progress.check();
            }
        }
    }
}

/// An empty line has no row. In a table with one column, it is a row with NULL.
fn is_blank(record: &Record, width: usize) -> bool {
    width > 1 && matches!(record.as_slice(), [None])
}

fn literal(field: Option<&str>, column: &ColumnInfo, dialect: Dialect) -> Result<String> {
    let Some(text) = field else {
        return Ok(match (&column.default, dialect) {
            _ if column.nullable => "NULL".into(),
            // SQLite gives a number to an integer key that is NULL.
            (_, Dialect::Sqlite) if column.is_key() => "NULL".into(),
            // SQLite has no DEFAULT in a list of values.
            (Some(default), Dialect::Sqlite) => format!("({default})"),
            (Some(_), _) => "DEFAULT".into(),
            (None, _) if column.is_key() => "DEFAULT".into(),
            (None, _) => "''".into(),
        });
    };
    let data_type = column.data_type.to_lowercase();
    if ["blob", "binary", "bytea"]
        .iter()
        .any(|name| data_type.contains(name))
        && let Some(bytes) = text.strip_prefix("0x").and_then(from_hex)
    {
        return Value::Blob(bytes).literal(dialect);
    }
    let is_bit = dialect == Dialect::MySql && data_type.starts_with("bit");
    if is_bit && !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Ok(text.into());
    }
    dialect.quote_text(text)
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let pairs = (0..text.len()).step_by(2);
    pairs
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// Says where the fault is. A stop has no place in the file.
fn at_line(first: u64, last: u64, error: Error) -> Error {
    match error {
        Error::Stopped => Error::Stopped,
        error if first == last => Error::Import(format!("Line {first}: {error}")),
        error => Error::Import(format!("Lines {first} to {last}: {error}")),
    }
}

async fn begin(session: &dyn Driver, dialect: Dialect) -> Result<()> {
    // If another session has a lock, an error is better than an app that waits.
    let statements: &[&str] = match dialect {
        Dialect::Postgres => &["BEGIN", "SET LOCAL lock_timeout = '5s'"],
        Dialect::MySql => &[
            "SET SESSION innodb_lock_wait_timeout = 5, lock_wait_timeout = 5",
            "START TRANSACTION",
        ],
        Dialect::Sqlite => &["BEGIN"],
    };
    for statement in statements {
        session.run(statement).await?;
    }
    Ok(())
}

/// Commits, or removes all the changes after an error. `commit` tells the connection that a stop
/// has no effect now.
async fn finish(session: &dyn Driver, result: Result<()>, commit: impl Fn(bool)) -> Result<()> {
    let result = match result {
        Ok(()) => {
            commit(true);
            let result = session.run("COMMIT").await;
            commit(false);
            match result {
                Err(Error::ConnectionLost) => return Err(Error::UnknownCommit),
                result => result.map(|_| ()),
            }
        }
        error => error,
    };
    let Err(error) = result else {
        return Ok(());
    };
    // If the connection is lost, the server does the rollback.
    match (session.run("ROLLBACK").await, error) {
        // MySQL warns if a table, for example with MyISAM, ignores the rollback.
        (Ok(warnings), error) if warnings > 0 => Err(Error::PartialCommit(error.to_string())),
        (_, Error::Stopped) => Err(Error::Stopped),
        (_, error) => Err(Error::Import(format!(
            "{error}\nThe database did not change."
        ))),
    }
}

/// A `.sql` file, for example from `pg_dump`, `mysqldump`, or `sqlite3 .dump`.
#[derive(Debug)]
pub struct SqlImport {
    text: String,
    dialect: Dialect,
    pub statements: u64,
    /// The start of the first statements.
    pub start: String,
    /// The file removes tables or rows.
    pub removes: bool,
    /// The file selects or creates a database.
    pub names_database: bool,
    /// Rowbook can put all the statements in one transaction.
    pub in_transaction: bool,
}

impl SqlImport {
    pub fn read(path: &Path, dialect: Dialect) -> Result<Self> {
        let hint = match dialect {
            Dialect::MySql => "Use `mysqldump --hex-blob` for binary data.",
            _ => "Save it as UTF-8.",
        };
        let text = read_text(path, hint)?;
        Self::new(text, dialect).map_err(|message| invalid(path, message))
    }

    fn new(text: String, dialect: Dialect) -> Result<Self, String> {
        const SHOWN: u64 = 5;
        let mut import = Self {
            text: String::new(),
            dialect,
            statements: 0,
            start: String::new(),
            removes: false,
            names_database: false,
            // MySQL commits before each statement that changes a table.
            in_transaction: dialect != Dialect::MySql,
        };
        let mut script = Script::new(&text, dialect);
        while let Some(step) = script.next_step() {
            let step = step.map_err(|(line, message)| format!("Line {line}: {message}"))?;
            let statement = &text[step.statement()];
            import.statements += 1;
            if import.statements <= SHOWN {
                let line: String = statement.chars().take(160).collect();
                let end = if line.len() < statement.len() {
                    "…"
                } else {
                    ";"
                };
                import.start.push_str(&format!("{line}{end}\n"));
            }
            let words = first_words(statement, dialect);
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let first = words.first().copied().unwrap_or_default();
            import.removes |= matches!(first, "DROP" | "TRUNCATE" | "DELETE")
                || statement.starts_with("/*!") && statement.contains("DROP ");
            import.names_database |= first == "USE" && dialect == Dialect::MySql
                || matches!(words[..], ["CREATE" | "DROP", "DATABASE" | "SCHEMA", ..])
                    && dialect == Dialect::MySql;
            let refuses_transaction = first == "VACUUM"
                || matches!(words[..], ["CREATE" | "DROP" | "ALTER", "DATABASE", ..])
                || words.starts_with(&["ALTER", "SYSTEM"])
                || words.contains(&"CONCURRENTLY")
                // The file has its own transactions.
                || transaction_after(&words.join(" "), dialect).is_some();
            import.in_transaction &= !refuses_transaction;
        }
        if import.statements == 0 {
            return Err("It has no SQL statements.".into());
        }
        import.text = text;
        Ok(import)
    }

    pub(crate) async fn run(
        &self,
        session: &dyn Driver,
        progress: &Progress,
        commit: impl Fn(bool),
    ) -> Result<u64> {
        if self.in_transaction {
            begin(session, self.dialect).await?;
            let result = self.run_statements(session, progress).await;
            finish(session, result.map(|_| ()), commit).await?;
            return Ok(progress.rows());
        }
        let kept = |message: String| {
            Err(Error::Import(match progress.rows() {
                0 => message,
                _ => format!("{message}\nThe statements before this one can be in the database."),
            }))
        };
        match self.run_statements(session, progress).await {
            Ok(false) => Ok(progress.rows()),
            // SQLite and PostgreSQL remove the changes when the session closes.
            Ok(true) => {
                _ = session.run("ROLLBACK").await;
                kept("The file starts a transaction, but it does not commit it. The database removed its changes.".into())
            }
            Err(error) => {
                _ = session.run("ROLLBACK").await;
                match error {
                    Error::Stopped => kept("You stopped the import.".into()),
                    error => kept(error.to_string()),
                }
            }
        }
    }

    /// Returns `true` if a transaction of the file is open at the end.
    async fn run_statements(&self, session: &dyn Driver, progress: &Progress) -> Result<bool> {
        let mut script = Script::new(&self.text, self.dialect);
        let mut is_open = false;
        while let Some(step) = script.next_step() {
            progress.check()?;
            let step =
                step.map_err(|(line, message)| Error::Import(format!("Line {line}: {message}")))?;
            let statement = &self.text[step.statement()];
            let result = match &step {
                Step::Statement(_) => session.run(statement).await.map(|_| ()),
                Step::Copy(_, data) => {
                    let data = self.text[data.clone()].as_bytes();
                    session.copy_in(statement, data, progress).await
                }
            };
            if let Err(error) = result {
                let line = script.line_of(step.statement().start);
                return Err(at_line(line, line, error.in_statement(statement)));
            }
            let words = first_words(statement, self.dialect).join(" ");
            is_open = transaction_after(&words, self.dialect).unwrap_or(is_open);
            progress.add(1);
        }
        progress.check()?;
        Ok(is_open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, data_type: &str) -> ColumnInfo {
        ColumnInfo {
            name: name.into(),
            data_type: data_type.into(),
            nullable: true,
            default: None,
            primary_key: None,
            generated: false,
        }
    }

    fn records(text: &str) -> Vec<(u64, Vec<Option<String>>)> {
        let records = Records {
            text,
            delimiter: delimiter(text),
            at: 0,
            line: 1,
        };
        records
            .map(|record| {
                let (line, record) = record.unwrap();
                let fields = record.into_iter().map(|field| field.map(Cow::into_owned));
                (line, fields.collect())
            })
            .collect()
    }

    #[test]
    fn reads_quotes_and_line_breaks() {
        let some = |text: &str| Some(text.to_string());
        assert_eq!(
            records("a,b\r\n\"x \"\"y\"\"\nz\",\"\"\r\n,é"),
            [
                (1, vec![some("a"), some("b")]),
                (2, vec![some("x \"y\"\nz"), some("")]),
                (4, vec![None, some("é")]),
            ]
        );
        assert_eq!(records("a;\"b,c,d\";e\n")[0].1.len(), 3);
        assert_eq!(records("a\tb\n")[0].1.len(), 2);
    }

    #[test]
    fn finds_faults_before_the_import() {
        let read = |text: &str| {
            let columns = [column("Id", "int"), column("name", "text")];
            CsvImport::new(text.into(), TableRef::new(None, "t"), &columns)
        };
        let import = read("ID,other,name\n1,x,Ana\n\n2,y,\n").unwrap();
        assert_eq!(import.names(), ["Id", "name"]);
        assert_eq!((import.rows, import.ignored), (2, vec!["other".into()]));
        assert!(read("id,name\n1\n").unwrap_err().contains("Line 2"));
        assert!(read("id,name\n1,\"x\n").unwrap_err().contains("Line 2"));
        assert!(read("id,name\n1,\"x\"y\n").unwrap_err().contains("Line 2"));
        assert!(read("id,ID\n1,2\n").unwrap_err().contains("two times"));
        assert!(read("1,Ana\n").unwrap_err().contains("first line"));
        assert!(read("").is_err());
    }

    #[test]
    fn an_empty_field_uses_null_or_the_default() {
        let mut column = column("a", "text");
        let empty = |column: &ColumnInfo, dialect| literal(None, column, dialect).unwrap();
        assert_eq!(empty(&column, Dialect::MySql), "NULL");
        column.nullable = false;
        assert_eq!(empty(&column, Dialect::MySql), "''");
        column.default = Some("'new'".into());
        assert_eq!(empty(&column, Dialect::Postgres), "DEFAULT");
        assert_eq!(empty(&column, Dialect::Sqlite), "('new')");
        column.data_type = "BLOB".into();
        let value = literal(Some("0x00ff"), &column, Dialect::Sqlite).unwrap();
        assert_eq!(value, "x'00ff'");
        let value = literal(Some("0xno"), &column, Dialect::Sqlite).unwrap();
        assert_eq!(value, "'0xno'");
    }

    #[test]
    fn describes_a_script() {
        let read = |text: &str, dialect| SqlImport::new(text.into(), dialect);
        let import = read(
            "-- x\nDROP TABLE a;\nCREATE TABLE a (b int);",
            Dialect::Postgres,
        );
        let import = import.unwrap();
        assert_eq!(import.statements, 2);
        assert!(import.removes && import.in_transaction && !import.names_database);
        assert!(import.start.starts_with("DROP TABLE a;\nCREATE"));
        let own = read("BEGIN TRANSACTION; SELECT 1; COMMIT;", Dialect::Sqlite).unwrap();
        assert!(!own.in_transaction);
        assert!(read("USE shop;", Dialect::MySql).unwrap().names_database);
        assert!(read("\\connect shop\n", Dialect::Postgres).is_err());
        assert!(read("-- nothing\n", Dialect::Postgres).is_err());
    }
}
