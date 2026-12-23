//! A small SQL scanner. It splits scripts and classifies statements. It is not a parser.

use std::ops::Range;

use crate::Dialect;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Semicolon,
    Symbol(char),
    /// A MySQL comment that the server executes, for example `/*!50000 DROP TABLE t */`.
    ExecutableComment,
}

fn scan(sql: &str, dialect: Dialect) -> Vec<(Token, Range<usize>)> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    // The end of the last `E'...'` text of PostgreSQL.
    let mut escape_end = None;
    while at < bytes.len() {
        let start = at;
        let rest = &sql[at..];
        let byte = bytes[at];
        if let Some(len) = comment_len(rest, dialect) {
            at += len;
            if dialect == Dialect::MySql && (rest.starts_with("/*!") || rest.starts_with("/*M!")) {
                tokens.push((Token::ExecutableComment, start..at));
            }
        } else if matches!(byte, b'\'' | b'"' | b'`') {
            let escape_string = byte == b'\''
                && dialect == Dialect::Postgres
                && match tokens.last() {
                    Some((Token::Word(word), range)) => word == "E" && range.end == start,
                    // The text continues if a new line is between its two parts.
                    Some((_, range)) => {
                        escape_end == Some(range.end)
                            && sql[range.end..start].contains(['\n', '\r'])
                    }
                    None => false,
                };
            let backslash = escape_string || (dialect == Dialect::MySql && byte != b'`');
            at += quoted_len(rest.as_bytes(), backslash);
            if escape_string {
                escape_end = Some(at);
            }
            tokens.push((Token::Symbol(byte as char), start..at));
        } else if byte == b'[' && dialect == Dialect::Sqlite {
            // SQLite also accepts the quotes of SQL Server for a name.
            at += rest.find(']').map_or(rest.len(), |end| end + 1);
            tokens.push((Token::Symbol('['), start..at));
        } else if byte == b'$'
            && dialect == Dialect::Postgres
            && let Some(len) = dollar_quoted_len(rest)
        {
            at += len;
            tokens.push((Token::Symbol('$'), start..at));
        } else if byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80 {
            let len = rest
                .find(|c: char| !(is_name(c) || c == '$'))
                .unwrap_or(rest.len());
            at += len;
            tokens.push((Token::Word(sql[start..at].to_uppercase()), start..at));
        } else {
            at += 1;
            if byte == b';' {
                tokens.push((Token::Semicolon, start..at));
            } else if !byte.is_ascii_whitespace() {
                tokens.push((Token::Symbol(byte as char), start..at));
            }
        }
    }
    tokens
}

/// All databases permit each character that is not ASCII in a name.
fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii()
}

/// The length of the comment at the start of the text.
fn comment_len(rest: &str, dialect: Dialect) -> Option<usize> {
    let mysql = dialect == Dialect::MySql;
    if rest.starts_with("--") && (!mysql || mysql_dash_comment(rest))
        || rest.starts_with('#') && mysql
    {
        // PostgreSQL also ends the comment at a carriage return.
        let is_end = |c| c == '\n' || (c == '\r' && dialect == Dialect::Postgres);
        return Some(rest.find(is_end).unwrap_or(rest.len()));
    }
    rest.starts_with("/*")
        .then(|| block_comment_len(rest, dialect == Dialect::Postgres))
}

/// `true` if the text ends in a comment or in a quoted text that is still open.
pub fn ends_in_comment_or_text(before: &str, dialect: Dialect) -> bool {
    // A closed comment or text has no effect on a word that comes after it. An open one contains
    // the word.
    const MARK: &str = "rowbook_mark";
    let text = format!("{before} {MARK}");
    !matches!(scan(&text, dialect).last(), Some((Token::Word(word), _)) if word == "ROWBOOK_MARK")
}

/// MySQL starts a `--` comment only if a space or a control character comes after it.
fn mysql_dash_comment(rest: &str) -> bool {
    rest.as_bytes().get(2).is_none_or(|byte| *byte <= b' ')
}

fn block_comment_len(text: &str, nested: bool) -> usize {
    let mut depth = 1;
    let mut at = 2;
    let bytes = text.as_bytes();
    while at < bytes.len() {
        if bytes[at..].starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return at;
            }
        } else if nested && bytes[at..].starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else {
            at += 1;
        }
    }
    bytes.len()
}

fn quoted_len(bytes: &[u8], backslash: bool) -> usize {
    let quote = bytes[0];
    let mut at = 1;
    while at < bytes.len() {
        if backslash && bytes[at] == b'\\' {
            at += 2;
        } else if bytes[at] == quote {
            if bytes.get(at + 1) != Some(&quote) {
                return at + 1;
            }
            at += 2;
        } else {
            at += 1;
        }
    }
    bytes.len()
}

fn dollar_quoted_len(text: &str) -> Option<usize> {
    let tag_end = text[1..].find('$')? + 2;
    let tag = &text[..tag_end];
    let name = &tag[1..tag_end - 1];
    if name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(is_name) {
        return None;
    }
    let body = text[tag_end..].find(tag);
    Some(body.map_or(text.len(), |end| tag_end + end + tag_end))
}

/// The byte range of each statement, without the semicolon and the outer spaces.
pub fn split(sql: &str, dialect: Dialect) -> Vec<Range<usize>> {
    if dialect == Dialect::MySql && sql.lines().any(|line| delimiter(line).is_some()) {
        return split_with_delimiters(sql);
    }
    split_at_semicolons(sql, dialect)
}

/// One part of a script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    Statement(Range<usize>),
    /// `COPY ... FROM stdin` of PostgreSQL, and the data after it.
    Copy(Range<usize>, Range<usize>),
}

impl Step {
    pub fn statement(&self) -> Range<usize> {
        let (Self::Statement(range) | Self::Copy(range, _)) = self;
        range.clone()
    }
}

/// Reads a script one statement at a time, so a large file does not need a list of all its tokens.
/// It also knows the data and the commands that dump programs write.
pub(crate) struct Script<'a> {
    sql: &'a str,
    dialect: Dialect,
    at: usize,
    delimiter: &'a str,
    /// A position and the number of its line.
    counted: (usize, u64),
}

impl<'a> Script<'a> {
    pub fn new(sql: &'a str, dialect: Dialect) -> Self {
        Self {
            sql,
            dialect,
            at: 0,
            delimiter: ";",
            counted: (0, 1),
        }
    }

    /// The number of the line. The position must not go back.
    pub fn line_of(&mut self, at: usize) -> u64 {
        let (from, line) = self.counted;
        let new = self.sql.as_bytes()[from..at].iter();
        self.counted = (at, line + new.filter(|byte| **byte == b'\n').count() as u64);
        self.counted.1
    }

    /// An error has the number of the line.
    pub fn next_step(&mut self) -> Option<Result<Step, (u64, String)>> {
        loop {
            let rest = &self.sql[self.at..];
            let spaces = rest.len() - rest.trim_start().len();
            self.at += spaces;
            let rest = &self.sql[self.at..];
            if rest.is_empty() {
                return None;
            }
            let line = rest.lines().next().unwrap_or("");
            // MySQL runs a comment that starts with `/*!`. MariaDB writes the version 999999 to
            // say that no server runs the comment.
            let runs = self.dialect == Dialect::MySql
                && (rest.starts_with("/*!")
                    || rest.starts_with("/*M!") && !rest.starts_with("/*M!999999"));
            if !runs && let Some(len) = comment_len(rest, self.dialect) {
                self.at += len;
                continue;
            }
            let command = match self.dialect {
                Dialect::Postgres => rest.starts_with('\\').then_some("psql"),
                Dialect::Sqlite => rest.starts_with('.').then_some("sqlite3"),
                Dialect::MySql => None,
            };
            if let Some(program) = command {
                let name = line.split_whitespace().next().unwrap_or("");
                // `pg_dump` writes these two. They protect only `psql`.
                if matches!(name, "\\restrict" | "\\unrestrict") {
                    self.at += line.len();
                    continue;
                }
                let message =
                    format!("{name} is a command of the program {program}. Rowbook runs only SQL.");
                return Some(Err((self.line_of(self.at), message)));
            }
            if self.dialect == Dialect::MySql
                && let Some(new) = delimiter(line)
            {
                self.delimiter = new;
                self.at += line.len();
                continue;
            }
            let start = self.at;
            let end = self.statement_end(start);
            self.at = (end + self.delimiter.len()).min(self.sql.len());
            let range = trimmed(self.sql, start..end);
            if range.is_empty() {
                continue;
            }
            if self.dialect == Dialect::Postgres && reads_stdin(&self.sql[range.clone()]) {
                return Some(self.copy(range));
            }
            return Some(Ok(Step::Statement(range)));
        }
    }

    fn copy(&mut self, statement: Range<usize>) -> Result<Step, (u64, String)> {
        let rest = &self.sql[self.at..];
        let start = self.at + rest.find('\n').map_or(rest.len(), |end| end + 1);
        let mut at = start;
        for line in self.sql[start..].split_inclusive('\n') {
            if line.trim_end_matches(['\r', '\n']) == "\\." {
                self.at = at + line.len();
                return Ok(Step::Copy(statement, start..at));
            }
            at += line.len();
        }
        let line = self.line_of(statement.start);
        Err((line, "The data of this COPY has no end.".into()))
    }

    /// The position of the delimiter that ends the statement.
    fn statement_end(&self, start: usize) -> usize {
        let has_body = self.dialect != Dialect::Postgres || self.delimiter == ";";
        let mut from = start;
        loop {
            let Some(end) = self.find_delimiter(from) else {
                return self.sql.len();
            };
            let head = &self.sql[start..end];
            let can_have_body = has_body
                && self.delimiter == ";"
                && head
                    .get(..6)
                    .is_some_and(|w| w.eq_ignore_ascii_case("CREATE"));
            if !can_have_body {
                return end;
            }
            // In the body of a trigger, a semicolon does not end the statement. Then the
            // semicolon stays in the range.
            let parts = split_at_semicolons(&self.sql[start..=end], self.dialect);
            if parts.first().is_none_or(|part| start + part.end <= end) {
                return end;
            }
            from = end + 1;
        }
    }

    /// The next delimiter that is not in a comment, a text, or a name.
    fn find_delimiter(&self, from: usize) -> Option<usize> {
        let bytes = self.sql.as_bytes();
        let mut at = from;
        // The end of the word `E`, which starts a text with backslashes in PostgreSQL.
        let mut escape = None;
        while at < bytes.len() {
            let rest = &self.sql[at..];
            let byte = bytes[at];
            if rest.starts_with(self.delimiter) {
                return Some(at);
            }
            at += if matches!(byte, b'\'' | b'"' | b'`') {
                let backslash = byte == b'\'' && escape == Some(at)
                    || self.dialect == Dialect::MySql && byte != b'`';
                quoted_len(rest.as_bytes(), backslash)
            } else if let Some(len) = comment_len(rest, self.dialect) {
                len
            } else if byte == b'[' && self.dialect == Dialect::Sqlite {
                rest.find(']').map_or(rest.len(), |end| end + 1)
            } else if byte == b'$'
                && self.dialect == Dialect::Postgres
                && let Some(len) = dollar_quoted_len(rest)
            {
                len
            } else if byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80 {
                let is_end = |c: char| !(is_name(c) || c == '$' && self.delimiter == ";");
                let len = rest.find(is_end).unwrap_or(rest.len());
                if self.dialect == Dialect::Postgres && rest[..len].eq_ignore_ascii_case("E") {
                    escape = Some(at + len);
                }
                len
            } else {
                1
            };
            at = at.min(bytes.len());
        }
        None
    }
}

/// The first words of a statement, without the text in quotes. A dump can have very long
/// statements, and their start is sufficient.
pub(crate) fn first_words(statement: &str, dialect: Dialect) -> Vec<String> {
    let end = statement.char_indices().nth(200);
    let head = &statement[..end.map_or(statement.len(), |(end, _)| end)];
    let words = scan(head, dialect)
        .into_iter()
        .filter_map(|(token, _)| match token {
            Token::Word(word) => Some(word),
            _ => None,
        });
    words.collect()
}

fn reads_stdin(statement: &str) -> bool {
    let is_copy = statement
        .get(..4)
        .is_some_and(|w| w.eq_ignore_ascii_case("COPY"));
    is_copy && {
        let words: Vec<_> = scan(statement, Dialect::Postgres)
            .into_iter()
            .filter_map(|(token, _)| match token {
                Token::Word(word) => Some(word),
                _ => None,
            })
            .collect();
        words
            .windows(2)
            .any(|pair| pair[0] == "FROM" && pair[1] == "STDIN")
    }
}

/// The new delimiter in a line such as `DELIMITER $$`. The `mysql` program reads this command, and
/// the server does not know it.
fn delimiter(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    let command = words.next()?;
    command
        .eq_ignore_ascii_case("DELIMITER")
        .then(|| words.next())?
}

fn split_with_delimiters(sql: &str) -> Vec<Range<usize>> {
    let mut statements = Vec::new();
    let mut end = ";";
    let (mut start, mut at) = (0, 0);
    let mut push = |range: Range<usize>, end: &str| {
        let shift = range.start;
        if end == ";" {
            let parts = split_at_semicolons(&sql[range], Dialect::MySql);
            statements.extend(parts.into_iter().map(|r| r.start + shift..r.end + shift));
        } else if !scan(&sql[range.clone()], Dialect::MySql).is_empty() {
            statements.push(trimmed(sql, range));
        }
    };
    while at < sql.len() {
        let rest = &sql[at..];
        let line = rest.lines().next().unwrap_or("");
        let is_line_start = at == 0 || sql[..at].ends_with('\n');
        if is_line_start && let Some(new) = delimiter(line) {
            push(start..at, end);
            end = new;
            at += line.len();
            start = at;
        } else if end != ";" && rest.starts_with(end) {
            push(start..at, end);
            at += end.len();
            start = at;
        } else if let Some(len) = comment_len(rest, Dialect::MySql) {
            at += len;
        } else if rest.starts_with(['\'', '"', '`']) {
            at += quoted_len(rest.as_bytes(), !rest.starts_with('`'));
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    push(start..sql.len(), end);
    statements
}

fn split_at_semicolons(sql: &str, dialect: Dialect) -> Vec<Range<usize>> {
    let mut statements = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut start = 0;
    let mut has_token = false;
    let mut depth = 0usize;
    let mut previous_end = false;

    for (token, range) in scan(sql, dialect) {
        match token {
            Token::Semicolon if depth == 0 => {
                if has_token {
                    statements.push(trimmed(sql, start..range.start));
                }
                start = range.end;
                has_token = false;
                previous_end = false;
                words.clear();
            }
            Token::Word(word) => {
                has_token = true;
                if has_body(&words) {
                    match word.as_str() {
                        // `END CASE` closes the CASE that `END` already closed.
                        "CASE" if previous_end => {}
                        "BEGIN" | "CASE" => depth += 1,
                        "END" => depth = depth.saturating_sub(1),
                        // `END IF` and similar close blocks that this loop does not count.
                        "IF" | "LOOP" | "WHILE" | "REPEAT" if previous_end => depth += 1,
                        _ => {}
                    }
                }
                previous_end = word == "END";
                if words.len() < 12 {
                    words.push(word);
                }
            }
            _ => {
                has_token = true;
                previous_end = false;
            }
        }
    }
    if has_token {
        statements.push(trimmed(sql, start..sql.len()));
    }
    statements
}

/// `CREATE TRIGGER` and similar statements contain semicolons in their body.
fn has_body(words: &[String]) -> bool {
    words.first().is_some_and(|word| word == "CREATE")
        && words.iter().any(|word| {
            matches!(
                word.as_str(),
                "TRIGGER" | "PROCEDURE" | "FUNCTION" | "EVENT"
            )
        })
}

fn trimmed(sql: &str, range: Range<usize>) -> Range<usize> {
    let text = &sql[range.clone()];
    let start = range.start + (text.len() - text.trim_start().len());
    start..start + text.trim().len()
}

/// The text after the last `WHERE` that is not in a comment, a text, or a name. For the statement of
/// a partial index, this is its condition.
pub(crate) fn last_condition(sql: &str) -> Option<String> {
    let tokens = scan(sql, Dialect::Sqlite);
    let mut words = tokens.into_iter().rev();
    let (_, range) = words.find(|(token, _)| *token == Token::Word("WHERE".into()))?;
    Some(sql[range.end..].trim().to_string())
}

/// The statement at the cursor. Between two statements, this is the statement before the cursor.
pub fn statement_at(sql: &str, cursor: usize, dialect: Dialect) -> Option<Range<usize>> {
    let statements = split(sql, dialect);
    let before = statements.iter().rev().find(|range| range.start <= cursor);
    before.or(statements.first()).cloned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Risk {
    pub writes: bool,
    /// An UPDATE or a DELETE that has no WHERE clause.
    pub no_where: bool,
}

/// Classifies one statement. If the result is not certain, the statement counts as a write.
///
/// A SELECT that calls a function with side effects counts as a read. Read-only connections
/// also set the server session to read-only, because this function cannot see that case.
pub fn risk(sql: &str, dialect: Dialect) -> Risk {
    let tokens = scan(sql, dialect);
    let words: Vec<&str> = tokens
        .iter()
        .filter_map(|(token, _)| match token {
            Token::Word(word) => Some(word.as_str()),
            _ => None,
        })
        .collect();
    let has = |list: &[&str]| words.iter().any(|word| list.contains(word));

    let read = match words.first().copied() {
        None => true,
        Some("PRAGMA") => !tokens
            .iter()
            .any(|(token, _)| matches!(token, Token::Symbol('=' | '('))),
        Some("SELECT" | "SHOW" | "EXPLAIN" | "DESCRIBE" | "DESC" | "TABLE" | "VALUES" | "WITH") => {
            !has(&[
                "INSERT", "UPDATE", "DELETE", "MERGE", "INTO", "CREATE", "DROP", "ALTER",
                "TRUNCATE",
            ])
        }
        Some(_) => false,
    };
    let executable = tokens
        .iter()
        .any(|(token, _)| *token == Token::ExecutableComment);
    Risk {
        writes: !read || executable,
        no_where: changes_all_rows(&tokens, &words),
    }
}

/// `true` if a stop in the middle of the statement loses nothing. A server that stops a statement
/// also removes the effects of its functions, for example in `SELECT archive(id) FROM orders`.
pub fn can_stop_early(sql: &str, dialect: Dialect) -> bool {
    /// Words with a parenthesis that have no effect on the data.
    const SAFE: &[&str] = &[
        "ABS",
        "ALL",
        "AND",
        "ANY",
        "ARRAY_AGG",
        "AS",
        "AVG",
        "BY",
        "CAST",
        "CEIL",
        "CHAR",
        "COALESCE",
        "CONCAT",
        "COUNT",
        "DATE",
        "DATE_TRUNC",
        "DECIMAL",
        "DISTINCT",
        "ELSE",
        "EXISTS",
        "EXCEPT",
        "EXTRACT",
        "FILTER",
        "FLOOR",
        "FROM",
        "GREATEST",
        "IFNULL",
        "IN",
        "INTERSECT",
        "JOIN",
        "LATERAL",
        "LEAST",
        "LEFT",
        "LENGTH",
        "LIKE",
        "LOWER",
        "MATERIALIZED",
        "MAX",
        "MIN",
        "NOT",
        "NOW",
        "NULLIF",
        "NUMERIC",
        "ON",
        "OR",
        "OVER",
        "PARTITION",
        "REPLACE",
        "RIGHT",
        "ROUND",
        "ROW_NUMBER",
        "SELECT",
        "SUBSTR",
        "SUBSTRING",
        "SUM",
        "THEN",
        "TO_CHAR",
        "TRIM",
        "UNION",
        "UPPER",
        "USING",
        "VALUES",
        "VARCHAR",
        "WHEN",
        "WHERE",
    ];
    let tokens = scan(sql, dialect);
    let calls = tokens.windows(2).any(|pair| {
        pair[1].0 == Token::Symbol('(')
            && match &pair[0].0 {
                Token::Word(word) => !SAFE.contains(&word.as_str()),
                Token::Symbol(symbol) => matches!(symbol, '"' | '`' | '['),
                _ => false,
            }
    });
    !calls && !risk(sql, dialect).writes
}

/// `true` if the list of tables or their columns can change.
pub fn changes_tables(sql: &str, dialect: Dialect) -> bool {
    matches!(
        scan(sql, dialect).first(),
        Some((Token::Word(word), _))
            if matches!(word.as_str(), "CREATE" | "DROP" | "ALTER" | "RENAME")
    )
}

/// `USE` in MySQL. A comment that the server runs can contain it also.
pub fn can_change_database(sql: &str, dialect: Dialect) -> bool {
    let tokens = scan(sql, dialect);
    let first = tokens.first().map(|(token, _)| token);
    dialect == Dialect::MySql
        && (first == Some(&Token::Word("USE".into()))
            || tokens
                .iter()
                .any(|(token, _)| *token == Token::ExecutableComment))
}

/// `true` if the statement changes only the session of the user, not the data. All other forms of
/// `SET` count as a change, because they can change the server or call a function.
pub fn changes_only_session(sql: &str, dialect: Dialect) -> bool {
    let tokens = scan(sql, dialect);
    let is_special =
        |token: &Token| matches!(token, Token::ExecutableComment | Token::Symbol('(' | '@'));
    if tokens.iter().any(|(token, _)| is_special(token)) {
        return false;
    }
    let words: Vec<&str> = tokens
        .iter()
        .filter_map(|(token, _)| match token {
            Token::Word(word) => Some(word.as_str()),
            _ => None,
        })
        .collect();
    matches!(
        (dialect, words.as_slice()),
        (Dialect::MySql, ["USE", ..] | ["SET", "NAMES", ..])
            | (Dialect::Postgres, ["SET", "SEARCH_PATH", ..])
            | (_, ["BEGIN"] | ["START", "TRANSACTION"] | ["ROLLBACK"])
    )
}

/// `Some(true)` if the statement starts a transaction, and `Some(false)` if it ends one.
pub fn transaction_after(sql: &str, dialect: Dialect) -> Option<bool> {
    let tokens = scan(sql, dialect);
    let mut words = tokens.iter().filter_map(|(token, _)| match token {
        Token::Word(word) => Some(word.as_str()),
        _ => None,
    });
    let first = words.next()?;
    let rest: Vec<_> = words.collect();
    match first {
        "BEGIN" => Some(true),
        "START" if rest.first() == Some(&"TRANSACTION") => Some(true),
        // `AND CHAIN` starts the next transaction, and `ROLLBACK TO` goes to a savepoint.
        "COMMIT" | "END" | "ROLLBACK" | "ABORT" if rest.contains(&"CHAIN") => {
            Some(!rest.contains(&"NO"))
        }
        "ROLLBACK" if rest.contains(&"TO") => None,
        "COMMIT" | "END" | "ROLLBACK" | "ABORT" => Some(false),
        _ => None,
    }
}

/// Looks for an UPDATE or a DELETE that has no WHERE of its own. The WHERE of a subquery does not
/// limit the rows.
fn changes_all_rows(tokens: &[(Token, Range<usize>)], words: &[&str]) -> bool {
    match words.first() {
        Some(&("UPDATE" | "DELETE" | "WITH")) => {}
        // EXPLAIN runs the statement only with ANALYZE.
        Some(&"EXPLAIN") if words.contains(&"ANALYZE") => {}
        _ => return false,
    }
    let mut depth = 0i32;
    let mut previous = "";
    // The depth of each UPDATE or DELETE that has no WHERE yet.
    let mut open: Vec<i32> = Vec::new();
    for (token, _) in tokens {
        match token {
            Token::Symbol('(') => depth += 1,
            Token::Symbol(')') => {
                if open.last() == Some(&depth) {
                    return true;
                }
                depth -= 1;
            }
            Token::Word(word) => {
                match word.as_str() {
                    // `FOR UPDATE`, `ON DELETE`, `DO UPDATE`, and `KEY UPDATE` are clauses.
                    "UPDATE" | "DELETE" if !matches!(previous, "FOR" | "ON" | "DO" | "KEY") => {
                        open.push(depth);
                    }
                    "WHERE" if open.last() == Some(&depth) => _ = open.pop(),
                    _ => {}
                }
                previous = word;
            }
            _ => {}
        }
    }
    !open.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(sql: &str, dialect: Dialect) -> Vec<&str> {
        split(sql, dialect).into_iter().map(|r| &sql[r]).collect()
    }

    #[test]
    fn knows_the_statements_for_the_session() {
        let (mysql, postgres) = (Dialect::MySql, Dialect::Postgres);
        for (sql, dialect) in [
            ("use blog", mysql),
            ("-- a\nUSE `blog`", mysql),
            ("set names utf8mb4", mysql),
            ("begin", postgres),
            ("set search_path to sales", postgres),
        ] {
            assert!(changes_only_session(sql, dialect), "{sql}");
        }
        for (sql, dialect) in [
            ("set global max_connections = 1", mysql),
            ("set names utf8 /*! , @@global.x = 1 */", mysql),
            ("set password = 'a'", mysql),
            ("set search_path = f()", postgres),
            (
                "set session characteristics as transaction read write",
                postgres,
            ),
            ("begin read write", postgres),
            ("commit", postgres),
            ("use blog", postgres),
        ] {
            assert!(!changes_only_session(sql, dialect), "{sql}");
        }
        assert!(can_change_database("/*! use blog */", mysql));
        assert!(!can_change_database("select 1", mysql));
    }

    #[test]
    fn splits_and_ignores_empty_statements() {
        assert_eq!(
            parts(" select 1 ;; -- nothing\n; select 2", Dialect::Sqlite),
            ["select 1", "select 2"]
        );
        assert!(parts("-- only a comment", Dialect::Postgres).is_empty());
    }

    #[test]
    fn semicolons_in_quotes_and_comments_do_not_split() {
        for sql in [
            "select ';', \"a;b\" /* ; */ -- ;\n, 1",
            "select $$ a; b $$, $x$ ; $$ ; $x$",
            "select /* a /* ; */ ; */ 1",
            "select E'\\'; ', 'a'';'",
        ] {
            assert_eq!(parts(sql, Dialect::Postgres), [sql]);
        }
        assert_eq!(parts("select '\\';' # ;", Dialect::MySql).len(), 1);
    }

    #[test]
    fn a_backslash_is_a_normal_character_in_postgres_and_sqlite() {
        for dialect in [Dialect::Postgres, Dialect::Sqlite] {
            assert_eq!(parts(r"select '\'; select 2", dialect).len(), 2);
        }
    }

    #[test]
    fn hidden_statements_are_visible() {
        for sql in [
            "SELECT 1 --\r; DELETE FROM victim",
            "SELECT $😀$ ' $😀$; DELETE FROM victim; --'",
            "SELECT 1 AS 😀$a$; DELETE FROM victim; -- $a$",
        ] {
            assert_eq!(parts(sql, Dialect::Postgres).len(), 2, "{sql}");
        }
    }

    #[test]
    fn a_quote_in_a_name_or_in_a_continued_text_hides_nothing() {
        for (sql, dialect) in [
            (
                "WITH a AS (SELECT 1 AS [']) DELETE FROM t --'",
                Dialect::Sqlite,
            ),
            (
                "WITH a AS (SELECT E'x'\n'\\'' AS c) DELETE FROM t --'",
                Dialect::Postgres,
            ),
        ] {
            let risk = risk(sql, dialect);
            assert!(risk.writes && risk.no_where, "{sql}");
        }
        // Without a new line, or without the E, a backslash is a normal character.
        assert_eq!(
            parts("select 'a'\n'\\'; select 2", Dialect::Postgres).len(),
            2
        );
        assert_eq!(parts("select a[1]; select 2", Dialect::Postgres).len(), 2);
    }

    #[test]
    fn a_statement_with_an_unknown_function_runs_to_its_end() {
        let can_stop = |sql| can_stop_early(sql, Dialect::Postgres);
        assert!(can_stop("select * from a where b in (1, 2)"));
        assert!(can_stop("select lower(b), count(*) from a group by 1"));
        assert!(!can_stop("select archive(id) from a"));
        assert!(!can_stop("select \"Archive\"(id) from a"));
        assert!(!can_stop("delete from a"));
    }

    #[test]
    fn follows_transactions() {
        let after = |sql| transaction_after(sql, Dialect::Postgres);
        assert_eq!(after("begin"), Some(true));
        assert_eq!(after("start transaction read only"), Some(true));
        assert_eq!(after("commit"), Some(false));
        assert_eq!(after("rollback to savepoint a"), None);
        assert_eq!(after("commit and chain"), Some(true));
        assert_eq!(after("select 1"), None);
    }

    #[test]
    fn mysql_double_dash_needs_a_space() {
        assert_eq!(parts("select 1--1; select 2", Dialect::MySql).len(), 2);
        assert_eq!(parts("select 1--1; select 2", Dialect::Postgres).len(), 1);
    }

    #[test]
    fn trigger_bodies_stay_together() {
        let sql = "create trigger t after insert on a begin update b set x = case when 1 then 2 end; delete from c; end";
        assert_eq!(
            parts(&format!("{sql}; select 1"), Dialect::Sqlite),
            [sql, "select 1"]
        );
        let sql = "create procedure p() begin if 1 then select 1; end if; case 1 when 1 then select 2; end case; end";
        assert_eq!(
            parts(&format!("{sql}; select 1"), Dialect::MySql),
            [sql, "select 1"]
        );
    }

    #[test]
    fn mysql_scripts_can_change_the_delimiter() {
        let body = "create procedure p()\nbegin\n  delete from a where b = '$$';\n  select 1;\nend";
        let sql = format!("select 1;\nDELIMITER $$\n{body}$$\n-- note $$\ndelimiter ;\nselect 2;");
        assert_eq!(parts(&sql, Dialect::MySql), ["select 1", body, "select 2"]);
        assert_eq!(
            parts("select 'x\ndelimiter $$\n'; select 2", Dialect::MySql).len(),
            2
        );
    }

    #[test]
    fn finds_an_open_comment_or_text() {
        let open = |sql| ends_in_comment_or_text(sql, Dialect::MySql);
        for sql in [
            "select 1 -- a",
            "/* a\n",
            "# a",
            "select 'a",
            "select 'a--b' /* c",
        ] {
            assert!(open(sql), "{sql}");
        }
        for sql in ["", "select 'a--b', na", "-- a\nsel", "/* a */ sel"] {
            assert!(!open(sql), "{sql}");
        }
    }

    #[test]
    fn transactions_are_separate_statements() {
        assert_eq!(parts("begin; select 1; end;", Dialect::Postgres).len(), 3);
    }

    #[test]
    fn finds_the_statement_at_the_cursor() {
        let sql = "select 1;\n\nselect 2;\n";
        let at = |cursor| &sql[statement_at(sql, cursor, Dialect::Sqlite).unwrap()];
        assert_eq!(at(3), "select 1");
        assert_eq!(at(9), "select 1");
        assert_eq!(at(12), "select 2");
        assert_eq!(at(sql.len()), "select 2");
        assert_eq!(statement_at("  ", 1, Dialect::Sqlite), None);
    }

    #[test]
    fn survives_unterminated_and_unicode_text() {
        for dialect in Dialect::ALL {
            for sql in [
                "select 'abc",
                "/* a",
                "$x$ a",
                "select 'a\\",
                "ñandú 🎲; 你好",
                "$",
            ] {
                split(sql, dialect);
                risk(sql, dialect);
            }
        }
    }

    #[test]
    fn classifies_risk() {
        let writes = |sql| risk(sql, Dialect::Postgres).writes;
        assert!(!writes("select 'delete' from a"));
        assert!(!writes("with a as (select 1) select * from a"));
        assert!(!writes("explain select 1"));
        assert!(writes("explain analyze delete from a where id = 1"));
        assert!(writes(
            "with a as (delete from b returning *) select * from a"
        ));
        assert!(writes("select * into b from a"));
        assert!(writes("call do_it()"));
        assert!(risk("/*! drop table a */", Dialect::MySql).writes);
        assert!(risk("pragma journal_mode = wal", Dialect::Sqlite).writes);
    }

    #[test]
    fn finds_a_missing_where() {
        let no_where = |sql| risk(sql, Dialect::Postgres).no_where;
        assert!(no_where("delete from a"));
        assert!(no_where("update a set b = 'where'"));
        assert!(no_where("update a set b = 1 -- where id = 1"));
        assert!(!no_where("update a set b = 1 where id = 1"));
        assert!(no_where(
            "update a set b = (select c from d where d.id = 1)"
        ));
        assert!(no_where(
            "with x as (select 1 from b where c = 1) delete from a"
        ));
        assert!(no_where(
            "with x as (delete from a returning *) select * from x where b = 1"
        ));
        assert!(!no_where(
            "with x as (delete from a where b = 1 returning *) select * from x"
        ));
        assert!(no_where("explain analyze delete from a"));
        assert!(!no_where("explain delete from a"));
        assert!(!no_where("with x as (select 1) select * from a for update"));
        assert!(!no_where("select 1"));
    }
}
