//! The table of values. The table tab and the query tab use it.

use std::sync::{Arc, LazyLock};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex,
    input::{Input, InputState},
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    table::{Column, ColumnSort, TableDelegate, TableEvent, TableSelection, TableState},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowbook_core::{
    ChangeSet, ColumnInfo, Dialect, NewValue, Sort, TableRef, Value,
    export::{Format, rows_to_inserts, rows_to_text},
};

/// A longer text does not fit in a cell, and it makes the layout slow.
const MAX_CELL_CHARS: usize = 300;

#[derive(Debug, Clone, PartialEq)]
pub enum GridEvent {
    Sort(Option<Sort>),
    Set(usize, usize, NewValue),
    Edit(usize, usize),
    ToggleDelete(Vec<usize>),
    FilterBy(usize, Value),
    /// Selects the rows from the last selected row to this one.
    SelectTo(usize),
    Copy(CopyFormat),
    ShowValue,
    FollowKey,
    LoadMore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyFormat {
    Text,
    Csv,
    Json,
    Inserts,
}

impl EventEmitter<GridEvent> for TableState<GridDelegate> {}

pub struct CellEditor {
    pub row: usize,
    pub column: usize,
    pub input: Entity<InputState>,
}

#[derive(Default)]
pub struct GridDelegate {
    columns: Vec<Column>,
    /// Numbers are on the right, so the user can compare them.
    numeric: Vec<bool>,
    /// The metadata of the table. It is empty for the result of a query.
    pub info: Vec<ColumnInfo>,
    pub rows: Vec<Vec<Value>>,
    pub changes: ChangeSet,
    pub editor: Option<CellEditor>,
    pub editable: bool,
    /// The database has more rows than the grid.
    pub has_more: bool,
    /// The text of a grid without rows.
    pub status: &'static str,
    /// The columns that contain a foreign key.
    pub links: Vec<bool>,
    /// The row and the column of the last selected cell. A range of rows starts here.
    anchor: (usize, usize),
}

enum Shown {
    Text(SharedString),
    /// NULL, DEFAULT, or a similar mark that is not a value.
    Mark(&'static str),
}

impl GridDelegate {
    pub fn set_data(&mut self, names: &[String], rows: Vec<Vec<Value>>, sort: Option<&Sort>) {
        // Another page or another order must not move the columns.
        let same_columns = self.columns.iter().map(|column| &column.name).eq(names);
        let old = std::mem::take(&mut self.columns);
        self.columns = names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                // Two columns of a query can have the same name, so the key contains the index.
                let width = match old.get(index) {
                    Some(column) if same_columns => column.width,
                    _ => width(name, &rows, index),
                };
                let column = Column::new(format!("{index}"), name.clone())
                    .width(width)
                    .min_width(px(48.))
                    // The cells add the padding, so their background has no gap.
                    .p_0()
                    .movable(false);
                match sort.filter(|sort| &sort.column == name) {
                    Some(sort) if sort.descending => column.descending(),
                    Some(_) => column.ascending(),
                    None => column,
                }
            })
            .collect();
        self.numeric = (0..names.len())
            .map(|index| {
                let mut values = rows.iter().map(|row| &row[index]);
                if let Some(info) = self.info.get(index) {
                    return info.is_numeric();
                }
                matches!(
                    values.find(|value| **value != Value::Null),
                    Some(Value::Number(_))
                )
            })
            .collect();
        self.rows = rows;
        self.changes = ChangeSet::default();
        self.editor = None;
    }

    pub fn names(&self) -> Vec<String> {
        let columns = self.columns.iter();
        columns.map(|column| column.name.to_string()).collect()
    }

    pub fn numeric(&self) -> &[bool] {
        &self.numeric
    }

    /// Keeps the widths that the user sets with the mouse.
    pub fn set_widths(&mut self, widths: &[Pixels]) {
        for (column, width) in self.columns.iter_mut().zip(widths) {
            column.width = *width;
        }
    }

    pub fn is_inserted(&self, row: usize) -> bool {
        row >= self.rows.len()
    }

    pub fn row_total(&self) -> usize {
        self.rows.len() + self.changes.inserted_rows()
    }

    /// The text of a cell, with its staged change. NULL returns `None`.
    pub fn text(&self, row: usize, column: usize) -> Option<String> {
        match self.changes.get(row, column, self.rows.len()) {
            Some(NewValue::Text(text)) => Some(text.clone()),
            Some(_) => None,
            None => self.rows.get(row)?.get(column)?.display(),
        }
    }

    /// The value from the database, without the staged change.
    pub fn value(&self, row: usize, column: usize) -> Option<&Value> {
        self.rows.get(row)?.get(column)
    }

    /// The value with its staged change. A default value is not known, so it returns `None`.
    pub fn current_value(&self, row: usize, column: usize) -> Option<Value> {
        match self.changes.get(row, column, self.rows.len()) {
            Some(NewValue::Text(text)) => Some(Value::Text(text.clone())),
            Some(NewValue::Null) => Some(Value::Null),
            Some(NewValue::Default) => None,
            None => self.value(row, column).cloned(),
        }
    }

    /// The name of a state that is not a value, for example NULL.
    pub fn mark(&self, row: usize, column: usize) -> Option<&'static str> {
        match self.shown(row, column) {
            Shown::Mark(mark) => Some(mark),
            Shown::Text(_) => None,
        }
    }

    pub fn can_edit(&self, row: usize, column: usize) -> bool {
        let blob = matches!(
            self.rows.get(row).and_then(|row| row.get(column)),
            Some(Value::Blob(_))
        );
        let generated = self.info.get(column).is_some_and(|info| info.generated);
        self.editable && !blob && !generated && !self.changes.is_deleted(row)
    }

    fn shown(&self, row: usize, column: usize) -> Shown {
        match self.changes.get(row, column, self.rows.len()) {
            Some(NewValue::Null) => return Shown::Mark("NULL"),
            Some(NewValue::Default) => return Shown::Mark("DEFAULT"),
            None if self.is_inserted(row) => return Shown::Mark("DEFAULT"),
            _ => {}
        }
        // The grid draws each cell many times, so do not copy a long value.
        let text = match self.changes.get(row, column, self.rows.len()) {
            Some(NewValue::Text(text)) => text,
            _ => match self.value(row, column) {
                None | Some(Value::Null) => return Shown::Mark("NULL"),
                Some(Value::Text(text) | Value::Number(text)) => text,
                Some(Value::Blob(bytes)) => {
                    let start = &bytes[..bytes.len().min(MAX_CELL_CHARS / 2)];
                    let text = Value::Blob(start.to_vec()).display().unwrap_or_default();
                    let end = if start.len() < bytes.len() { "…" } else { "" };
                    return Shown::Text(format!("{text}{end}").into());
                }
            },
        };
        if text.is_empty() {
            return Shown::Mark("EMPTY");
        }
        Shown::Text(one_line(text).into())
    }
}

/// All digits have the same width, so the numbers of a column align.
fn tabular() -> FontFeatures {
    static FEATURES: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    FEATURES.clone()
}

fn one_line(text: &str) -> String {
    let mut chars = text.chars();
    let mut line: String = chars
        .by_ref()
        .take(MAX_CELL_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if chars.next().is_some() {
        line.push('…');
    }
    line
}

/// Estimates the width from the first rows, so the user does not have to resize the columns.
fn width(name: &str, rows: &[Vec<Value>], column: usize) -> Pixels {
    let longest = rows
        .iter()
        .take(60)
        .map(|row| match &row[column] {
            Value::Null => 4,
            Value::Text(text) | Value::Number(text) => text.chars().take(60).count(),
            Value::Blob(bytes) => bytes.len() * 2 + 2,
        })
        .max()
        .unwrap_or(0)
        // The header also contains the sort icon.
        .max(name.chars().count() + 3);
    px((longest as f32 * 7.6 + 28.).clamp(72., 340.))
}

impl GridDelegate {
    pub fn sort_next(
        &mut self,
        column: usize,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let next = match self.columns[column].sort {
            Some(ColumnSort::Ascending) => ColumnSort::Descending,
            Some(ColumnSort::Descending) => ColumnSort::Default,
            _ => ColumnSort::Ascending,
        };
        self.perform_sort(column, next, window, cx);
    }
}

impl TableDelegate for GridDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.row_total()
    }

    fn column(&self, column: usize, _: &App) -> Column {
        self.columns[column].clone()
    }

    fn perform_sort(
        &mut self,
        column: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let name = self.columns[column].name.to_string();
        cx.emit(GridEvent::Sort(match sort {
            ColumnSort::Default => None,
            sort => Some(Sort {
                column: name,
                descending: sort == ColumnSort::Descending,
            }),
        }));
    }

    fn has_more(&self, _: &App) -> bool {
        // The new rows are at the end, so other rows must not move them.
        self.has_more && self.changes.inserted_rows() == 0
    }

    fn load_more(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        cx.emit(GridEvent::LoadMore);
    }

    fn render_th(
        &mut self,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let is_key = self.info.get(column).is_some_and(ColumnInfo::is_key);
        let is_link = self.links.get(column) == Some(&true);
        let sortable = !self.info.is_empty();
        let details = self.info.get(column).map(|info| {
            let null = if info.nullable {
                "can be NULL"
            } else {
                "not NULL"
            };
            let link = if info.generated {
                " · generated by the database"
            } else if is_link {
                " · names a row of another table"
            } else {
                ""
            };
            SharedString::from(format!("{} · {null}{link}", info.data_type))
        });
        let numeric = self.numeric[column];
        h_flex()
            .id(("header", column))
            // The full header sorts, because the icon alone is a small target.
            .when(sortable, |this| {
                this.cursor_pointer()
                    .on_click(cx.listener(move |table, _, window, cx| {
                        table.delegate_mut().sort_next(column, window, cx);
                    }))
            })
            .when_some(details, |this, details| {
                this.tooltip(move |window, cx| Tooltip::new(details.clone()).build(window, cx))
            })
            .w_full()
            .px_2()
            .when(numeric, |this| this.justify_end().pr(px(3.)))
            .gap_1()
            .overflow_hidden()
            .text_xs()
            .font_medium()
            .text_color(cx.theme().muted_foreground)
            .when(is_key, |this| {
                this.child(Icon::new(IconName::KeyRound).size_3().flex_shrink_0())
            })
            .child(self.columns[column].name.clone())
            .when(is_link, |this| {
                this.child(Icon::new(IconName::ArrowUpRight).size_3().flex_shrink_0())
            })
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if let Some(editor) = &self.editor
            && (editor.row, editor.column) == (row, column)
        {
            return div()
                .key_context("CellEditor")
                .size_full()
                .child(
                    Input::new(&editor.input)
                        .xsmall()
                        .appearance(false)
                        .px_2()
                        .text_size(px(13.)),
                )
                .into_any_element();
        }
        let theme = cx.theme();
        let deleted = self.changes.is_deleted(row);
        let changed =
            self.is_inserted(row) || self.changes.get(row, column, self.rows.len()).is_some();
        let (text, is_mark) = match self.shown(row, column) {
            Shown::Text(text) => (text, false),
            Shown::Mark(mark) => (mark.into(), true),
        };
        let numeric = self.numeric[column] && !is_mark;
        let table = cx.entity();
        h_flex()
            .id(("cell", row * self.columns.len() + column))
            .size_full()
            .px_2()
            // The table selects one cell for each click. With Shift, select a range of rows.
            .capture_any_mouse_down(cx.listener(move |_, event: &MouseDownEvent, window, cx| {
                if event.modifiers.shift && event.button == MouseButton::Left {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.emit(GridEvent::SelectTo(row));
                }
            }))
            .when(changed, |this| this.bg(theme.warning.opacity(0.16)))
            .when(deleted, |this| this.bg(theme.danger.opacity(0.1)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(13.))
                    .when(numeric, |this| this.text_right().font_features(tabular()))
                    .when(is_mark, |this| this.text_color(theme.muted_foreground))
                    .when(deleted, |this| this.line_through().text_color(theme.danger))
                    .child(text),
            )
            // The menu of `DataTable` opens only for rows, not for cells.
            .context_menu(move |menu, _, cx| cell_menu(menu, &table, row, column, cx))
            .into_any_element()
    }

    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        Some(match self.shown(row, column) {
            Shown::Text(text) => text,
            Shown::Mark(mark) => mark.into(),
        })
    }

    fn cell_text(&self, row: usize, column: usize, _: &App) -> String {
        self.text(row, column).unwrap_or_default()
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(if self.status.is_empty() {
                "No rows"
            } else {
                self.status
            })
    }
}

/// The selected rows. A selected cell selects its row.
pub fn selected_rows(grid: &TableState<GridDelegate>, cx: &App) -> Vec<usize> {
    match grid.selection() {
        TableSelection::Cell(row, _) => vec![row],
        _ => grid.selected_rows(cx),
    }
}

/// Makes a grid that selects cells, and rows with Shift. Tables and results use the same grid.
pub fn new_grid<T: 'static>(
    delegate: GridDelegate,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<TableState<GridDelegate>> {
    cx.new(|cx| {
        TableState::new(delegate, window, cx)
            .cell_selectable(true)
            .row_header(false)
            .col_selectable(false)
            .loop_selection(false)
            .multiple(true)
    })
}

/// Keeps the last selected cell as the start of a range. Each owner of a grid calls this for its
/// events.
pub fn track_selection(grid: &Entity<TableState<GridDelegate>>, event: &TableEvent, cx: &mut App) {
    grid.update(cx, |grid, cx| match event {
        TableEvent::SelectCell(row, column) => grid.delegate_mut().anchor = (*row, *column),
        // One row is not a range. A cell lets the arrow keys go to each column.
        TableEvent::SelectRow(row) if grid.selected_row_count(cx) == 1 => {
            let column = grid.delegate().anchor.1;
            grid.set_selected_cell(*row, column, cx);
        }
        _ => {}
    });
}

/// Selects all rows from the last selected cell to `row`.
pub fn select_to(
    grid: &mut TableState<GridDelegate>,
    row: usize,
    cx: &mut Context<TableState<GridDelegate>>,
) {
    let from = grid.delegate().anchor.0;
    if from <= row {
        grid.set_selected_rows(from..=row, cx);
    } else {
        grid.set_selected_rows((row..=from).rev(), cx);
    }
    grid.scroll_to_row(row, cx);
}

/// Moves the end of the range after Shift and an arrow key.
pub fn move_range(
    grid: &mut TableState<GridDelegate>,
    down: bool,
    cx: &mut Context<TableState<GridDelegate>>,
) {
    let (TableSelection::Cell(row, _) | TableSelection::Row(row)) = grid.selection() else {
        return;
    };
    let Some(last) = grid.delegate().row_total().checked_sub(1) else {
        return;
    };
    let row = if down {
        (row + 1).min(last)
    } else {
        row.saturating_sub(1)
    };
    select_to(grid, row, cx);
}

/// Copies the selected cell as text, or the selected rows. The rows contain the staged changes.
pub fn copy_rows(
    grid: &Entity<TableState<GridDelegate>>,
    format: CopyFormat,
    table: Option<(Dialect, &TableRef)>,
    cx: &mut App,
) -> rowbook_core::Result<()> {
    if let Some(text) = copied_text(grid.read(cx), format, table, cx)? {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    Ok(())
}

fn copied_text(
    grid: &TableState<GridDelegate>,
    format: CopyFormat,
    table: Option<(Dialect, &TableRef)>,
    cx: &App,
) -> rowbook_core::Result<Option<String>> {
    let delegate = grid.delegate();
    if let (CopyFormat::Text, TableSelection::Cell(row, column)) = (format, grid.selection()) {
        return Ok(Some(delegate.text(row, column).unwrap_or_default()));
    }
    let columns = delegate.names();
    let rows: Vec<Vec<Value>> = selected_rows(grid, cx)
        .into_iter()
        .map(|row| {
            let cells = 0..columns.len();
            cells
                .map(|column| delegate.current_value(row, column).unwrap_or(Value::Null))
                .collect()
        })
        .collect();
    if rows.is_empty() {
        return Ok(None);
    }
    let write = |format| rows_to_text(format, &columns, &delegate.numeric, &rows);
    Ok(Some(match (format, table) {
        (CopyFormat::Csv, _) => write(Format::Csv),
        (CopyFormat::Json, _) => write(Format::Json),
        (CopyFormat::Inserts, Some((dialect, table))) => {
            rows_to_inserts(dialect, table, &columns, &rows)?
        }
        _ => write(Format::Text),
    }))
}

fn cell_menu(
    menu: PopupMenu,
    table: &Entity<TableState<GridDelegate>>,
    row: usize,
    column: usize,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    // A click in a range keeps the range.
    let rows = selected_rows(table.read(cx), cx);
    let is_range = rows.len() > 1 && rows.contains(&row);
    let rows = if is_range {
        rows
    } else {
        table.update(cx, |table, cx| table.set_selected_cell(row, column, cx));
        vec![row]
    };
    let grid = table.read(cx).delegate();
    let is_table = !grid.info.is_empty();
    let value = grid.value(row, column).cloned();
    let (editable, can_edit) = (grid.editable, grid.can_edit(row, column));
    let has_link = grid.links.get(column).copied().unwrap_or(false)
        && grid
            .current_value(row, column)
            .is_some_and(|v| v != Value::Null);
    let all_deleted = rows.iter().all(|row| grid.changes.is_deleted(*row));
    let delete = match (all_deleted, rows.len()) {
        (true, 1) => "Keep row".to_string(),
        (true, count) => format!("Keep {count} rows"),
        (false, 1) => "Delete row".to_string(),
        (false, count) => format!("Delete {count} rows"),
    };
    let item = |label: SharedString, event: GridEvent| {
        let table = table.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            table.update(cx, |_, cx| cx.emit(event.clone()));
        })
    };

    let menu = menu
        .item(item("Copy".into(), GridEvent::Copy(CopyFormat::Text)))
        .item(item("Copy as CSV".into(), GridEvent::Copy(CopyFormat::Csv)))
        .item(item(
            "Copy as JSON".into(),
            GridEvent::Copy(CopyFormat::Json),
        ))
        .when(is_table, |menu| {
            menu.item(item(
                "Copy as INSERT".into(),
                GridEvent::Copy(CopyFormat::Inserts),
            ))
        });
    let menu = match value {
        Some(value) if is_table && !is_range => menu
            .separator()
            .item(item("Show value".into(), GridEvent::ShowValue))
            .item(item(
                "Show only this value".into(),
                GridEvent::FilterBy(column, value),
            )),
        _ => menu,
    };
    let menu = menu.when(has_link && !is_range, |menu| {
        menu.item(item("Go to referenced row".into(), GridEvent::FollowKey))
    });
    if !editable {
        return menu;
    }
    menu.separator()
        .when(can_edit && !is_range, |menu| {
            menu.item(item("Edit".into(), GridEvent::Edit(row, column)))
                .item(item(
                    "Set to NULL".into(),
                    GridEvent::Set(row, column, NewValue::Null),
                ))
                .item(item(
                    "Set to default".into(),
                    GridEvent::Set(row, column, NewValue::Default),
                ))
                .separator()
        })
        .item(item(delete.into(), GridEvent::ToggleDelete(rows)))
}

#[cfg(test)]
mod tests {
    use super::{MAX_CELL_CHARS, one_line};

    #[test]
    fn long_and_multiline_text_becomes_one_short_line() {
        assert_eq!(one_line("a\nb\tc"), "a b c");
        let long = one_line(&"ñ".repeat(1000));
        assert_eq!(long.chars().count(), MAX_CELL_CHARS + 1);
        assert!(long.ends_with('…'));
    }
}
