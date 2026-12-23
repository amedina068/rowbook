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
}

type Cells = BTreeMap<usize, NewValue>;

#[derive(Debug, Clone, Default, PartialEq)]
struct State {
    updates: BTreeMap<usize, Cells>,
    deletes: BTreeSet<usize>,
    inserts: Vec<Cells>,
}

/// The staged changes of one page of one table. Rows and columns are indexes into that page.
/// Inserted rows come after the rows of the page.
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

    /// The staged value of a cell. `row_count` is the number of rows in the page.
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

    /// Marks a row for deletion, or removes the mark. An inserted row goes away immediately.
    pub fn toggle_delete(&mut self, row: usize, row_count: usize) {
        self.change(|state| match row.checked_sub(row_count) {
            Some(insert) => {
                if insert < state.inserts.len() {
                    state.inserts.remove(insert);
                }
            }
            None => {
                if !state.deletes.remove(&row) {
                    state.deletes.insert(row);
                }
            }
        });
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
            for (index, _) in columns.iter().enumerate().filter(|(_, c)| c.primary_key) {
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
                    _ => value.literal(dialect)?,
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
                .map(|(_, value)| value.literal(dialect))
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
        [("id", true), ("name", false)]
            .map(|(name, primary_key)| ColumnInfo {
                name: name.into(),
                data_type: "text".into(),
                nullable: !primary_key,
                default: None,
                primary_key,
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
        changes.toggle_delete(1, 2);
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
        changes.toggle_delete(0, 2);
        let mut columns = columns();
        columns[0].primary_key = false;
        let table = TableRef::new(None, "t");
        let result = changes.statements(Dialect::Sqlite, &table, &columns, &rows());
        assert!(matches!(result, Err(Error::NoPrimaryKey(_))));
    }
}
