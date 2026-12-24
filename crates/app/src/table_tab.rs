//! One open table: its rows, its filters, and its staged changes.

mod filters;
mod structure;
mod value_panel;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, FocusableExt as _, Icon, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{self, Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    spinner::Spinner,
    table::{DataTable, TableEvent, TableSelection, TableState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowbook_core::{
    ChangeSet, ColumnInfo, Conflict, Connection, DbObject, Error, Filter, FilterOp, ForeignKey,
    NewValue, ObjectKind, ResultSet, RowCheck, SafeMode, Sort, TableQuery, TableRef, Value,
    export::FileFormat,
};

use filters::{FilterRow, Target};
use structure::Structure;
use value_panel::ValuePanel;

use crate::{
    actions::*,
    catalog::SharedCatalog,
    dialogs::{self, Review, Unsaved},
    grid::{
        CellEditor, CopyFormat, GridDelegate, GridEvent, copy_rows, move_range, new_grid,
        select_to, selected_rows, track_selection,
    },
    runtime,
    ui::{bar_title, content_bar, short_text},
    welcome::Session,
    workspace::{Export, Source, StartExport},
};

/// The number of rows that one scroll to the end adds.
const PAGE: usize = 300;
pub const SAVING: &str = "The save is not complete. Try again in a moment.";
/// A longer text opens in the panel.
const MAX_INLINE: usize = 200;
/// A reload of more rows is slow.
const MAX_RELOAD: usize = 3000;

/// The answer of the server to one load.
struct Page {
    columns: Vec<ColumnInfo>,
    foreign_keys: Vec<ForeignKey>,
    result: ResultSet,
}

/// The user wants to see the row that a foreign key names.
pub struct OpenRow {
    pub table: TableRef,
    pub values: Vec<(String, Value)>,
}

impl EventEmitter<OpenRow> for TableTab {}

impl EventEmitter<StartExport> for TableTab {}

/// Tells if one read of rows waits, runs, or must not start.
#[derive(Default)]
struct Ticket {
    runs: AtomicBool,
    stopped: AtomicBool,
}

struct Started<'a>(&'a Ticket);

impl Ticket {
    /// `None` if the read must not start.
    fn start(&self) -> Option<Started<'_>> {
        self.runs.store(true, Ordering::SeqCst);
        let started = Started(self);
        (!self.stopped.load(Ordering::SeqCst)).then_some(started)
    }

    /// `true` if the read runs now, so the server must stop it.
    fn stop(&self) -> bool {
        self.stopped.store(true, Ordering::SeqCst);
        self.runs.load(Ordering::SeqCst)
    }
}

impl Drop for Started<'_> {
    fn drop(&mut self) {
        self.0.runs.store(false, Ordering::SeqCst);
    }
}

pub struct TableTab {
    session: Session,
    catalog: SharedCatalog,
    pub object: DbObject,
    query: TableQuery,
    grid: Entity<TableState<GridDelegate>>,
    filters: Vec<FilterRow>,
    show_filters: bool,
    /// A foreign key made the filters, not the user.
    from_link: bool,
    show_panel: bool,
    panel: Option<ValuePanel>,
    /// The view of the structure. It takes the place of the rows.
    structure: Option<Structure>,
    structure_load: Option<Task<()>>,
    structure_focus: FocusHandle,
    foreign_keys: Option<Vec<ForeignKey>>,
    total: Option<u64>,
    counting: bool,
    loading: bool,
    saving: bool,
    error: Option<SharedString>,
    load: Option<Task<()>>,
    /// The state of the last read of rows.
    ticket: Arc<Ticket>,
    /// The number of the newest load. An older one must not show its rows.
    turn: usize,
    more: Option<Task<()>>,
    /// A count of a large table is slow, so it has its own session.
    count: Option<(Arc<Connection>, Task<()>)>,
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
        let grid = new_grid(GridDelegate::default(), window, cx);
        let events = vec![
            cx.subscribe_in(
                &grid,
                window,
                |this, grid, event: &TableEvent, window, cx| {
                    track_selection(grid, event, cx);
                    match event {
                        TableEvent::DoubleClickedCell(row, column) => {
                            this.edit(*row, *column, window, cx);
                        }
                        TableEvent::SelectCell(..)
                        | TableEvent::SelectRow(_)
                        | TableEvent::ClearSelection => {
                            this.keep_panel(window, cx);
                            this.update_panel(window, cx);
                        }
                        TableEvent::ColumnWidthsChanged(widths) => {
                            grid.update(cx, |grid, _| grid.delegate_mut().set_widths(widths));
                        }
                        _ => {}
                    }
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
            from_link: false,
            show_panel: false,
            panel: None,
            structure: None,
            structure_load: None,
            structure_focus: cx.focus_handle(),
            foreign_keys: None,
            total: None,
            counting: false,
            loading: false,
            saving: false,
            error: None,
            load: None,
            ticket: Arc::default(),
            turn: 0,
            more: None,
            count: None,
            editor_events: None,
            _events: events,
        };
        tab.reload(window, cx);
        tab
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.structure {
            Some(_) => self.structure_focus.focus(window, cx),
            None => self.grid.focus_handle(cx).focus(window, cx),
        }
    }

    #[cfg(test)]
    pub fn shows_structure(&self) -> bool {
        matches!(self.structure, Some(Structure::Ready { .. }))
    }

    fn select_cell(&self, row: usize, column: usize, cx: &mut Context<Self>) {
        self.grid
            .update(cx, |grid, cx| grid.set_selected_cell(row, column, cx));
    }

    pub fn change_count(&self, cx: &App) -> usize {
        let grid = self.grid.read(cx).delegate();
        let is_typing = grid.editor.as_ref().is_some_and(|editor| {
            let before = grid.text(editor.row, editor.column).unwrap_or_default();
            *editor.input.read(cx).value() != before
        });
        let is_typing = is_typing || self.panel.as_ref().is_some_and(|p| p.is_changed(cx));
        grid.changes.len() + usize::from(is_typing)
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    #[cfg(test)]
    pub fn grid(&self) -> Entity<TableState<GridDelegate>> {
        self.grid.clone()
    }

    #[cfg(test)]
    pub fn panel_text(&self, cx: &App) -> Option<String> {
        let panel = self.panel.as_ref()?;
        Some(panel.input.read(cx).value().to_string())
    }

    fn read_only_reason(&self, columns: &[ColumnInfo]) -> Option<&'static str> {
        if self.session.config.safe_mode == SafeMode::ReadOnly {
            Some("Read-only connection")
        } else if self.object.kind == ObjectKind::View {
            Some("Views are read-only")
        } else if !columns.is_empty() && !columns.iter().any(ColumnInfo::is_key) {
            Some("Read-only: no primary key")
        } else {
            None
        }
    }

    /// Shows the new data of the server when the user comes back to the table.
    pub fn revisit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A reload removes the undo steps, and the user can still want them after a discard.
        let can_undo = self.grid.read(cx).delegate().changes.can_undo();
        if self.change_count(cx) == 0 && !can_undo && self.is_idle() {
            self.reload(window, cx);
        }
    }

    #[cfg(test)]
    pub fn error(&self) -> Option<SharedString> {
        self.error.clone()
    }

    pub fn is_idle(&self) -> bool {
        !self.loading && !self.saving
    }

    /// Reads the rows after `last`, or the first rows.
    fn fetch(
        &mut self,
        offset: usize,
        last: Option<Vec<Value>>,
        limit: usize,
    ) -> impl Future<Output = rowbook_core::Result<Page>> + use<> {
        let driver = self.session.browse.clone();
        let query = TableQuery {
            offset,
            after: last,
            // One more row shows if there are more.
            limit: limit + 1,
            ..self.query.clone()
        };
        let known_keys = self.foreign_keys.clone();
        let ticket = Arc::new(Ticket::default());
        self.ticket = ticket.clone();
        let turn = self.session.turn.clone();
        runtime::run(async move {
            let _turn = turn.lock().await;
            let _started = ticket.start().ok_or(Error::Stopped)?;
            let columns = driver.columns(&query.table).await?;
            let sql = query.select(driver.dialect(), &columns)?;
            let result = driver.query(&sql, query.limit).await?;
            // The rows are useful also if the server does not show its foreign keys.
            let foreign_keys = match known_keys {
                Some(keys) => keys,
                None => driver.foreign_keys(&query.table).await.unwrap_or_default(),
            };
            Ok(Page {
                columns,
                foreign_keys,
                result,
            })
        })
    }

    /// Reads the rows again from the first one. The grid keeps its position.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The server must stop the old reads before the new one starts. If not, the stop can hit
        // the new one, because both use the same session.
        let load = self.load.take().filter(|_| self.loading);
        let old: Vec<_> = load.into_iter().chain(self.more.take()).collect();
        let ticket = self.ticket.clone();
        self.turn += 1;
        let turn = self.turn;
        self.loading = true;
        self.error = None;
        cx.notify();
        let shown = self.grid.read(cx).delegate().rows.len();
        let limit = shown.clamp(PAGE, MAX_RELOAD);
        let session = self.session.browse.clone();
        self.load = Some(cx.spawn_in(window, async move |this, cx| {
            if !old.is_empty() && ticket.stop() {
                _ = runtime::run(async move { session.cancel().await }).await;
            }
            for old in old {
                old.await;
            }
            let work = this.update(cx, |this, _| {
                (this.turn == turn).then(|| this.fetch(0, None, limit))
            });
            let Ok(Some(work)) = work else {
                return;
            };
            let result = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                // A newer load replaces this one.
                if this.turn != turn {
                    return;
                }
                this.loading = false;
                let saved = std::mem::take(&mut this.saving);
                if saved {
                    // The database has these changes now. If the reload failed, a second save must
                    // not send them again.
                    this.clear_changes(cx);
                }
                match result {
                    Ok(page) => this.show(page, limit, window, cx),
                    Err(error) => {
                        let start = if saved {
                            "The changes are saved, but Rowbook cannot show the new rows. "
                        } else {
                            ""
                        };
                        this.error = Some(format!("{start}{error}").into());
                        // The next page of the new query does not fit after the old rows.
                        this.grid
                            .update(cx, |grid, _| grid.delegate_mut().has_more = false);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn show(&mut self, page: Page, limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Page {
            columns,
            foreign_keys,
            mut result,
        } = page;
        let links: Vec<_> = foreign_keys
            .iter()
            .flat_map(|k| k.columns.clone())
            .collect();
        self.foreign_keys = Some(foreign_keys);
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
            delegate.links = columns
                .iter()
                .map(|column| links.contains(&column.name))
                .collect();
            delegate.info = columns;
            delegate.editable = editable;
            delegate.has_more = has_more;
            delegate.set_data(&result.columns, result.rows, sort.as_ref());
            grid.refresh(cx);
        });
        drop(catalog);
        // The keyboard needs a cell to start from.
        let grid = self.grid.read(cx);
        if matches!(grid.selection(), TableSelection::None) && !grid.delegate().rows.is_empty() {
            self.select_cell(0, 0, cx);
        }
        self.update_panel(window, cx);
    }

    /// Adds the next rows when the user scrolls to the end.
    fn load_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.more.is_some() || !self.is_idle() {
            return;
        }
        let grid = self.grid.read(cx).delegate();
        let can_continue = self
            .query
            .can_continue(self.session.browse.dialect(), &grid.info);
        let last = grid.rows.last().filter(|_| can_continue).cloned();
        let shown = grid.rows.len();
        let work = self.fetch(shown, last, PAGE);
        let turn = self.turn;
        self.more = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update(cx, |this, cx| {
                // A new load replaces all rows.
                if this.turn != turn {
                    return;
                }
                this.more = None;
                match result {
                    Ok(page) => this.append(&page.columns, page.result, cx),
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
        if self.saving {
            return window.push_notification(SAVING, cx);
        }
        self.finish_edit(true, window, cx);
        let changes = self.change_count(cx);
        if changes == 0 {
            return then(self, window, cx);
        }
        let this = cx.entity();
        let unsaved = Unsaved {
            changes,
            ..Default::default()
        };
        dialogs::confirm_discard(unsaved, window, cx, move |window, cx| {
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
            GridEvent::ToggleDelete(rows) => self.toggle_delete(&rows, window, cx),
            GridEvent::SelectTo(row) => {
                self.grid.update(cx, |grid, cx| select_to(grid, row, cx));
            }
            GridEvent::Copy(format) => self.copy_as(format, window, cx),
            GridEvent::ShowValue => self.edit_in_panel(window, cx),
            GridEvent::FollowKey => self.follow_key(&FollowKey, window, cx),
            GridEvent::LoadMore => self.load_more(window, cx),
            GridEvent::FilterBy(column, value) => {
                let Some(name) = self.column_name(column, cx) else {
                    return;
                };
                let op = match value {
                    Value::Null => FilterOp::IsNull,
                    _ => FilterOp::Equal,
                };
                self.guard(window, cx, move |this, window, cx| {
                    this.add_filter(Target::Column(name), op, Some(value), window, cx);
                    this.apply_filters(window, cx);
                });
            }
        }
    }

    fn sort(&mut self, sort: Option<Sort>, window: &mut Window, cx: &mut Context<Self>) {
        if self.change_count(cx) > 0 || self.saving {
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

    /// Does the same work as a click on the header of the selected column.
    fn sort_column(&mut self, _: &SortColumn, window: &mut Window, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| {
            if let TableSelection::Cell(_, column) = grid.selection() {
                grid.delegate_mut().sort_next(column, window, cx);
            }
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
        // One line cannot show these values, and it would remove their line breaks.
        if text.contains(char::is_control) || text.chars().nth(MAX_INLINE).is_some() {
            self.grid
                .update(cx, |grid, cx| grid.set_selected_cell(row, column, cx));
            // The selection first updates the panel. Then the panel can take the cursor.
            return cx.defer_in(window, |this, window, cx| this.edit_in_panel(window, cx));
        }
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.editor_events = Some(
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    this.finish_edit(true, window, cx);
                    this.update_panel(window, cx);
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
        if keep {
            self.keep_panel(window, cx);
        }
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
        // An error of the last save is about the changes from before.
        self.error = None;
        self.grid.update(cx, |grid, cx| {
            change(grid.delegate_mut());
            cx.notify();
        });
        cx.notify();
    }

    fn set(&mut self, row: usize, column: usize, value: NewValue, cx: &mut Context<Self>) {
        self.change_grid(cx, |grid| grid.changes.set(row, column, value, &grid.rows));
    }

    fn toggle_delete(&mut self, rows: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(true, window, cx);
        self.change_grid(cx, |grid| {
            if grid.editable {
                grid.changes.toggle_delete(rows, grid.rows.len());
            }
        });
        // A new row that goes away moves the rows after it.
        self.update_panel(window, cx);
    }

    fn add_row(&mut self, _: &AddRow, window: &mut Window, cx: &mut Context<Self>) {
        self.show_rows(window, cx);
        if !self.is_idle() || !self.grid.read(cx).delegate().editable {
            return;
        }
        self.finish_edit(true, window, cx);
        self.change_grid(cx, |grid| grid.changes.insert_row());
        let row = self.grid.read(cx).delegate().row_total() - 1;
        // The primary key usually has a default value, so start at the first other column.
        let info = &self.grid.read(cx).delegate().info;
        let column = info.iter().position(|column| !column.is_key());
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
            self.finish_edit(true, window, cx);
            return self.update_panel(window, cx);
        }
        if let Some((row, column)) = self.selected_cell(cx) {
            self.edit(row, column, window, cx);
        }
    }

    /// Keeps the text and goes to the cell on the right or on the left.
    fn edit_beside(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, column)) = self.selected_cell(cx) else {
            return;
        };
        self.finish_edit(true, window, cx);
        let last = self.grid.read(cx).delegate().info.len().saturating_sub(1);
        let column = if next {
            (column + 1).min(last)
        } else {
            column.saturating_sub(1)
        };
        self.grid.update(cx, |grid, cx| {
            grid.set_selected_cell(row, column, cx);
            grid.scroll_to_col(column, cx);
        });
        self.focus(window, cx);
    }

    fn delete_selected(&mut self, _: &DeleteRow, window: &mut Window, cx: &mut Context<Self>) {
        let rows = selected_rows(self.grid.read(cx), cx);
        self.toggle_delete(&rows, window, cx);
    }

    fn set_selected(&mut self, value: NewValue, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(false, window, cx);
        if let TableSelection::Cell(row, column) = self.grid.read(cx).selection()
            && self.grid.read(cx).delegate().can_edit(row, column)
        {
            self.set(row, column, value, cx);
            self.update_panel(window, cx);
        }
    }

    fn set_null(&mut self, _: &SetNull, window: &mut Window, cx: &mut Context<Self>) {
        self.set_selected(NewValue::Null, window, cx);
    }

    fn set_default(&mut self, _: &SetDefault, window: &mut Window, cx: &mut Context<Self>) {
        self.set_selected(NewValue::Default, window, cx);
    }

    fn copy_as(&mut self, format: CopyFormat, window: &mut Window, cx: &mut Context<Self>) {
        let table = (self.session.config.dialect, &self.object.table);
        if let Err(error) = copy_rows(&self.grid, format, Some(table), cx) {
            window.push_notification(error.to_string(), cx);
        }
    }

    /// Exports all the rows that match the filters, in the order of the grid.
    fn export(&mut self, format: FileFormat, window: &mut Window, cx: &mut Context<Self>) {
        let has_changes = self.change_count(cx) > 0;
        let grid = self.grid.read(cx).delegate();
        if grid.info.is_empty() {
            return window.push_notification("Wait until the table shows its rows.", cx);
        }
        let mut columns = grid.info.clone();
        if matches!(format, FileFormat::Sql(..)) {
            // The database calculates these values, and it refuses them in an INSERT.
            columns.retain(|column| !column.generated);
        }
        let query = TableQuery {
            // The largest number that all databases accept.
            limit: i64::MAX as usize,
            ..self.query.clone()
        };
        // The export has its own session, so the user can continue to work with the table.
        let connection = self.session.separate();
        match query.select(connection.dialect(), &columns) {
            Ok(sql) => cx.emit(StartExport::new(Export {
                name: self.object.table.name.clone(),
                format,
                numeric: columns.iter().map(ColumnInfo::is_numeric).collect(),
                source: Source::Query(connection, sql),
                has_changes,
            })),
            Err(error) => window.push_notification(error.to_string(), cx),
        }
    }

    fn move_range(&mut self, down: bool, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| move_range(grid, down, cx));
    }

    /// The row in another table that the selected cell names.
    fn referenced_row(&self, cx: &App) -> Option<OpenRow> {
        let TableSelection::Cell(row, column) = self.grid.read(cx).selection() else {
            return None;
        };
        let grid = self.grid.read(cx).delegate();
        let name = &grid.info.get(column)?.name;
        let keys = self.foreign_keys.as_ref()?.iter();
        // A key with one column is more probable than a key that shares the column.
        let key = keys
            .filter(|key| key.columns.contains(name))
            .min_by_key(|key| key.columns.len())?;
        let values = key.columns.iter().zip(&key.references).map(|(own, other)| {
            let index = grid.info.iter().position(|info| &info.name == own)?;
            let value = grid.current_value(row, index)?;
            (value != Value::Null).then(|| (other.clone(), value))
        });
        Some(OpenRow {
            table: key.table.clone(),
            values: values.collect::<Option<_>>()?,
        })
    }

    fn follow_key(&mut self, _: &FollowKey, window: &mut Window, cx: &mut Context<Self>) {
        match self.referenced_row(cx) {
            Some(row) => cx.emit(row),
            None => window.push_notification("This cell does not name a row of another table.", cx),
        }
    }

    fn cancel_edit(&mut self, _: &CancelEdit, window: &mut Window, cx: &mut Context<Self>) {
        if self.grid.read(cx).delegate().editor.is_none() {
            return self.revert_panel(window, cx);
        }
        self.finish_edit(false, window, cx);
    }

    fn undo(&mut self, _: &UndoChange, window: &mut Window, cx: &mut Context<Self>) {
        self.change_grid(cx, |grid| _ = grid.changes.undo());
        self.update_panel(window, cx);
    }

    fn redo(&mut self, _: &RedoChange, window: &mut Window, cx: &mut Context<Self>) {
        self.change_grid(cx, |grid| _ = grid.changes.redo());
        self.update_panel(window, cx);
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(false, window, cx);
        // One undo restores all the changes, so this command needs no confirmation.
        self.change_grid(cx, |grid| grid.changes.discard());
        // An error of the save is about these changes.
        self.error = None;
        self.update_panel(window, cx);
        self.focus(window, cx);
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(true, window, cx);
        let grid = self.grid.read(cx).delegate();
        if !self.is_idle() || grid.changes.is_empty() {
            return;
        }
        let (count, deletes) = (grid.changes.len(), grid.changes.delete_count());
        let dialect = self.session.browse.dialect();
        let table = &self.object.table;
        let statements = grid
            .changes
            .statements(dialect, table, &grid.info, &grid.rows);
        let checks = grid.changes.checks(dialect, table, &grid.info, &grid.rows);
        let (statements, checks) = match statements.and_then(|sql| Ok((sql, checks?))) {
            Ok(save) => save,
            Err(error) => return window.push_notification(error.to_string(), cx),
        };
        let this = cx.entity();
        let review = Review {
            title: format!("Save {} to {}?", dialogs::changes(count), table.name),
            connection: self.session.config.clone(),
            warning: match deletes {
                0 => None,
                1 => Some("This deletes 1 row.".into()),
                count => Some(format!("This deletes {count} rows.").into()),
            },
            statements: format!("{};", statements.join(";\n")),
            button: "Save",
        };
        dialogs::confirm_sql(review, window, cx, move |window, cx| {
            this.update(cx, |this, cx| this.commit(checks, statements, window, cx));
        });
    }

    /// Runs the statements if no row of `checks` has a conflict.
    fn commit(
        &mut self,
        checks: Vec<RowCheck>,
        statements: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.saving = true;
        cx.notify();
        let driver = self.session.browse.clone();
        let work = runtime::run(async move {
            let result = driver.commit(&checks, &statements).await;
            (result, statements)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result, statements) = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                match result {
                    // `saving` stays on until the new rows are in the grid.
                    Ok(()) => {
                        this.forget_count();
                        this.reload(window, cx);
                    }
                    Err(Error::Conflicts(conflicts)) => {
                        this.saving = false;
                        this.resolve(conflicts, statements, window, cx);
                    }
                    // The changes stay in the grid, so the user can correct them.
                    Err(error) => {
                        this.saving = false;
                        this.error = Some(match error {
                            Error::UnknownCommit | Error::PartialCommit(_) => {
                                error.to_string().into()
                            }
                            error => format!("Nothing was saved. {error}").into(),
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Another program changed the same rows. The grid gets the current values below the changes of
    /// the user, so an undo shows them, and the next save compares with them.
    fn resolve(
        &mut self,
        conflicts: Vec<Conflict>,
        statements: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_grid(cx, |grid| {
            for conflict in &conflicts {
                for cell in &conflict.cells {
                    grid.rows[conflict.row][cell.column] = cell.current.clone();
                }
            }
        });
        self.update_panel(window, cx);
        let this = cx.entity();
        let table = &self.object.table.name;
        dialogs::confirm_overwrite(table, &conflicts, window, cx, move |window, cx| {
            // The user saw the values and decided, so there are no more checks.
            this.update(cx, |this, cx| {
                this.commit(Vec::new(), statements, window, cx);
            });
        });
    }

    // Pages

    pub fn object(&self) -> &DbObject {
        &self.object
    }

    /// The columns, or an empty list before the table shows its rows.
    pub fn columns(&self, cx: &App) -> Vec<ColumnInfo> {
        self.grid.read(cx).delegate().info.clone()
    }

    /// Other work changed the rows. The changes of the user stay.
    pub fn rows_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_count();
        if self.change_count(cx) == 0 {
            self.reload(window, cx);
        }
    }

    fn refresh(&mut self, _: &Refresh, window: &mut Window, cx: &mut Context<Self>) {
        if self.structure.is_some() {
            self.load_structure(window, cx);
        }
        self.guard(window, cx, |this, window, cx| {
            this.forget_count();
            this.reload(window, cx);
        });
    }

    /// The number is not correct after a change of the rows. An old count must not write it later.
    fn forget_count(&mut self) {
        self.total = None;
        self.counting = false;
        if let Some((session, _)) = self.count.take() {
            drop(runtime::run(async move { session.cancel().await }));
        }
    }

    fn count_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let driver = self.session.separate();
        let session = driver.clone();
        let sql = match self.query.count(driver.dialect()) {
            Ok(sql) => sql,
            Err(error) => return window.push_notification(error.to_string(), cx),
        };
        self.counting = true;
        cx.notify();
        let work = runtime::run(async move { driver.query(&sql, 1).await });
        let task = cx.spawn_in(window, async move |this, cx| {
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
        });
        self.count = Some((session, task));
    }

    // Views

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

    /// The text of a grid without rows.
    fn update_status(&self, cx: &mut Context<Self>) {
        let status = if self.loading {
            "Loading…"
        } else if self.error.is_some() {
            "Rowbook could not read this table."
        } else if !self.query.filters.is_empty() {
            "No rows match the filter."
        } else {
            "This table is empty."
        };
        if self.grid.read(cx).delegate().status != status {
            self.grid
                .update(cx, |grid, _| grid.delegate_mut().status = status);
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
        let is_structure = self.structure.is_some();
        let structure = Button::new("structure")
            .ghost()
            .small()
            .icon(IconName::TableProperties)
            .accessibility_label("Structure")
            .selected(is_structure)
            .tooltip_with_action(
                if is_structure {
                    "Show the rows"
                } else {
                    "Show the structure"
                },
                &ShowStructure,
                Some("TableTab"),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_structure(&ShowStructure, window, cx);
            }));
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
            .when(read_only.is_none() && !is_structure, |this| this.child(add))
            .when(!is_structure, |this| this.child(filter))
            .child(structure)
            .child(refresh)
            .child(
                Button::new("table-menu")
                    .ghost()
                    .small()
                    .icon(IconName::Ellipsis)
                    .accessibility_label("More")
                    .tooltip("More")
                    .dropdown_menu_with_anchor(Anchor::TopRight, |menu, _, _| {
                        menu.menu("Export as CSV…", Box::new(ExportCsv))
                            .menu("Export as JSON…", Box::new(ExportJson))
                            .menu("Export as SQL…", Box::new(ExportSql))
                            .separator()
                            .menu("Import CSV…", Box::new(ImportCsv))
                    }),
            );
        content_bar(
            bar_title(self.object.table.name.clone()),
            details,
            actions,
            cx,
        )
    }
}

impl Render for TableTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.change_count(cx);
        self.update_status(cx);
        let grid = div()
            .key_context("Grid")
            .size_full()
            .on_action(cx.listener(Self::edit_selected))
            .on_action(cx.listener(|this, _: &EditNext, window, cx| {
                this.edit_beside(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &EditPrevious, window, cx| {
                this.edit_beside(false, window, cx);
            }))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::follow_key))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            // The Edit menu of macOS sends the actions of a text field.
            .on_action(cx.listener(|this, _: &input::Undo, window, cx| {
                this.undo(&UndoChange, window, cx);
            }))
            .on_action(cx.listener(|this, _: &input::Redo, window, cx| {
                this.redo(&RedoChange, window, cx);
            }))
            .on_action(cx.listener(|this, _: &input::Copy, window, cx| {
                this.copy_as(CopyFormat::Text, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyCell, window, cx| {
                this.copy_as(CopyFormat::Text, window, cx);
            }))
            .on_action(cx.listener(|this, _: &RangeUp, _, cx| this.move_range(false, cx)))
            .on_action(cx.listener(|this, _: &RangeDown, _, cx| this.move_range(true, cx)))
            .child(
                DataTable::new(&self.grid)
                    .xsmall()
                    .bordered(false)
                    // The selected cell already shows the focus.
                    .focus_ring(false)
                    .accessibility_label(self.object.table.name.clone()),
            );
        let content = if let Some(structure) = &self.structure {
            self.render_structure(structure, cx).into_any_element()
        } else if self.show_panel {
            h_resizable("table-split")
                .child(resizable_panel().child(grid))
                .child(
                    resizable_panel()
                        .size(px(280.))
                        .size_range(px(220.)..px(900.))
                        .child(self.render_panel(cx)),
                )
                .into_any_element()
        } else {
            grid.into_any_element()
        };
        v_flex()
            .key_context("TableTab")
            .size_full()
            .on_action(cx.listener(Self::add_row))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(Self::toggle_filters))
            .on_action(cx.listener(Self::toggle_structure))
            .on_action(cx.listener(Self::clear_filters))
            .on_action(cx.listener(Self::sort_column))
            .on_action(cx.listener(Self::cancel_edit))
            .on_action(cx.listener(Self::toggle_panel))
            .on_action(cx.listener(Self::set_null))
            .on_action(cx.listener(Self::set_default))
            .on_action(cx.listener(|this, _: &CopyCsv, window, cx| {
                this.copy_as(CopyFormat::Csv, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyJson, window, cx| {
                this.copy_as(CopyFormat::Json, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportCsv, window, cx| {
                this.export(FileFormat::Csv, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportJson, window, cx| {
                this.export(FileFormat::Json, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportSql, window, cx| {
                let (dialect, table) = (this.session.config.dialect, &this.object.table);
                this.export(FileFormat::Sql(dialect, table.clone()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyInserts, window, cx| {
                this.copy_as(CopyFormat::Inserts, window, cx);
            }))
            .child(self.render_bar(count, cx))
            .children(self.error.clone().map(|error| self.render_error(error, cx)))
            .when(self.show_filters && self.structure.is_none(), |this| {
                this.child(self.render_filters(cx))
            })
            .child(div().flex_1().min_h_0().child(content))
    }
}
