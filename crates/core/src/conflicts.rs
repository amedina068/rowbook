//! Finds the rows that another program changed after the user loaded them.
//!
//! A save reads each row again in its transaction and compares the values here, not in SQL. The
//! grid and this read get the same text from the server, so a comparison works for all types.

use crate::{ChangeSet, ColumnInfo, Dialect, Error, NewValue, Result, TableRef, Value};

/// One changed row that the save reads again.
#[derive(Debug, Clone)]
pub struct RowCheck {
    pub(crate) sql: String,
    row: usize,
    /// The condition that finds the row, for example `"id" = '4'`.
    key: String,
    cells: Vec<CheckedCell>,
}

#[derive(Debug, Clone)]
struct CheckedCell {
    column: usize,
    name: String,
    old: Value,
    /// `None` if the user deletes the row.
    new: Option<NewValue>,
}

/// A row that has other values in the database than in the grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// The index in the loaded rows.
    pub row: usize,
    pub key: String,
    pub cells: Vec<ConflictCell>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConflictCell {
    /// The index in the columns of the table.
    pub column: usize,
    pub name: String,
    pub old: Value,
    pub current: Value,
    /// The value of the user. `None` if the user deletes the row.
    pub new: Option<NewValue>,
}

impl RowCheck {
    /// Compares the row in the database with the row that the user saw.
    pub(crate) fn compare(&self, rows: Vec<Vec<Value>>) -> Result<Option<Conflict>> {
        let Some(row) = rows.into_iter().next() else {
            return Err(Error::RowGone(self.key.clone()));
        };
        let cells: Vec<_> = self
            .cells
            .iter()
            .zip(row)
            .filter(|(cell, current)| {
                // If both made the same change, there is nothing to decide.
                let is_same = cell.new.as_ref().is_some_and(|new| new.is_same(current));
                cell.old != *current && !is_same
            })
            .map(|(cell, current)| ConflictCell {
                column: cell.column,
                name: cell.name.clone(),
                old: cell.old.clone(),
                current,
                new: cell.new.clone(),
            })
            .collect();
        Ok((!cells.is_empty()).then(|| Conflict {
            row: self.row,
            key: self.key.clone(),
            cells,
        }))
    }
}

impl ChangeSet {
    /// The reads that find conflicts. An update looks at the cells that the user changed. A delete
    /// looks at the full row, because the user decided from all its values.
    pub fn checks(
        &self,
        dialect: Dialect,
        table: &TableRef,
        columns: &[ColumnInfo],
        rows: &[Vec<Value>],
    ) -> Result<Vec<RowCheck>> {
        let check = |row: usize, cells: Vec<(usize, Option<NewValue>)>| -> Result<RowCheck> {
            let key = row_filter(dialect, table, columns, &rows[row])?;
            let names: Vec<_> = cells
                .iter()
                .map(|(column, _)| dialect.quote_ident(&columns[*column].name))
                .collect();
            // The lock stops other changes until the end of the save. PostgreSQL permits the lock
            // only to a user that can also update, so a delete there has no lock.
            let is_delete = cells.iter().any(|(_, new)| new.is_none());
            let lock = match dialect {
                // The transaction already has the only write lock of the file.
                Dialect::Sqlite => "",
                Dialect::Postgres if is_delete => "",
                _ => " FOR UPDATE",
            };
            Ok(RowCheck {
                sql: format!(
                    "SELECT {} FROM {} WHERE {key}{lock}",
                    names.join(", "),
                    table.quoted(dialect)
                ),
                row,
                key,
                cells: cells
                    .into_iter()
                    .map(|(column, new)| CheckedCell {
                        column,
                        name: columns[column].name.clone(),
                        old: rows[row][column].clone(),
                        new,
                    })
                    .collect(),
            })
        };
        let deletes = self.deleted_rows().map(|row| {
            // A generated value can change with the time.
            let stored = (0..columns.len()).filter(|column| !columns[*column].generated);
            check(row, stored.map(|column| (column, None)).collect())
        });
        let updates = self.updated_rows().map(|(row, cells)| {
            let cells = cells.iter();
            check(row, cells.map(|(c, new)| (*c, Some(new.clone()))).collect())
        });
        deletes.chain(updates).collect()
    }
}

/// The condition that finds one row by its primary key.
pub(crate) fn row_filter(
    dialect: Dialect,
    table: &TableRef,
    columns: &[ColumnInfo],
    row: &[Value],
) -> Result<String> {
    let mut parts = Vec::new();
    for (column, value) in columns.iter().zip(row).filter(|(c, _)| c.is_key()) {
        let name = dialect.quote_ident(&column.name);
        parts.push(match value {
            // SQLite permits NULL in a primary key.
            Value::Null => format!("{name} IS NULL"),
            _ => format!("{name} = {}", value.literal(dialect)?),
        });
    }
    if parts.is_empty() {
        return Err(Error::NoPrimaryKey(table.name.clone()));
    }
    Ok(parts.join(" AND "))
}
