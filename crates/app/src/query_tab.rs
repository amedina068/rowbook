//! The SQL editor and its results.

use std::{
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, FocusableExt as _, Icon, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, EditorState, InputEvent},
    resizable::{resizable_panel, v_resizable},
    spinner::Spinner,
    tab::{Tab, TabBar},
    table::{DataTable, TableSelection, TableState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tablero_core::{
    Dialect, ResultSet,
    config::Decision,
    queries::title,
    sql::{split, statement_at},
};

use crate::{
    actions::*,
    catalog::{Completions, SharedCatalog},
    dialogs,
    grid::GridDelegate,
    runtime,
    ui::content_bar,
    welcome::Session,
};

/// More rows use a lot of memory, and nobody reads them.
const MAX_ROWS: usize = 10_000;

enum Output {
    Rows {
        grid: Entity<TableState<GridDelegate>>,
        count: usize,
        truncated: bool,
    },
    Changed(u64),
    Error(SharedString),
}

struct Finished {
    output: Output,
    elapsed: Duration,
}

/// The user changed the SQL.
pub struct SqlChanged(pub String);

impl EventEmitter<SqlChanged> for QueryTab {}

pub struct QueryTab {
    session: Session,
    catalog: SharedCatalog,
    editor: Entity<EditorState>,
    title: SharedString,
    statements: usize,
    results: Vec<Finished>,
    selected: usize,
    /// The number of statements that are complete, and the number of all statements.
    progress: Option<(usize, usize)>,
    run: Option<Task<()>>,
    columns: Option<Task<()>>,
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
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language("sql")
                .line_number(false)
                .soft_wrap(false)
                .placeholder("Write SQL here")
                .default_value(sql.clone());
            editor.lsp_mut().completion_provider = Some(Rc::new(Completions(catalog.clone())));
            editor
        });
        let events = cx.subscribe(&editor, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.load_columns(cx);
                this.sql_changed(cx);
            }
        });
        let mut tab = Self {
            statements: split(&sql, session.editor.dialect()).len(),
            title: title(&sql).to_string().into(),
            session,
            catalog,
            editor,
            results: Vec::new(),
            selected: 0,
            progress: None,
            run: None,
            columns: None,
            _events: events,
        };
        tab.load_columns(cx);
        tab
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.editor
            .update(cx, |editor, cx| editor.focus(window, cx));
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

    #[cfg(test)]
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

    fn dialect(&self) -> Dialect {
        self.session.editor.dialect()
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
        let mode = self.session.config.safe_mode;
        match mode.decide(&parts, self.dialect()) {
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
                let title = format!("Run on {}?", self.session.config.title());
                let sql = format!("{};", statements.join(";\n\n"));
                let this = cx.entity();
                dialogs::confirm_sql(title, warning, sql, "Run", window, cx, move |window, cx| {
                    this.update(cx, |this, cx| this.execute(statements, window, cx));
                });
            }
        }
    }

    fn execute(&mut self, statements: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let total = statements.len();
        self.results.clear();
        self.selected = 0;
        self.progress = Some((0, total));
        cx.notify();
        let driver = self.session.editor.clone();
        self.run = Some(cx.spawn_in(window, async move |this, cx| {
            for (index, statement) in statements.into_iter().enumerate() {
                let driver = driver.clone();
                let started = Instant::now();
                let result =
                    runtime::run(async move { driver.query(&statement, MAX_ROWS).await }).await;
                let elapsed = started.elapsed();
                let failed = result.is_err();
                let updated = this.update_in(cx, |this, window, cx| {
                    let output = match result {
                        Ok(result) => Self::output(result, window, cx),
                        Err(error) => Output::Error(error.to_string().into()),
                    };
                    this.results.push(Finished { output, elapsed });
                    this.selected = index;
                    this.progress = Some((index + 1, total));
                    cx.notify();
                });
                // The next statement can depend on this one.
                if failed || updated.is_err() {
                    break;
                }
            }
            _ = this.update(cx, |this, cx| {
                this.progress = None;
                cx.notify();
            });
        }));
    }

    fn output(result: ResultSet, window: &mut Window, cx: &mut Context<Self>) -> Output {
        if let Some(count) = result.affected {
            return Output::Changed(count);
        }
        let count = result.rows.len();
        let mut delegate = GridDelegate::default();
        delegate.set_data(&result.columns, result.rows, None);
        let grid = cx.new(|cx| {
            TableState::new(delegate, window, cx)
                .cell_selectable(true)
                .row_header(false)
                .col_selectable(false)
                .loop_selection(false)
        });
        Output::Rows {
            grid,
            count,
            truncated: result.truncated,
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let driver = self.session.editor.clone();
        let work = runtime::run(async move { driver.cancel().await });
        cx.spawn_in(window, async move |_, cx| {
            if let Err(error) = work.await {
                _ = cx.update(|window, cx| window.push_notification(error.to_string(), cx));
            }
        })
        .detach();
    }

    fn copy(&mut self, _: &CopyCell, _: &mut Window, cx: &mut Context<Self>) {
        let Some(Finished {
            output: Output::Rows { grid, .. },
            ..
        }) = self.results.get(self.selected)
        else {
            return;
        };
        let grid = grid.read(cx);
        if let TableSelection::Cell(row, column) = grid.selection() {
            let text = grid.delegate().text(row, column).unwrap_or_default();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn render_bar(&self, cx: &Context<Self>) -> Stateful<Div> {
        let status = self.results.get(self.selected).map(summary);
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
        let actions = h_flex()
            .gap_1()
            .when(self.statements > 1 && self.progress.is_none(), |this| {
                this.child(run_all)
            })
            .child(run);
        content_bar(self.title.clone(), div().children(status), actions, cx)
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
                    .on_action(cx.listener(Self::copy))
                    .child(
                        DataTable::new(grid)
                            .xsmall()
                            .bordered(false)
                            .focus_ring(false),
                    ),
                Output::Changed(_) => message(summary(finished).into()),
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
            .child(self.render_bar(cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}
