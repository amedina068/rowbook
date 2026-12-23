//! The SQL editor and its results.

use std::{
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, FocusableExt as _, Icon, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{self, Editor, EditorState, Input, InputEvent, InputState},
    menu::DropdownMenu as _,
    resizable::{resizable_panel, v_resizable},
    spinner::Spinner,
    tab::{Tab, TabBar},
    table::{DataTable, TableEvent, TableState},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowbook_core::{
    Connection, ConnectionConfig, Dialect, Error, HistoryEntry, Outcome, ResultSet, SafeMode,
    config::Decision,
    export::FileFormat,
    history,
    queries::{is_from_agent, rename, title},
    sql::{self, split, statement_at},
};

use crate::{
    actions::*,
    catalog::{Completions, SharedCatalog},
    dialogs::{self, Review},
    grid::{
        CopyFormat, GridDelegate, GridEvent, copy_rows, move_range, new_grid, select_to,
        track_selection,
    },
    runtime,
    ui::{bar_title, content_bar},
    welcome::Session,
    workspace::{Export, Source, StartExport},
};

/// More rows use a lot of memory, and nobody reads them.
const MAX_ROWS: usize = 10_000;

enum Output {
    Rows {
        /// The statement that gave the rows.
        sql: String,
        grid: Entity<TableState<GridDelegate>>,
        count: usize,
        truncated: bool,
    },
    Changed(u64),
    Stopped,
    Error(SharedString),
}

struct Finished {
    output: Output,
    elapsed: Duration,
}

/// A statement changed the tables of the database.
pub struct TablesChanged;

impl EventEmitter<TablesChanged> for QueryTab {}

/// The user changed the SQL.
pub struct SqlChanged(pub String);

impl EventEmitter<SqlChanged> for QueryTab {}

/// A statement ran, with or without an error.
pub struct Ran(pub HistoryEntry);

impl EventEmitter<Ran> for QueryTab {}

impl EventEmitter<StartExport> for QueryTab {}

pub struct QueryTab {
    session: Session,
    connection: Arc<Connection>,
    catalog: SharedCatalog,
    editor: Entity<EditorState>,
    title: SharedString,
    /// The field for a new name.
    name: Option<(Entity<InputState>, Subscription)>,
    statements: usize,
    results: Vec<Finished>,
    selected: usize,
    /// The number of statements that are complete, and the number of all statements.
    progress: Option<(usize, usize)>,
    started: Instant,
    /// Shows the time while a query runs.
    clock: Option<Task<()>>,
    /// The user stopped the script, so its next statement must not start.
    stopped: bool,
    run: Option<Task<()>>,
    columns: Option<Task<()>>,
    grid_events: Vec<Subscription>,
    _events: Subscription,
}

impl QueryTab {
    pub fn new(
        session: Session,
        catalog: SharedCatalog,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dialect = session.config.dialect;
        let connection = session.separate();
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language("sql")
                .line_number(false)
                // The user must see all the SQL of an agent before a run.
                .soft_wrap(is_from_agent(&sql))
                .placeholder("Write SQL here")
                .default_value(sql.clone());
            editor.lsp_mut().completion_provider =
                Some(Rc::new(Completions(catalog.clone(), dialect)));
            editor
        });
        let events = cx.subscribe(&editor, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.load_columns(cx);
                this.sql_changed(cx);
            }
        });
        let mut tab = Self {
            statements: split(&sql, dialect).len(),
            title: title(&sql).to_string().into(),
            name: None,
            session,
            connection,
            catalog,
            editor,
            results: Vec::new(),
            selected: 0,
            progress: None,
            started: Instant::now(),
            clock: None,
            stopped: false,
            run: None,
            columns: None,
            grid_events: Vec::new(),
            _events: events,
        };
        tab.load_columns(cx);
        tab
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.editor
            .update(cx, |editor, cx| editor.focus(window, cx));
    }

    /// Changes the title into a text field.
    pub fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.title.clone();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Name")
                .default_value(name)
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                this.finish_rename(true, window, cx);
            }
            _ => {}
        });
        self.name = Some((input, events));
        cx.notify();
    }

    fn finish_rename(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = self.name.take() else {
            return;
        };
        cx.notify();
        let name = input.read(cx).value();
        if keep && name != self.title {
            self.editor.update(cx, |editor, cx| {
                let sql = editor.value();
                let (range, text) = rename(&sql, &name);
                // The editor counts UTF-16 units. This change is one step of undo.
                let units = |end: usize| sql[..end].encode_utf16().count();
                let changed = units(range.start)..units(range.end);
                let cursor = match editor.cursor().checked_sub(range.end) {
                    Some(after) => range.start + text.len() + after,
                    None => range.start + text.len(),
                };
                editor.replace_text_in_range(Some(changed), &text, window, cx);
                // The cursor stays in the SQL, so the next key does not change the name.
                let sql = editor.value();
                let before = sql.get(..cursor).unwrap_or(&sql);
                let line = before.rsplit('\n').next().unwrap_or_default();
                let position = input::Position::new(
                    before.matches('\n').count() as u32,
                    line.encode_utf16().count() as u32,
                );
                editor.set_cursor_position(position, window, cx);
            });
        }
        if input.focus_handle(cx).is_focused(window) {
            self.focus(window, cx);
        }
    }

    fn render_title(&self, cx: &Context<Self>) -> AnyElement {
        if let Some((input, _)) = &self.name {
            return div()
                .key_context("QueryName")
                .w(px(320.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|this, _: &CancelEdit, window, cx| {
                    this.finish_rename(false, window, cx);
                }))
                .child(Input::new(input).small().aria_label("Name of the query"))
                .into_any_element();
        }
        let theme = cx.theme();
        bar_title(self.title.clone())
            .id("query-name")
            .role(Role::Button)
            .aria_label("Rename query")
            // The space around the text is for the hover, so the text aligns with the other titles.
            .px_1()
            .mx(px(-4.))
            .rounded(theme.radius)
            .cursor_text()
            .hover(|this| this.bg(theme.foreground.opacity(0.05)))
            .tooltip(|window, cx| Tooltip::new("Rename").build(window, cx))
            // Without this, the click moves the window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| this.rename(window, cx)))
            .into_any_element()
    }

    fn sql_changed(&mut self, cx: &mut Context<Self>) {
        let sql = self.editor.read(cx).value().to_string();
        self.title = title(&sql).to_string().into();
        self.statements = split(&sql, self.dialect()).len();
        cx.emit(SqlChanged(sql));
        cx.notify();
    }

    #[cfg(test)]
    pub fn editor(&self) -> Entity<EditorState> {
        self.editor.clone()
    }

    pub fn is_idle(&self) -> bool {
        self.progress.is_none()
    }

    #[cfg(test)]
    pub fn summaries(&self) -> Vec<String> {
        self.results.iter().map(summary).collect()
    }

    /// Reads the columns of the tables that the SQL names, so the editor can suggest them.
    fn load_columns(&mut self, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).value();
        let missing: Vec<_> = {
            let catalog = self.catalog.borrow();
            let mut tables = catalog.mentioned(&text);
            tables.retain(|table| !catalog.columns.contains_key(table));
            tables
        };
        if missing.is_empty() {
            return;
        }
        let driver = self.session.browse.clone();
        self.columns = Some(cx.spawn(async move |this, cx| {
            // The user can still type the name of the table.
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            for table in missing {
                let (driver, name) = (driver.clone(), table.clone());
                let columns = runtime::run(async move { driver.columns(&name).await }).await;
                // Without the columns, the editor suggests less. That is not an error.
                if let Ok(columns) = columns {
                    _ = this.update(cx, |this, _| {
                        this.catalog.borrow_mut().columns.insert(table, columns);
                    });
                }
            }
        }));
    }

    /// The database that `USE` opened, if it is not the one in the sidebar.
    pub fn other_database(&self) -> Option<String> {
        let database = self.connection.database();
        (database != self.session.config.database).then_some(database)
    }

    fn dialect(&self) -> Dialect {
        self.session.config.dialect
    }

    fn run_current(&mut self, _: &RunQuery, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let selection = editor.selected_range();
        let ranges = if selection.is_empty() {
            Vec::from_iter(statement_at(&text, editor.cursor(), self.dialect()))
        } else {
            let selected = split(&text[selection.clone()], self.dialect());
            let shift = |r: Range<usize>| r.start + selection.start..r.end + selection.start;
            selected.into_iter().map(shift).collect()
        };
        self.start(&text, ranges, window, cx);
    }

    fn run_all(&mut self, _: &RunAll, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).value().to_string();
        let ranges = split(&text, self.dialect());
        self.start(&text, ranges, window, cx);
    }

    fn start(
        &mut self,
        text: &str,
        ranges: Vec<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ranges.is_empty() || self.progress.is_some() {
            return;
        }
        let statements: Vec<String> = ranges.into_iter().map(|r| text[r].to_string()).collect();
        let parts: Vec<&str> = statements.iter().map(String::as_str).collect();
        let mode = match self.session.config.safe_mode {
            SafeMode::Off if is_from_agent(text) => SafeMode::ConfirmWrites,
            mode => mode,
        };
        let mut decision = mode.decide(&parts, self.dialect());
        // `SELECT archive()` looks like a read, but the function can change data.
        let calls_function = |sql: &&str| !sql::can_stop_early(sql, self.dialect());
        if decision == Decision::Run && is_from_agent(text) && parts.iter().any(calls_function) {
            decision = Decision::Confirm { no_where: false };
        }
        match decision {
            Decision::Run => self.execute(statements, window, cx),
            Decision::Refuse => {
                let message =
                    "This connection is read-only. The SQL changes data, so it did not run.";
                self.results = vec![Finished {
                    output: Output::Error(message.into()),
                    elapsed: Duration::ZERO,
                }];
                self.selected = 0;
                cx.notify();
            }
            Decision::Confirm { no_where } => {
                let warning = no_where
                    .then(|| "There is no WHERE. This changes all rows of the table.".into());
                let title = match statements.len() {
                    1 => "Run this statement?".to_string(),
                    count => format!("Run {count} statements?"),
                };
                let this = cx.entity();
                let review = Review {
                    title,
                    connection: ConnectionConfig {
                        database: self.connection.database(),
                        ..self.session.config.clone()
                    },
                    warning,
                    statements: format!("{};", statements.join(";\n\n")),
                    button: "Run",
                };
                dialogs::confirm_sql(review, window, cx, move |window, cx| {
                    this.update(cx, |this, cx| this.execute(statements, window, cx));
                });
            }
        }
    }

    fn execute(&mut self, statements: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let total = statements.len();
        self.results.clear();
        self.grid_events.clear();
        self.selected = 0;
        self.stopped = false;
        self.progress = Some((0, total));
        self.started = Instant::now();
        self.clock = Some(cx.spawn(async move |this, cx| {
            loop {
                let second = Duration::from_secs(1);
                cx.background_executor().timer(second).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
        cx.notify();
        let driver = self.connection.clone();
        // The history keeps the mark of an agent, because Rowbook asks before it runs such SQL.
        let text = self.editor.read(cx).value();
        let mark = match is_from_agent(&text) {
            true => format!("-- {}\n", title(&text)),
            false => String::new(),
        };
        self.run = Some(cx.spawn_in(window, async move |this, cx| {
            for (index, statement) in statements.into_iter().enumerate() {
                let driver = driver.clone();
                let started = Instant::now();
                let changes_tables = sql::changes_tables(&statement, driver.dialect());
                let sql = statement.clone();
                // The first statement already contains the mark.
                let ran = match is_from_agent(&statement) {
                    true => statement.clone(),
                    false => format!("{mark}{statement}"),
                };
                let result =
                    runtime::run(async move { driver.query(&statement, MAX_ROWS).await }).await;
                let elapsed = started.elapsed();
                let failed = result.is_err();
                let updated = this.update_in(cx, |this, window, cx| {
                    let output = match result {
                        Ok(result) => this.output(sql, result, window, cx),
                        Err(Error::Stopped) => Output::Stopped,
                        Err(error) => {
                            let mut text = error.to_string();
                            if index + 1 < total {
                                text.push_str(&format!(
                                    "\nStatement {} of {total} failed, so the next ones did not run.",
                                    index + 1
                                ));
                            }
                            Output::Error(text.into())
                        }
                    };
                    let outcome = match &output {
                        Output::Rows {
                            count, truncated, ..
                        } => Outcome::Rows(*count as u64, *truncated),
                        Output::Changed(count) => Outcome::Changed(*count),
                        Output::Stopped => Outcome::Stopped,
                        Output::Error(_) => Outcome::Failed,
                    };
                    cx.emit(Ran(HistoryEntry {
                        time: history::now(),
                        database: match this.dialect() {
                            Dialect::Sqlite => String::new(),
                            _ => this.connection.database(),
                        },
                        sql: ran,
                        outcome,
                    }));
                    if changes_tables && !failed {
                        cx.emit(TablesChanged);
                    }
                    this.results.push(Finished { output, elapsed });
                    this.selected = index;
                    this.progress = Some((index + 1, total));
                    cx.notify();
                    this.stopped
                });
                // The next statement can depend on this one.
                if failed || updated.unwrap_or(true) {
                    break;
                }
            }
            _ = this.update(cx, |this, cx| {
                this.progress = None;
                this.clock = None;
                cx.notify();
            });
        }));
    }

    fn output(
        &mut self,
        sql: String,
        result: ResultSet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Output {
        if let Some(count) = result.affected {
            return Output::Changed(count);
        }
        let count = result.rows.len();
        let mut delegate = GridDelegate::default();
        delegate.set_data(&result.columns, result.rows, None);
        let grid = new_grid(delegate, window, cx);
        self.grid_events = vec![
            cx.subscribe_in(&grid, window, |this, _, event: &GridEvent, window, cx| {
                this.on_grid_event(event, window, cx);
            }),
            cx.subscribe(&grid, |_, grid, event: &TableEvent, cx| {
                track_selection(&grid, event, cx);
            }),
        ]
        .into_iter()
        .chain(std::mem::take(&mut self.grid_events))
        .collect();
        Output::Rows {
            sql,
            grid,
            count,
            truncated: result.truncated,
        }
    }

    /// `true` if a transaction of the user has no end yet.
    pub fn in_transaction(&self) -> bool {
        self.connection.in_transaction()
    }

    /// Ends the transaction that the user started.
    fn end_transaction(&mut self, sql: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.progress.is_none() {
            self.execute(vec![sql.into()], window, cx);
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stopped = true;
        let driver = self.connection.clone();
        let work = runtime::run(async move { driver.cancel().await });
        cx.spawn_in(window, async move |_, cx| {
            if let Err(error) = work.await {
                _ = cx.update(|window, cx| window.push_notification(error.to_string(), cx));
            }
        })
        .detach();
    }

    pub fn grid(&self) -> Option<Entity<TableState<GridDelegate>>> {
        match &self.results.get(self.selected)?.output {
            Output::Rows { grid, .. } => Some(grid.clone()),
            _ => None,
        }
    }

    fn copy(&mut self, format: CopyFormat, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else {
            return;
        };
        if let Err(error) = copy_rows(&grid, format, None, cx) {
            window.push_notification(error.to_string(), cx);
        }
    }

    /// Exports all the rows of the open result.
    fn export(&mut self, format: FileFormat, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Output::Rows {
            sql,
            grid,
            truncated,
            ..
        }) = self.results.get(self.selected).map(|result| &result.output)
        else {
            return window.push_notification("Run a query that returns rows first.", cx);
        };
        let grid = grid.read(cx).delegate();
        let source = if !truncated {
            Source::Rows {
                columns: grid.names(),
                rows: grid.rows.clone(),
            }
        } else if self.progress.is_some() {
            return window.push_notification("Wait until the query is complete.", cx);
        } else if sql::can_stop_early(sql, self.dialect()) {
            // The same session has the temporary tables and the open transaction.
            Source::Query(self.connection.clone(), sql.clone())
        } else {
            let message = "Rowbook shows only a part of these rows. An export must run the \
                 statement again, and that can change data. Add a LIMIT, or write a SELECT that \
                 only reads.";
            return window.push_notification(message, cx);
        };
        cx.emit(StartExport::new(Export {
            name: self.title.to_string(),
            format,
            numeric: grid.numeric().to_vec(),
            source,
            has_changes: false,
        }));
    }

    fn on_grid_event(&mut self, event: &GridEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            GridEvent::Copy(format) => self.copy(*format, window, cx),
            GridEvent::SelectTo(row) => {
                if let Some(grid) = self.grid() {
                    grid.update(cx, |grid, cx| select_to(grid, *row, cx));
                }
            }
            _ => {}
        }
    }

    fn move_range(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |grid, cx| move_range(grid, down, cx));
        }
    }

    fn render_bar(&self, cx: &Context<Self>) -> Stateful<Div> {
        let status = match self.started.elapsed().as_secs() {
            seconds if self.progress.is_some() => (seconds > 0).then(|| format!("{seconds} s")),
            _ => self.results.get(self.selected).map(summary),
        };
        let other = self.other_database().map(|name| {
            h_flex()
                .gap_1()
                .text_color(cx.theme().foreground)
                .child(div().size_2().rounded_full().bg(cx.theme().warning))
                .child(format!("Uses {name}"))
        });
        let run = if let Some((done, total)) = self.progress {
            let label = match total {
                1 => "Cancel".to_string(),
                _ => format!("Cancel ({done} of {total})"),
            };
            Button::new("cancel-query")
                .outline()
                .small()
                .icon(IconName::Square)
                .label(label)
                .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)))
        } else {
            Button::new("run")
                .primary()
                .small()
                .icon(IconName::Play)
                .label("Run")
                .disabled(self.statements == 0)
                .tooltip_with_action(
                    "Run the statement at the cursor",
                    &RunQuery,
                    Some("QueryTab"),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.run_current(&RunQuery, window, cx);
                }))
        };
        let run_all = Button::new("run-all")
            .ghost()
            .small()
            .label("Run all")
            .tooltip_with_action("Run all statements", &RunAll, Some("QueryTab"))
            .on_click(cx.listener(|this, _, window, cx| this.run_all(&RunAll, window, cx)));
        let is_open = self.in_transaction() && self.progress.is_none();
        let commit = Button::new("commit")
            .outline()
            .small()
            .label("Commit")
            .on_click(cx.listener(|this, _, window, cx| {
                this.end_transaction("COMMIT", window, cx);
            }));
        let roll_back = Button::new("roll-back")
            .ghost()
            .small()
            .label("Roll back")
            .on_click(cx.listener(|this, _, window, cx| {
                this.end_transaction("ROLLBACK", window, cx);
            }));
        let theme = cx.theme();
        let transaction = h_flex()
            .gap_1()
            .child(div().size_2().rounded_full().bg(theme.warning))
            .child(div().px_1().text_sm().child("Transaction"))
            .child(roll_back)
            .child(commit)
            .child(div().w_px().h_4().mx_2().bg(theme.border));
        let actions = h_flex()
            .gap_1()
            .when(is_open, |this| this.child(transaction))
            .when(self.statements > 1 && self.progress.is_none(), |this| {
                this.child(run_all)
            })
            .child(run)
            .when(self.grid().is_some(), |this| {
                this.child(
                    Button::new("query-menu")
                        .ghost()
                        .small()
                        .icon(IconName::Ellipsis)
                        .accessibility_label("More")
                        .tooltip("More")
                        .dropdown_menu_with_anchor(Anchor::TopRight, |menu, _, _| {
                            menu.menu("Export as CSV…", Box::new(ExportCsv))
                                .menu("Export as JSON…", Box::new(ExportJson))
                        }),
                )
            });
        content_bar(
            self.render_title(cx),
            h_flex().gap_2().children(other).children(status),
            actions,
            cx,
        )
    }

    fn render_results(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let message = |text: SharedString| {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let body = match self.results.get(self.selected) {
            None if self.progress.is_some() => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(Spinner::new()),
            None => div(),
            Some(finished) => match &finished.output {
                Output::Rows { grid, .. } => div()
                    .key_context("Grid")
                    .size_full()
                    .on_action(cx.listener(|this, _: &CopyCell, window, cx| {
                        this.copy(CopyFormat::Text, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &input::Copy, window, cx| {
                        this.copy(CopyFormat::Text, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &RangeUp, _, cx| this.move_range(false, cx)))
                    .on_action(cx.listener(|this, _: &RangeDown, _, cx| this.move_range(true, cx)))
                    .child(
                        DataTable::new(grid)
                            .xsmall()
                            .bordered(false)
                            .focus_ring(false),
                    ),
                Output::Changed(_) | Output::Stopped => message(summary(finished).into()),
                Output::Error(error) => h_flex()
                    .items_start()
                    .gap_2()
                    .p_3()
                    .text_sm()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .size_4()
                            .mt_0p5()
                            .flex_shrink_0()
                            .text_color(theme.danger),
                    )
                    .child(div().flex_1().min_w_0().child(error.clone())),
            },
        };
        let tabs = (1..=self.results.len()).map(|n| Tab::new().label(format!("Result {n}")));
        v_flex()
            .size_full()
            .when(self.results.len() > 1, |this| {
                this.child(
                    TabBar::new("results")
                        .underline()
                        .small()
                        .px_2()
                        .selected_index(self.selected)
                        .on_click(cx.listener(|this, index: &usize, _, cx| {
                            this.selected = *index;
                            cx.notify();
                        }))
                        .children(tabs),
                )
            })
            .child(div().flex_1().min_h_0().child(body))
    }
}

fn summary(finished: &Finished) -> String {
    let time = format!("{} ms", finished.elapsed.as_millis());
    match &finished.output {
        Output::Rows {
            truncated: true, ..
        } => format!("First {} · {time}", dialogs::rows(MAX_ROWS as u64)),
        Output::Rows { count, .. } => format!("{} · {time}", dialogs::rows(*count as u64)),
        Output::Changed(0) => format!("Done · {time}"),
        Output::Changed(count) => format!("{} changed · {time}", dialogs::rows(*count)),
        Output::Stopped => format!("Stopped · {time}"),
        Output::Error(_) => "Error".into(),
    }
}

impl Render for QueryTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = div().size_full().pt_2().child(
            Editor::new(&self.editor)
                .h(relative(1.))
                .appearance(false)
                .aria_label("SQL"),
        );
        // The results take space only after the first run.
        let has_results = self.progress.is_some() || !self.results.is_empty();
        let content = if has_results {
            v_resizable("query-split")
                .child(
                    resizable_panel()
                        .size(px(260.))
                        .size_range(px(100.)..px(2000.))
                        .child(editor),
                )
                .child(resizable_panel().child(self.render_results(cx)))
                .into_any_element()
        } else {
            editor.into_any_element()
        };
        v_flex()
            .key_context("QueryTab")
            .size_full()
            .on_action(cx.listener(Self::run_current))
            .on_action(cx.listener(Self::run_all))
            .on_action(cx.listener(|this, _: &CopyCsv, window, cx| {
                this.copy(CopyFormat::Csv, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyJson, window, cx| {
                this.copy(CopyFormat::Json, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportCsv, window, cx| {
                this.export(FileFormat::Csv, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportJson, window, cx| {
                this.export(FileFormat::Json, window, cx);
            }))
            .child(self.render_bar(cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}
