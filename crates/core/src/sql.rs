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
    while at < bytes.len() {
        let start = at;
        let rest = &sql[at..];
        let byte = bytes[at];
        if rest.starts_with("--") && (dialect != Dialect::MySql || mysql_dash_comment(rest))
            || (byte == b'#' && dialect == Dialect::MySql)
        {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if rest.starts_with("/*") {
            at += block_comment_len(rest, dialect == Dialect::Postgres);
            if dialect == Dialect::MySql && (rest.starts_with("/*!") || rest.starts_with("/*M!")) {
                tokens.push((Token::ExecutableComment, start..at));
            }
        } else if matches!(byte, b'\'' | b'"' | b'`') {
            let escape_string = byte == b'\''
                && dialect == Dialect::Postgres
                && matches!(tokens.last(), Some((Token::Word(word), range))
                    if word == "E" && range.end == start);
            let backslash = escape_string || (dialect == Dialect::MySql && byte != b'`');
            at += quoted_len(rest.as_bytes(), backslash);
            tokens.push((Token::Symbol(byte as char), start..at));
        } else if byte == b'$'
            && dialect == Dialect::Postgres
            && let Some(len) = dollar_quoted_len(rest)
        {
            at += len;
            tokens.push((Token::Symbol('$'), start..at));
        } else if byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80 {
            let len = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                .unwrap_or(rest.len());
            // A character that is not ASCII and not alphanumeric, for example an emoji, has len 0.
            at += len.max(rest.chars().next().map_or(1, char::len_utf8));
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
    if name.starts_with(|c: char| c.is_ascii_digit())
        || !name.chars().all(|c| c.is_alphanumeric() || c == '_')
    {
        return None;
    }
    let body = text[tag_end..].find(tag);
    Some(body.map_or(text.len(), |end| tag_end + end + tag_end))
}

/// The byte range of each statement, without the semicolon and the outer spaces.
pub fn split(sql: &str, dialect: Dialect) -> Vec<Range<usize>> {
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
    let changes_rows = matches!(words.first(), Some(&"UPDATE" | &"DELETE"))
        || (words.first() == Some(&"WITH") && has(&["UPDATE", "DELETE"]));
    Risk {
        writes: !read || executable,
        no_where: changes_rows && !has(&["WHERE"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(sql: &str, dialect: Dialect) -> Vec<&str> {
        split(sql, dialect).into_iter().map(|r| &sql[r]).collect()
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
        assert!(!no_where("select 1"));
    }
}
