//! Rows as text for other programs.

use crate::{Dialect, Result, TableRef, Value};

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
            let header = columns.iter().map(|name| csv_text(name));
            let mut lines = vec![header.collect::<Vec<_>>().join(",")];
            lines.extend(rows.iter().map(|row| {
                let cells = row.iter().map(|value| match value.display() {
                    // NULL has no quotes, and an empty text has quotes.
                    None => String::new(),
                    Some(text) if text.is_empty() => "\"\"".into(),
                    Some(text) => csv_text(&text),
                });
                cells.collect::<Vec<_>>().join(",")
            }));
            lines.join("\n") + "\n"
        }
        Format::Json => {
            let objects = rows.iter().map(|row| {
                let fields = row.iter().enumerate().map(|(index, value)| {
                    let name = json_text(columns.get(index).map_or("", String::as_str));
                    let is_numeric = numeric.get(index).copied().unwrap_or(false);
                    format!("    {name}: {}", json_value(value, is_numeric))
                });
                format!("  {{\n{}\n  }}", fields.collect::<Vec<_>>().join(",\n"))
            });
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
