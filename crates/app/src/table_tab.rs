//! One open table: its rows, its filters, and its staged changes.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, FocusableExt as _, Icon, Selectable as _, Sizable as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    table::{DataTable, TableEvent, TableSelection, TableState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tablero_core::{
    ChangeSet, ColumnInfo, DbObject, Filter, FilterOp, NewValue, ObjectKind, ResultSet, SafeMode,
    Sort, TableQuery,
};

use crate::{
    actions::*,
    catalog::SharedCatalog,
    dialogs,
    grid::{CellEditor, GridDelegate, GridEvent},
    runtime,
    ui::content_bar,
    welcome::Session,
};

/// The number of rows that one scroll to the end adds.
const PAGE: usize = 300;
/// A reload of more rows is slow.
const MAX_RELOAD: usize = 3000;

struct FilterRow {
    /// `None` is a condition in SQL.
    column: Option<String>,
    op: FilterOp,
    value: Entity<InputState>,
    _events: Subscription,
}

pub struct TableTab {
    session: Session,
    catalog: SharedCatalog,
    pub object: DbObject,
    query: TableQuery,
    grid: Entity<TableState<GridDelegate>>,
    filters: Vec<FilterRow>,
    show_filters: bool,
    total: Option<u64>,
    counting: bool,
    loading: bool,
    saving: bool,
    error: Option<SharedString>,
    load: Option<Task<()>>,
    more: Option<Task<()>>,
    count: Option<Task<()>>,
    editor_events: Option<Subscription>,
    _events: Vec<Subscription>,
}

impl TableTab {
    pub fn new(
        session: Session,
        catalog: SharedCatalog,
        object: DbObject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let grid = cx.new(|cx| {
            TableState::new(GridDelegate::default(), window, cx)
                .cell_selectable(true)
                .row_header(false)
                .col_selectable(false)
                .loop_selection(false)
        });
        let events = vec![
            cx.subscribe_in(
                &grid,
                window,
                |this, _, event: &TableEvent, window, cx| match event {
                    TableEvent::DoubleClickedCell(row, column) => {
                        this.edit(*row, *column, window, cx);
                    }
                    TableEvent::ColumnWidthsChanged(widths) => {
                        let grid = this.grid.clone();
                        grid.update(cx, |grid, _| grid.delegate_mut().set_widths(widths));
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(&grid, window, |this, _, event: &GridEvent, window, cx| {
                this.on_grid_event(event.clone(), window, cx);
            }),
        ];
        let mut tab = Self {
            query: TableQuery::new(object.table.clone()),
            session,
            catalog,
            object,
            grid,
            filters: Vec::new(),
            show_filters: false,
            total: None,
            counting: false,
            loading: false,
            saving: false,
            error: None,
            load: None,
            more: None,
            count: None,
            editor_events: None,
            _events: events,
        };
        tab.reload(window, cx);
        tab
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.grid.focus_handle(cx).focus(window, cx);
    }

    pub fn change_count(&self, cx: &App) -> usize {
        self.grid.read(cx).delegate().changes.len()
    }

    #[cfg(test)]
    pub fn grid(&self) -> Entity<TableState<GridDelegate>> {
        self.grid.clone()
    }

    fn read_only_reason(&self, columns: &[ColumnInfo]) -> Option<&'static str> {
        if self.session.config.safe_mode == SafeMode::ReadOnly {
            Some("Read-only connection")
        } else if self.object.kind == ObjectKind::View {
            Some("Views are read-only")
        } else if !columns.is_empty() && !columns.iter().any(|column| column.primary_key) {
            Some("Read-only: no primary key")
        } else {
            None
        }
    }

    /// Shows the new data of the server when the user comes back to the table.
    pub fn revisit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.change_count(cx) == 0 && self.is_idle() {
            self.reload(window, cx);
        }
    }

    pub fn is_idle(&self) -> bool {
        !self.loading && !self.saving
    }

    fn fetch(
        &self,
        offset: usize,
        limit: usize,
    ) -> impl Future<Output = tablero_core::Result<(Vec<ColumnInfo>, ResultSet)>> + use<> {
        let driver = self.session.browse.clone();
        let query = TableQuery {
            offset,
            // One more row shows if there are more.
            limit: limit + 1,
            ..self.query.clone()
        };
        runtime::run(async move {
            let columns = driver.columns(&query.table).await?;
            let sql = query.select(driver.dialect(), &columns)?;
            let result = driver.query(&sql, query.limit).await?;
            Ok((columns, result))
        })
    }

    /// Reads the rows again from the first one. The grid keeps its position.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        self.more = None;
        cx.notify();
        let shown = self.grid.read(cx).delegate().rows.len();
        let limit = shown.clamp(PAGE, MAX_RELOAD);
        let work = self.fetch(0, limit);
        // A new load replaces the old one, so an old answer cannot replace a new one.
        self.load = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update(cx, |this, cx| {
                this.loading = false;
                if std::mem::take(&mut this.saving) {
                    // The database has these changes now. If the reload failed, a second save must
                    // not send them again.
                    this.clear_changes(cx);
                }
                match result {
                    Ok((columns, result)) => this.show(columns, result, limit, cx),
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        }));
    }

    fn show(
        &mut self,
        columns: Vec<ColumnInfo>,
        mut result: ResultSet,
        limit: usize,
        cx: &mut Context<Self>,
    ) {
        let has_more = result.rows.len() > limit;
        if has_more {
            result.rows.pop();
        } else {
            self.total = Some(result.rows.len() as u64);
        }
        let editable = self.read_only_reason(&columns).is_none();
        let mut catalog = self.catalog.borrow_mut();
        catalog
            .columns
            .insert(self.object.table.clone(), columns.clone());
        let sort = self.query.sort.clone();
        self.editor_events = None;
        self.grid.update(cx, |grid, cx| {
            let delegate = grid.delegate_mut();
            delegate.info = columns;
            delegate.editable = editable;
            delegate.has_more = has_more;
            delegate.set_data(&result.columns, result.rows, sort.as_ref());
            grid.refresh(cx);
        });
    }

    /// Adds the next rows when the user scrolls to the end.
    fn load_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.more.is_some() || !self.is_idle() {
            return;
        }
        let work = self.fetch(self.grid.read(cx).delegate().rows.len(), PAGE);
        self.more = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update(cx, |this, cx| {
                this.more = None;
                match result {
                    Ok((columns, result)) => this.append(&columns, result, cx),
                    Err(error) => {
                        this.error = Some(error.to_string().into());
                        // Without this, the grid asks again immediately.
                        this.grid
                            .update(cx, |grid, _| grid.delegate_mut().has_more = false);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn append(&mut self, columns: &[ColumnInfo], mut result: ResultSet, cx: &mut Context<Self>) {
        let has_more = result.rows.len() > PAGE;
        result.rows.truncate(PAGE);
        let grid = self.grid.clone();
        grid.update(cx, |grid, cx| {
            let delegate = grid.delegate_mut();
            if columns != delegate.info {
                // Another program changed the table, so these rows do not fit.
                delegate.has_more = false;
                self.error = Some("The columns of the table changed. Refresh the table.".into());
                return;
            }
            // The new rows of the user come after the rows of the table. The grid asks again later.
            if delegate.changes.inserted_rows() > 0 {
                return;
            }
            delegate.rows.append(&mut result.rows);
            delegate.has_more = has_more;
            if !has_more {
                self.total = Some(delegate.rows.len() as u64);
            }
            cx.notify();
        });
    }

    fn clear_changes(&mut self, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| {
            grid.delegate_mut().changes = ChangeSet::default();
            cx.notify();
        });
    }

    fn scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| grid.scroll_to_row(0, cx));
    }

    /// Runs `then`, but asks first if there are changes that `then` removes.
    fn guard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.finish_edit(true, window, cx);
        let count = self.change_count(cx);
        if count == 0 {
            return then(self, window, cx);
        }
        let this = cx.entity();
        dialogs::confirm_discard(count, window, cx, move |window, cx| {
            this.update(cx, |this, cx| {
                this.clear_changes(cx);
                then(this, window, cx);
            });
        });
    }

    fn on_grid_event(&mut self, event: GridEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            GridEvent::Sort(sort) => self.sort(sort, window, cx),
            GridEvent::Edit(row, column) => self.edit(row, column, window, cx),
            GridEvent::Set(row, column, value) => self.set(row, column, value, cx),
            GridEvent::ToggleDelete(row) => self.toggle_delete(row, cx),
            GridEvent::LoadMore => self.load_more(window, cx),
            GridEvent::FilterBy(column, value) => {
                let Some(name) = self.column_name(column, cx) else {
                    return;
                };
                let (op, value) = match value {
                    Some(value) => (FilterOp::Equal, value),
                    None => (FilterOp::IsNull, String::new()),
                };
                self.guard(window, cx, move |this, window, cx| {
                    this.add_filter(Some(name), op, value, window, cx);
                    this.apply_filters(window, cx);
                });
            }
        }
    }

    fn sort(&mut self, sort: Option<Sort>, window: &mut Window, cx: &mut Context<Self>) {
        if self.change_count(cx) > 0 {
            // The header already shows the new order. The old columns restore it if the user
            // keeps the changes.
            self.grid.update(cx, |grid, cx| grid.refresh(cx));
        }
        self.guard(window, cx, move |this, window, cx| {
            this.query.sort = sort;
            this.scroll_to_top(cx);
            this.reload(window, cx);
        });
    }

    fn column_name(&self, column: usize, cx: &App) -> Option<String> {
        let grid = self.grid.read(cx);
        Some(grid.delegate().info.get(column)?.name.clone())
    }

    // Editing

    fn edit(&mut self, row: usize, column: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(true, window, cx);
        let delegate = self.grid.read(cx).delegate();
        if !self.is_idle() || !delegate.can_edit(row, column) {
            return;
        }
        let text = delegate.text(row, column).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.editor_events = Some(
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    this.finish_edit(true, window, cx);
                }
                _ => {}
            }),
        );
        self.grid.update(cx, |grid, cx| {
            grid.delegate_mut().editor = Some(CellEditor { row, column, input });
            cx.notify();
        });
    }

    fn finish_edit(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_events = None;
        self.grid.update(cx, |grid, cx| {
            let delegate = grid.delegate_mut();
            let Some(editor) = delegate.editor.take() else {
                return;
            };
            let text = editor.input.read(cx).value().to_string();
            // An edit that changes no text must not replace NULL with an empty text.
            let before = delegate.text(editor.row, editor.column).unwrap_or_default();
            if keep && text != before {
                let GridDelegate { changes, rows, .. } = delegate;
                changes.set(editor.row, editor.column, NewValue::Text(text), rows);
            }
            // Without this, the keys have no destination after the text field goes away.
            if editor.input.focus_handle(cx).is_focused(window) {
                grid.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    fn change_grid(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut GridDelegate)) {
        // A reload replaces the rows, so a change during a reload has no safe place.
        if !self.is_idle() {
            return;
        }
        self.grid.update(cx, |grid, cx| {
            change(grid.delegate_mut());
            cx.notify();
        });
        cx.notify();
    }

    fn set(&mut self, row: usize, column: usize, value: NewValue, cx: &mut Context<Self>) {
        self.change_grid(cx, |grid| grid.changes.set(row, column, value, &grid.rows));
    }

    fn toggle_delete(&mut self, row: usize, cx: &mut Context<Self>) {
        self.change_grid(cx, |grid| {
            if grid.editable {
                grid.changes.toggle_delete(row, grid.rows.len());
            }
        });
    }

    fn add_row(&mut self, _: &AddRow, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_idle() || !self.grid.read(cx).delegate().editable {
            return;
        }
        self.finish_edit(true, window, cx);
        self.change_grid(cx, |grid| grid.changes.insert_row());
        let row = self.grid.read(cx).delegate().row_total() - 1;
        // The primary key usually has a default value, so start at the first other column.
        let info = &self.grid.read(cx).delegate().info;
        let column = info.iter().position(|column| !column.primary_key);
        let column = column.unwrap_or(0);
        self.grid.update(cx, |grid, cx| {
            grid.scroll_to_row(row, cx);
            grid.set_selected_cell(row, column, cx);
        });
        self.edit(row, column, window, cx);
    }

    fn selected_cell(&self, cx: &App) -> Option<(usize, usize)> {
        match self.grid.read(cx).selection() {
            TableSelection::Cell(row, column) => Some((row, column)),
            TableSelection::Row(row) => Some((row, 0)),
            _ => None,
        }
    }

    fn edit_selected(&mut self, _: &EditCell, window: &mut Window, cx: &mut Context<Self>) {
        // The text field also sends its Enter key to this action.
        if self.grid.read(cx).delegate().editor.is_some() {
            return self.finish_edit(true, window, cx);
        }
        if let Some((row, column)) = self.selected_cell(cx) {
            self.edit(row, column, window, cx);
        }
    }

    fn delete_selected(&mut self, _: &DeleteRow, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((row, _)) = self.selected_cell(cx) {
            self.toggle_delete(row, cx);
        }
    }

    fn copy_selected(&mut self, _: &CopyCell, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((row, column)) = self.selected_cell(cx) {
            let text = self.grid.read(cx).delegate().text(row, column);
            cx.write_to_clipboard(ClipboardItem::new_string(text.unwrap_or_default()));
        }
    }

    fn cancel_edit(&mut self, _: &CancelEdit, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(false, window, cx);
    }

    fn undo(&mut self, _: &UndoChange, _: &mut Window, cx: &mut Context<Self>) {
        self.change_grid(cx, |grid| _ = grid.changes.undo());
    }

    fn redo(&mut self, _: &RedoChange, _: &mut Window, cx: &mut Context<Self>) {
        self.change_grid(cx, |grid| _ = grid.changes.redo());
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(false, window, cx);
        // Undo restores the changes, so this command needs no confirmation.
        self.change_grid(cx, |grid| while grid.changes.undo() {});
        self.focus(window, cx);
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(true, window, cx);
        let grid = self.grid.read(cx).delegate();
        if !self.is_idle() || grid.changes.is_empty() {
            return;
        }
        let count = grid.changes.len();
        let dialect = self.session.browse.dialect();
        let table = &self.object.table;
        let statements = grid
            .changes
            .statements(dialect, table, &grid.info, &grid.rows);
        let statements = match statements {
            Ok(statements) => statements,
            Err(error) => return window.push_notification(error.to_string(), cx),
        };
        if self.session.config.safe_mode == SafeMode::Off {
            return self.commit(statements, window, cx);
        }
        let this = cx.entity();
        let sql = format!("{};", statements.join(";\n"));
        dialogs::confirm_sql(
            format!("Save {} to {}?", dialogs::changes(count), table.name),
            None,
            sql,
            "Save",
            window,
            cx,
            move |window, cx| {
                this.update(cx, |this, cx| this.commit(statements, window, cx));
            },
        );
    }

    fn commit(&mut self, statements: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.saving = true;
        cx.notify();
        let driver = self.session.browse.clone();
        let work = runtime::run(async move { driver.commit(&statements).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                match result {
                    // `saving` stays on until the new rows are in the grid.
                    Ok(()) => {
                        this.total = None;
                        this.reload(window, cx);
                    }
                    // The changes stay in the grid, so the user can correct them.
                    Err(error) => {
                        this.saving = false;
                        this.error = Some(format!("Nothing was saved. {error}").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // Filters and pages

    fn add_filter(
        &mut self,
        column: Option<String>,
        op: FilterOp,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Value")
                .default_value(value)
        });
        let events = cx.subscribe_in(&value, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.guard(window, cx, Self::apply_filters);
            }
        });
        self.show_filters = true;
        self.filters.push(FilterRow {
            column,
            op,
            value,
            _events: events,
        });
        cx.notify();
    }

    fn toggle_filters(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.show_filters = !self.show_filters;
        if !self.show_filters {
            self.focus(window, cx);
            return cx.notify();
        }
        if self.filters.is_empty() {
            // Most searches are for a text, so start at the first column that is not the key.
            let info = &self.grid.read(cx).delegate().info;
            let column = info.iter().find(|column| !column.primary_key);
            let column = column.or(info.first()).map(|column| column.name.clone());
            self.add_filter(column, FilterOp::Contains, String::new(), window, cx);
        }
        if let Some(filter) = self.filters.last() {
            filter.value.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn apply_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.filters.iter().filter_map(|row| {
            let value = row.value.read(cx).value().to_string();
            match &row.column {
                // An empty row has no effect, so the user does not have to remove it.
                _ if value.is_empty() && row.op.needs_value() => None,
                Some(column) => Some(Filter::Column {
                    column: column.clone(),
                    op: row.op,
                    value,
                }),
                None => Some(Filter::Raw(value)),
            }
        });
        self.query.filters = filters.collect();
        self.total = None;
        self.scroll_to_top(cx);
        self.reload(window, cx);
    }

    fn remove_filter(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.guard(window, cx, move |this, window, cx| {
            if index < this.filters.len() {
                this.filters.remove(index);
            }
            this.show_filters = !this.filters.is_empty();
            this.apply_filters(window, cx);
        });
    }

    fn refresh(&mut self, _: &Refresh, window: &mut Window, cx: &mut Context<Self>) {
        self.guard(window, cx, |this, window, cx| {
            this.total = None;
            this.reload(window, cx);
        });
    }

    fn count_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let driver = self.session.browse.clone();
        let sql = match self.query.count(driver.dialect()) {
            Ok(sql) => sql,
            Err(error) => return window.push_notification(error.to_string(), cx),
        };
        self.counting = true;
        cx.notify();
        let work = runtime::run(async move { driver.query(&sql, 1).await });
        self.count = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.counting = false;
                match result {
                    Ok(result) => {
                        let value = result.rows.first().and_then(|row| row.first()?.display());
                        this.total = value.and_then(|text| text.parse().ok());
                    }
                    Err(error) => window.push_notification(error.to_string(), cx),
                }
                cx.notify();
            });
        }));
    }

    // Views

    fn render_filter(&self, index: usize, row: &FilterRow, cx: &Context<Self>) -> Div {
        let this = cx.entity();
        let columns: Vec<String> = {
            let info = &self.grid.read(cx).delegate().info;
            info.iter().map(|column| column.name.clone()).collect()
        };
        let current = row.column.clone();
        let label = current.clone().unwrap_or("SQL condition".into());
        let column = Button::new(("filter-column", index))
            .outline()
            .small()
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu({
                let this = this.clone();
                move |menu, _, _| {
                    let choices = columns.iter().cloned().map(Some).chain([None]);
                    choices.fold(menu.scrollable(true).max_h(px(360.)), |menu, choice| {
                        let this = this.clone();
                        let label = choice.clone().unwrap_or("SQL condition".into());
                        let item = PopupMenuItem::new(label)
                            .checked(choice == current)
                            .on_click(move |_, _, cx| {
                                this.update(cx, |this, cx| {
                                    this.filters[index].column = choice.clone();
                                    if choice.is_none() {
                                        this.filters[index].op = FilterOp::Equal;
                                    }
                                    cx.notify();
                                });
                            });
                        menu.item(item)
                    })
                }
            });
        let current = row.op;
        let op = Button::new(("filter-op", index))
            .outline()
            .small()
            .label(current.label())
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                FilterOp::ALL.iter().fold(menu, |menu, &op| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(op.label())
                        .checked(op == current)
                        .on_click(move |_, _, cx| {
                            this.update(cx, |this, cx| {
                                this.filters[index].op = op;
                                cx.notify();
                            });
                        });
                    menu.item(item)
                })
            });
        let remove = Button::new(("filter-remove", index))
            .ghost()
            .small()
            .icon(IconName::X)
            .accessibility_label("Remove filter")
            .on_click(cx.listener(move |this, _, window, cx| {
                this.remove_filter(index, window, cx);
            }));
        h_flex()
            .gap_2()
            .child(column)
            .when(row.column.is_some(), |this| this.child(op))
            .child(
                div()
                    .flex_1()
                    .when(row.op.needs_value() || row.column.is_none(), |this| {
                        this.child(Input::new(&row.value).small())
                    }),
            )
            .child(remove)
    }

    fn render_filters(&self, cx: &Context<Self>) -> Div {
        let rows: Vec<_> = self
            .filters
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_filter(index, row, cx))
            .collect();
        let add = Button::new("filter-add")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .label("Add filter")
            .on_click(cx.listener(|this, _, window, cx| {
                let column = this.filters.last().and_then(|row| row.column.clone());
                this.add_filter(column, FilterOp::Contains, String::new(), window, cx);
                if let Some(filter) = this.filters.last() {
                    filter.value.update(cx, |input, cx| input.focus(window, cx));
                }
            }));
        let apply = Button::new("filter-apply")
            .outline()
            .small()
            .label("Apply")
            .on_click(cx.listener(|this, _, window, cx| {
                this.guard(window, cx, Self::apply_filters);
            }));
        v_flex()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(rows)
            .child(h_flex().justify_between().child(add).child(apply))
    }

    /// These buttons are visible only if there is something to save.
    fn render_changes(&self, count: usize, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let discard = Button::new("discard")
            .ghost()
            .small()
            .label("Discard")
            .disabled(self.saving)
            .on_click(cx.listener(|this, _, window, cx| this.discard(window, cx)));
        let save = Button::new("save-changes")
            .primary()
            .small()
            .label("Save…")
            .tooltip_with_action("Review and save", &Save, Some("TableTab"))
            .loading(self.saving)
            .on_click(cx.listener(|this, _, window, cx| this.save(&Save, window, cx)));
        h_flex()
            .gap_1()
            .child(div().size_2().rounded_full().bg(theme.warning))
            .child(
                div()
                    .px_1()
                    .text_sm()
                    .whitespace_nowrap()
                    .child(dialogs::changes(count)),
            )
            .child(discard)
            .child(save)
            .child(div().w_px().h_4().mx_2().bg(theme.border))
    }

    fn render_error(&self, error: SharedString, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        h_flex()
            .gap_2()
            .items_start()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.danger.opacity(0.08))
            .text_sm()
            .child(
                Icon::new(IconName::TriangleAlert)
                    .size_4()
                    .mt_0p5()
                    .flex_shrink_0()
                    .text_color(theme.danger),
            )
            .child(div().flex_1().min_w_0().child(error))
            .child(
                Button::new("close-error")
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .accessibility_label("Close")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    })),
            )
    }

    fn render_count(&self, cx: &Context<Self>) -> AnyElement {
        let grid = self.grid.read(cx).delegate();
        let shown = grid.rows.len() as u64;
        match self.total {
            _ if grid.info.is_empty() => div().into_any_element(),
            Some(total) => div().px_1().child(dialogs::rows(total)).into_any_element(),
            // A count of a large table is slow, so it starts only if the user asks for it.
            None => Button::new("count")
                .ghost()
                .small()
                .px_1()
                .text_color(cx.theme().muted_foreground)
                .label(format!("{}+ rows", dialogs::thousands(shown)))
                .tooltip("Count all rows")
                .loading(self.counting)
                .on_click(cx.listener(|this, _, window, cx| this.count_rows(window, cx)))
                .into_any_element(),
        }
    }

    fn render_bar(&self, changes: usize, cx: &Context<Self>) -> Stateful<Div> {
        let grid = self.grid.read(cx).delegate();
        let read_only = self.read_only_reason(&grid.info);
        let add = Button::new("add-row")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .accessibility_label("Add a row")
            .tooltip_with_action("Add a row", &AddRow, Some("TableTab"))
            .on_click(cx.listener(|this, _, window, cx| this.add_row(&AddRow, window, cx)));
        let filter = Button::new("filter")
            .ghost()
            .small()
            .icon(IconName::ListFilter)
            .accessibility_label("Filter rows")
            .when(!self.query.filters.is_empty(), |this| {
                this.label(self.query.filters.len().to_string())
            })
            .selected(self.show_filters)
            .tooltip_with_action("Filter rows", &Find, Some("TableTab"))
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_filters(&Find, window, cx);
            }));
        let refresh = Button::new("refresh")
            .ghost()
            .small()
            .icon(IconName::RotateCw)
            .loading(self.loading)
            .accessibility_label("Refresh")
            .tooltip_with_action("Refresh", &Refresh, Some("TableTab"))
            .on_click(cx.listener(|this, _, window, cx| this.refresh(&Refresh, window, cx)));
        let details = h_flex()
            .gap_2()
            .child(self.render_count(cx))
            .children(read_only.map(|reason| {
                h_flex()
                    .gap_1()
                    .child(Icon::new(IconName::Lock).size_3())
                    .child(reason)
            }));
        let actions = h_flex()
            .gap_1()
            .when(changes > 0, |this| {
                this.child(self.render_changes(changes, cx))
            })
            .when(read_only.is_none(), |this| this.child(add))
            .child(filter)
            .child(refresh);
        content_bar(self.object.table.name.clone(), details, actions, cx)
    }
}

impl Render for TableTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.change_count(cx);
        v_flex()
            .key_context("TableTab")
            .size_full()
            .on_action(cx.listener(Self::add_row))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(Self::toggle_filters))
            .on_action(cx.listener(Self::cancel_edit))
            .child(self.render_bar(count, cx))
            .children(self.error.clone().map(|error| self.render_error(error, cx)))
            .when(self.show_filters, |this| {
                this.child(self.render_filters(cx))
            })
            .child(
                div()
                    .key_context("Grid")
                    .flex_1()
                    .min_h_0()
                    .on_action(cx.listener(Self::edit_selected))
                    .on_action(cx.listener(Self::delete_selected))
                    .on_action(cx.listener(Self::copy_selected))
                    .on_action(cx.listener(Self::undo))
                    .on_action(cx.listener(Self::redo))
                    .child(
                        DataTable::new(&self.grid)
                            .xsmall()
                            .bordered(false)
                            // The selected cell already shows the focus.
                            .focus_ring(false)
                            .accessibility_label(self.object.table.name.clone()),
                    ),
            )
    }
}
