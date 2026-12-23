//! The table of values. The table tab and the query tab use it.

use std::sync::{Arc, LazyLock};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex,
    input::{Input, InputState},
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    table::{Column, ColumnSort, TableDelegate, TableState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tablero_core::{ChangeSet, ColumnInfo, NewValue, Sort, Value};

/// A longer text does not fit in a cell, and it makes the layout slow.
const MAX_CELL_CHARS: usize = 300;

#[derive(Debug, Clone, PartialEq)]
pub enum GridEvent {
    Sort(Option<Sort>),
    Set(usize, usize, NewValue),
    Edit(usize, usize),
    ToggleDelete(usize),
    FilterBy(usize, Option<String>),
    LoadMore,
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

    pub fn can_edit(&self, row: usize, column: usize) -> bool {
        let blob = matches!(
            self.rows.get(row).and_then(|row| row.get(column)),
            Some(Value::Blob(_))
        );
        self.editable && !blob && !self.changes.is_deleted(row)
    }

    fn shown(&self, row: usize, column: usize) -> Shown {
        match self.changes.get(row, column, self.rows.len()) {
            Some(NewValue::Null) => return Shown::Mark("NULL"),
            Some(NewValue::Default) => return Shown::Mark("DEFAULT"),
            None if self.is_inserted(row) => return Shown::Mark("DEFAULT"),
            _ => {}
        }
        match self.text(row, column) {
            None => Shown::Mark("NULL"),
            Some(text) if text.is_empty() => Shown::Mark("EMPTY"),
            Some(text) => Shown::Text(one_line(&text).into()),
        }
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
        let is_key = self.info.get(column).is_some_and(|info| info.primary_key);
        let sortable = !self.info.is_empty();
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
                .child(Input::new(&editor.input).xsmall().appearance(false).px_2())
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
                    .when(is_mark, |this| {
                        this.text_color(theme.muted_foreground.opacity(0.6))
                    })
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
            .child("No rows")
    }
}

fn cell_menu(
    menu: PopupMenu,
    table: &Entity<TableState<GridDelegate>>,
    row: usize,
    column: usize,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    table.update(cx, |table, cx| table.set_selected_cell(row, column, cx));
    let grid = table.read(cx).delegate();
    let text = grid.text(row, column);
    let has_filter = !grid.info.is_empty() && !grid.is_inserted(row);
    let (editable, can_edit) = (grid.editable, grid.can_edit(row, column));
    let delete = if grid.changes.is_deleted(row) {
        "Keep row"
    } else {
        "Delete row"
    };
    let item = |label: &'static str, event: GridEvent| {
        let table = table.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            table.update(cx, |_, cx| cx.emit(event.clone()));
        })
    };

    let copied = text.clone().unwrap_or_default();
    let copy = PopupMenuItem::new("Copy").on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
    });
    let menu = menu.item(copy).when(has_filter, |menu| {
        menu.item(item(
            "Show only this value",
            GridEvent::FilterBy(column, text),
        ))
    });
    if !editable {
        return menu;
    }
    menu.separator()
        .when(can_edit, |menu| {
            menu.item(item("Edit", GridEvent::Edit(row, column)))
                .item(item(
                    "Set to NULL",
                    GridEvent::Set(row, column, NewValue::Null),
                ))
                .item(item(
                    "Set to default",
                    GridEvent::Set(row, column, NewValue::Default),
                ))
                .separator()
        })
        .item(item(delete, GridEvent::ToggleDelete(row)))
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
