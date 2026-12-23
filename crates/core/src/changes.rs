//! Edits that stay local until the user commits them.

use std::collections::{BTreeMap, BTreeSet};

use crate::{ColumnInfo, Dialect, Error, Result, TableRef, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewValue {
    Null,
    Default,
    Text(String),
}

impl NewValue {
    fn literal(&self, dialect: Dialect) -> Result<String> {
        match self {
            NewValue::Null => Ok("NULL".into()),
            NewValue::Default => Ok("DEFAULT".into()),
            NewValue::Text(text) => dialect.quote_text(text),
        }
    }

    /// The literal for one column. Some columns keep the type of the literal, so a number must
    /// stay a number.
    fn literal_for(
        &self,
        dialect: Dialect,
        column: &ColumnInfo,
        old: Option<&Value>,
    ) -> Result<String> {
        if let NewValue::Text(text) = self {
            let keeps_type = match dialect {
                // For BIT, the text '1' is the character code 49.
                Dialect::MySql => column.data_type.to_lowercase().starts_with("bit"),
                Dialect::Sqlite => matches!(old, Some(Value::Number(_))),
                Dialect::Postgres => false,
            };
            if keeps_type && is_number(text) {
                return Ok(text.clone());
            }
        }
        self.literal(dialect)
    }
}

/// A plain decimal number. Words such as `inf` and `nan` are not SQL literals.
fn is_number(text: &str) -> bool {
    text.parse::<f64>().is_ok_and(f64::is_finite)
        && text.ends_with(|c: char| c.is_ascii_digit())
        && !text.starts_with('+')
}

type Cells = BTreeMap<usize, NewValue>;

#[derive(Debug, Clone, Default, PartialEq)]
struct State {
    updates: BTreeMap<usize, Cells>,
    deletes: BTreeSet<usize>,
    inserts: Vec<Cells>,
}

/// The staged changes of one table. Rows and columns are indexes into the loaded rows. More rows
/// can come after them, but if other rows replace them, the changes must start again. Inserted
/// rows come after the loaded rows.
#[derive(Debug, Clone, Default)]
pub struct ChangeSet {
    state: State,
    undo: Vec<State>,
    redo: Vec<State>,
}

impl ChangeSet {
    pub fn is_empty(&self) -> bool {
        self.state == State::default()
    }

    /// The number of rows that the commit deletes.
    pub fn delete_count(&self) -> usize {
        self.state.deletes.len()
    }

    /// The number of rows that the commit changes.
    pub fn len(&self) -> usize {
        let updates = self.state.updates.keys();
        updates
            .filter(|row| !self.state.deletes.contains(row))
            .count()
            + self.state.deletes.len()
            + self.state.inserts.len()
    }

    pub fn inserted_rows(&self) -> usize {
        self.state.inserts.len()
    }

    pub fn is_deleted(&self, row: usize) -> bool {
        self.state.deletes.contains(&row)
    }

    /// The staged value of a cell. `row_count` is the number of loaded rows.
    pub fn get(&self, row: usize, column: usize, row_count: usize) -> Option<&NewValue> {
        match row.checked_sub(row_count) {
            Some(insert) => self.state.inserts.get(insert)?.get(&column),
            None => self.state.updates.get(&row)?.get(&column),
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut State)) {
        let mut next = self.state.clone();
        change(&mut next);
        if next != self.state {
            self.undo.push(std::mem::replace(&mut self.state, next));
            self.redo.clear();
        }
    }

    /// Stages a value. If the value is equal to the original, the staged change goes away.
    pub fn set(&mut self, row: usize, column: usize, value: NewValue, rows: &[Vec<Value>]) {
        self.change(|state| match row.checked_sub(rows.len()) {
            Some(insert) => {
                if let Some(cells) = state.inserts.get_mut(insert) {
                    cells.insert(column, value);
                }
            }
            None => {
                let same = match (&rows[row][column], &value) {
                    (Value::Null, NewValue::Null) => true,
                    (Value::Text(old) | Value::Number(old), NewValue::Text(new)) => old == new,
                    _ => false,
                };
                let cells = state.updates.entry(row).or_default();
                if same {
                    cells.remove(&column);
                } else {
                    cells.insert(column, value);
                }
                if cells.is_empty() {
                    state.updates.remove(&row);
                }
            }
        });
    }

    pub fn insert_row(&mut self) {
        self.change(|state| state.inserts.push(Cells::new()));
    }

    /// Marks the rows for deletion in one step. If all of them have a mark, removes the marks. An
    /// inserted row goes away immediately.
    pub fn toggle_delete(&mut self, rows: &[usize], row_count: usize) {
        let mut rows = rows.to_vec();
        // Remove the last row first, so the indexes of the other rows stay correct.
        rows.sort_unstable_by(|a, b| b.cmp(a));
        self.change(|state| {
            let loaded = rows.iter().filter(|row| **row < row_count);
            let keep = loaded.clone().all(|row| state.deletes.contains(row));
            for row in loaded {
                if keep {
                    state.deletes.remove(row);
                } else {
                    state.deletes.insert(*row);
                }
            }
            for insert in rows.iter().filter_map(|row| row.checked_sub(row_count)) {
                if insert < state.inserts.len() {
                    state.inserts.remove(insert);
                }
            }
        });
    }

    /// Removes all changes in one step, so one undo restores them.
    pub fn discard(&mut self) {
        self.change(|state| *state = State::default());
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(state) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.state, state));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(state) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.state, state));
        true
    }

    /// The statements of the commit: deletes, then updates, then inserts. Each one must change
    /// exactly one row.
    pub fn statements(
        &self,
        dialect: Dialect,
        table: &TableRef,
        columns: &[ColumnInfo],
        rows: &[Vec<Value>],
    ) -> Result<Vec<String>> {
        let target = table.quoted(dialect);
        let ident = |column: usize| dialect.quote_ident(&columns[column].name);
        let row_filter = |row: usize| -> Result<String> {
            let mut parts = Vec::new();
            for (index, _) in columns.iter().enumerate().filter(|(_, c)| c.is_key()) {
                let value = &rows[row][index];
                parts.push(match value {
                    // SQLite permits NULL in a primary key.
                    Value::Null => format!("{} IS NULL", ident(index)),
                    _ => format!("{} = {}", ident(index), value.literal(dialect)?),
                });
            }
            if parts.is_empty() {
                return Err(Error::NoPrimaryKey(table.name.clone()));
            }
            Ok(parts.join(" AND "))
        };

        let mut statements = Vec::new();
        for &row in &self.state.deletes {
            statements.push(format!("DELETE FROM {target} WHERE {}", row_filter(row)?));
        }
        for (&row, cells) in &self.state.updates {
            if self.state.deletes.contains(&row) {
                continue;
            }
            let mut sets = Vec::new();
            for (&column, value) in cells {
                let value = match (value, dialect) {
                    // SQLite has no DEFAULT keyword in UPDATE, so use the default expression.
                    (NewValue::Default, Dialect::Sqlite) => columns[column]
                        .default
                        .as_ref()
                        .map_or("NULL".into(), |default| format!("({default})")),
                    _ => value.literal_for(dialect, &columns[column], rows[row].get(column))?,
                };
                sets.push(format!("{} = {value}", ident(column)));
            }
            statements.push(format!(
                "UPDATE {target} SET {} WHERE {}",
                sets.join(", "),
                row_filter(row)?
            ));
        }
        for cells in &self.state.inserts {
            // A column that is not in the list gets its default value in all dialects.
            let cells: Vec<_> = cells
                .iter()
                .filter(|(_, value)| **value != NewValue::Default)
                .collect();
            if cells.is_empty() {
                statements.push(match dialect {
                    Dialect::MySql => format!("INSERT INTO {target} () VALUES ()"),
                    _ => format!("INSERT INTO {target} DEFAULT VALUES"),
                });
                continue;
            }
            let names: Vec<_> = cells.iter().map(|(column, _)| ident(**column)).collect();
            let values = cells
                .iter()
                .map(|(column, value)| value.literal_for(dialect, &columns[**column], None))
                .collect::<Result<Vec<_>>>()?;
            statements.push(format!(
                "INSERT INTO {target} ({}) VALUES ({})",
                names.join(", "),
                values.join(", ")
            ));
        }
        Ok(statements)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns() -> Vec<ColumnInfo> {
        [("id", Some(1)), ("name", None)]
            .map(|(name, primary_key)| ColumnInfo {
                name: name.into(),
                data_type: "text".into(),
                nullable: primary_key.is_none(),
                default: None,
                primary_key,
                generated: false,
            })
            .to_vec()
    }

    fn rows() -> Vec<Vec<Value>> {
        vec![
            vec![Value::Text("1".into()), Value::Text("Ana".into())],
            vec![Value::Text("2".into()), Value::Null],
        ]
    }

    fn text(value: &str) -> NewValue {
        NewValue::Text(value.into())
    }

    fn sql(changes: &ChangeSet, dialect: Dialect) -> Vec<String> {
        changes
            .statements(dialect, &TableRef::new(None, "t"), &columns(), &rows())
            .unwrap()
    }

    #[test]
    fn generates_deletes_updates_and_inserts() {
        let mut changes = ChangeSet::default();
        changes.set(0, 1, text("O'Hara"), &rows());
        changes.toggle_delete(&[1], 2);
        changes.insert_row();
        changes.set(2, 1, text("new"), &rows());
        changes.insert_row();
        assert_eq!(changes.len(), 4);
        assert_eq!(
            sql(&changes, Dialect::Postgres),
            [
                r#"DELETE FROM "t" WHERE "id" = '2'"#,
                r#"UPDATE "t" SET "name" = 'O''Hara' WHERE "id" = '1'"#,
                r#"INSERT INTO "t" ("name") VALUES ('new')"#,
                r#"INSERT INTO "t" DEFAULT VALUES"#,
            ]
        );
    }

    #[test]
    fn a_new_primary_key_uses_the_old_key_in_where() {
        let mut changes = ChangeSet::default();
        changes.set(0, 0, text("9"), &rows());
        assert_eq!(
            sql(&changes, Dialect::MySql),
            ["UPDATE `t` SET `id` = '9' WHERE `id` = '1'"]
        );
    }

    #[test]
    fn mysql_text_with_a_backslash_does_not_escape_the_quote() {
        let mut changes = ChangeSet::default();
        changes.set(0, 1, text("\\"), &rows());
        assert_eq!(
            sql(&changes, Dialect::MySql),
            ["UPDATE `t` SET `name` = CONVERT(0x5c USING utf8mb4) WHERE `id` = '1'"]
        );
    }

    #[test]
    fn a_number_stays_a_number() {
        let rows = vec![vec![Value::Number("1".into()), Value::Number("5".into())]];
        let update = |dialect, data_type: &str, new: &str| {
            let mut columns = columns();
            columns[1].data_type = data_type.into();
            let mut changes = ChangeSet::default();
            changes.set(0, 1, text(new), &rows);
            let table = TableRef::new(None, "t");
            let sql = changes
                .statements(dialect, &table, &columns, &rows)
                .unwrap();
            let value = sql[0].split(" = ").nth(1).unwrap();
            value
                .strip_suffix(" WHERE \"id\"")
                .or(value.strip_suffix(" WHERE `id`"))
                .unwrap()
                .to_string()
        };
        assert_eq!(update(Dialect::Sqlite, "", "6"), "6");
        assert_eq!(update(Dialect::Sqlite, "", "-1.5e3"), "-1.5e3");
        assert_eq!(update(Dialect::Sqlite, "", "inf"), "'inf'");
        assert_eq!(update(Dialect::Sqlite, "", "6 or 1"), "'6 or 1'");
        assert_eq!(update(Dialect::MySql, "bit(1)", "0"), "0");
        assert_eq!(update(Dialect::MySql, "int", "6"), "'6'");
    }

    #[test]
    fn one_undo_restores_a_discard() {
        let mut changes = ChangeSet::default();
        changes.set(0, 1, text("a"), &rows());
        changes.toggle_delete(&[1], 2);
        changes.discard();
        assert!(changes.is_empty());
        assert!(changes.undo());
        assert_eq!(changes.len(), 2);
    }

    #[test]
    fn the_original_value_removes_the_change() {
        let mut changes = ChangeSet::default();
        changes.set(1, 1, text(""), &rows());
        assert!(!changes.is_empty());
        changes.set(1, 1, NewValue::Null, &rows());
        assert!(changes.is_empty());
    }

    #[test]
    fn undo_and_redo() {
        let mut changes = ChangeSet::default();
        changes.set(0, 1, text("a"), &rows());
        changes.set(0, 1, text("b"), &rows());
        assert!(changes.undo());
        assert_eq!(changes.get(0, 1, 2), Some(&text("a")));
        assert!(changes.undo());
        assert!(changes.is_empty());
        assert!(!changes.undo());
        assert!(changes.redo() && changes.redo() && !changes.redo());
        assert_eq!(changes.get(0, 1, 2), Some(&text("b")));
    }

    #[test]
    fn refuses_a_table_without_a_primary_key() {
        let mut changes = ChangeSet::default();
        changes.toggle_delete(&[0], 2);
        let mut columns = columns();
        columns[0].primary_key = None;
        let table = TableRef::new(None, "t");
        let result = changes.statements(Dialect::Sqlite, &table, &columns, &rows());
        assert!(matches!(result, Err(Error::NoPrimaryKey(_))));
    }
}
