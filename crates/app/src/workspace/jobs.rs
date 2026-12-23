//! A long work with a file. It runs while the user does other things, and only one runs at a time.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use rowbook_core::{
    Connection, Value,
    export::{FileFormat, FileWriter, Progress},
    import::{CsvImport, SqlImport},
};

use crate::dialogs::{Review, Work};

use super::*;

/// The rows of an export.
pub enum Source {
    /// The server reads all the rows again.
    Query(Arc<Connection>, String),
    /// The rows are already here.
    Rows {
        columns: Vec<String>,
        rows: Vec<Vec<Value>>,
    },
}

/// The user wants rows in a file.
pub struct Export {
    /// The name of the table or of the query.
    pub name: String,
    pub format: FileFormat,
    pub numeric: Vec<bool>,
    pub source: Source,
    /// The table has changes that are not in the database.
    pub has_changes: bool,
}

/// Asks the workspace for an export. The cell permits the workspace to take the rows.
pub struct StartExport(pub Cell<Option<Export>>);

impl StartExport {
    pub fn new(export: Export) -> Self {
        Self(Cell::new(Some(export)))
    }
}

pub(super) struct Job {
    /// For example `Exporting orders`.
    title: SharedString,
    work: Work,
    /// The text for the number of rows or statements.
    count: fn(u64) -> String,
    progress: Arc<Progress>,
    connection: Option<Arc<Connection>>,
    _clock: Task<()>,
}

impl Job {
    pub(super) fn work(&self) -> Work {
        self.work
    }

    fn stop(&self) {
        self.progress.stop();
        if let Some(connection) = self.connection.clone() {
            drop(runtime::run(async move { connection.cancel().await }));
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // After the end of the work, a stop has no effect.
        self.stop();
    }
}

fn extension(format: &FileFormat) -> &'static str {
    match format {
        FileFormat::Csv => "csv",
        FileFormat::Json => "json",
        FileFormat::Sql(..) => "sql",
    }
}

/// A name for the file. A title can contain characters that a file name cannot have.
fn file_name(name: &str, format: &FileFormat) -> String {
    let name: String = dialogs::short(name)
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let name = name.trim_matches(['.', ' ', '…']);
    let name = if name.is_empty() { "rows" } else { name };
    format!("{name}.{}", extension(format))
}

fn import_failed(error: &Error, window: &mut Window, cx: &mut App) {
    // The text can be long, so it stays until the user closes it.
    let message = format!("The import failed. {error}");
    window.push_notification(Notification::error(message).autohide(false), cx);
}

fn file_title(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    dialogs::short(&name)
}

fn downloads() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

impl Workspace {
    pub(super) fn has_job(&self) -> bool {
        self.job.is_some()
    }

    /// Says why a new work cannot start.
    fn refuse_second_job(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(job) = &self.job {
            let message = format!("{}. Wait until it is complete, or stop it.", job.title);
            window.push_notification(message, cx);
        }
        self.has_job()
    }

    fn start_job(
        &mut self,
        title: String,
        work: Work,
        count: fn(u64) -> String,
        progress: Arc<Progress>,
        connection: Option<Arc<Connection>>,
        cx: &mut Context<Self>,
    ) {
        let clock = cx.spawn(async move |this, cx| {
            loop {
                let pause = Duration::from_millis(200);
                cx.background_executor().timer(pause).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        self.job = Some(Job {
            title: title.into(),
            work,
            count,
            progress,
            connection,
            _clock: clock,
        });
        cx.notify();
    }

    /// Asks for a file and writes the rows to it.
    pub(super) fn export(&mut self, export: Export, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_second_job(window, cx) {
            return;
        }
        let name = file_name(&export.name, &export.format);
        let path = cx.prompt_for_new_path(&downloads(), Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let path = match path.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(error)) => {
                    _ = cx.update(|window, cx| window.push_notification(error.to_string(), cx));
                    return;
                }
                // The user closed the question.
                _ => return,
            };
            _ = this.update_in(cx, |this, window, cx| {
                this.write_file(export, path, window, cx);
            });
        })
        .detach();
    }

    fn write_file(
        &mut self,
        export: Export,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Another work can start while the question for the file is open.
        if self.refuse_second_job(window, cx) {
            return;
        }
        let progress = Arc::new(Progress::default());
        let connection = match &export.source {
            Source::Query(connection, _) => Some(connection.clone()),
            Source::Rows { .. } => None,
        };
        let title = format!("Exporting {}", dialogs::short(&export.name));
        let rows = dialogs::rows;
        self.start_job(title, Work::Export, rows, progress.clone(), connection, cx);
        let has_changes = export.has_changes;
        let target = path.clone();
        let work = runtime::run(async move {
            let mut file = FileWriter::create(&target, export.format, export.numeric, progress)?;
            match export.source {
                Source::Query(connection, sql) => connection.export(&sql, file).await,
                Source::Rows { columns, rows } => {
                    file.columns(columns)?;
                    for row in &rows {
                        file.row(row)?;
                    }
                    file.finish()
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.job = None;
                cx.notify();
                match result {
                    Ok(count) => show_file(&path, count, has_changes, window, cx),
                    Err(Error::Stopped) => {
                        window.push_notification("The export stopped. There is no new file.", cx);
                    }
                    Err(error) => {
                        let message = format!("The export failed. {error}");
                        window.push_notification(Notification::error(message), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Asks for a file. `then` gets its path.
    fn choose_import(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.session.config.safe_mode == SafeMode::ReadOnly {
            let message = "This connection is read-only, so it cannot import a file.";
            return window.push_notification(message, cx);
        }
        if self.refuse_second_job(window, cx) {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match paths.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => paths.swap_remove(0),
                Ok(Err(error)) => {
                    _ = cx.update(|window, cx| window.push_notification(error.to_string(), cx));
                    return;
                }
                _ => return,
            };
            _ = this.update_in(cx, |this, window, cx| {
                if !this.refuse_second_job(window, cx) {
                    then(this, path, window, cx);
                }
            });
        })
        .detach();
    }

    /// Waits for the work of the job. `then` gets the result.
    fn after_job<T: 'static>(
        &mut self,
        work: impl Future<Output = T> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.job = None;
                cx.notify();
                then(this, result, window, cx);
            });
        })
        .detach();
    }

    /// Reads and checks a file before the question to the user. A large file needs some seconds.
    fn read_import<T: Send + 'static>(
        &mut self,
        path: &Path,
        read: impl FnOnce() -> Result<T, Error> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let progress = Arc::new(Progress::default());
        let title = format!("Reading {}", file_title(path));
        let no_count = |_| String::new();
        self.start_job(title, Work::Import, no_count, progress.clone(), None, cx);
        // The end of a job sets the flag for a stop, so this must read it before that.
        let work = runtime::run_blocking(move || match read() {
            _ if progress.is_stopped() => Err(Error::Stopped),
            result => result,
        });
        self.after_job(
            work,
            window,
            cx,
            move |this, result, window, cx| match result {
                Err(Error::Stopped) => {}
                Ok(import) => then(this, import, window, cx),
                Err(error) => import_failed(&error, window, cx),
            },
        );
    }

    /// Runs an import on its own connection, because a file can change the settings of the session.
    /// Then shows the result, and reads the tables again.
    fn write_import<F: Future<Output = Result<u64, Error>> + Send + 'static>(
        &mut self,
        path: &Path,
        count: fn(u64) -> String,
        work: impl FnOnce(Arc<Connection>, Arc<Progress>) -> F,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_second_job(window, cx) {
            return;
        }
        let connection = self.session.separate();
        let progress = Arc::new(Progress::default());
        let work = runtime::run(work(connection.clone(), progress.clone()));
        let title = format!("Importing {}", file_title(path));
        self.start_job(title, Work::Import, count, progress, Some(connection), cx);
        self.after_job(work, window, cx, move |this, result, window, cx| {
            match result {
                Ok(number) => {
                    let message = format!("The import is complete: {}.", count(number));
                    window.push_notification(Notification::success(message), cx);
                }
                Err(Error::Stopped) => {
                    window.push_notification("The import stopped. The database did not change.", cx)
                }
                Err(error) => import_failed(&error, window, cx),
            }
            // After an error, a part of the statements can be in the database.
            this.load_objects(window, cx);
            // Other tables can also change, for example because of a trigger.
            for (tab, _) in this.tables.values() {
                tab.update(cx, |tab, cx| tab.rows_changed(window, cx));
            }
        });
    }

    pub(super) fn import_csv(
        &mut self,
        _: &ImportCsv,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_table() else {
            return window.push_notification("Open the table for the rows first.", cx);
        };
        let table = tab.read(cx).object().table.clone();
        let columns = tab.read(cx).columns(cx);
        if columns.is_empty() {
            return window.push_notification("Wait until the table shows its rows.", cx);
        }
        self.choose_import(window, cx, move |this, path, window, cx| {
            let name = table.name.clone();
            let target = path.clone();
            let read = move || CsvImport::read(&target, table, &columns);
            this.read_import(&path.clone(), read, window, cx, move |this, import, window, cx| {
                if import.rows == 0 {
                    let message = "The file has no rows after its first line.";
                    return window.push_notification(message, cx);
                }
                let warning = (!import.ignored.is_empty()).then(|| {
                    let names = import.ignored.join(", ");
                    format!("The table does not accept these columns, so Rowbook skips them: {names}")
                        .into()
                });
                let (rows, short) = (dialogs::rows(import.rows), dialogs::short(&name));
                let review = Review {
                    title: format!("Import {rows} into {short}?"),
                    connection: this.session.config.clone(),
                    warning,
                    statements: format!("Columns: {}", import.names().join(", ")),
                    button: "Import",
                };
                let this = cx.entity();
                dialogs::confirm_sql(review, window, cx, move |window, cx| {
                    this.update(cx, |this, cx| {
                        let work = move |connection: Arc<Connection>, progress: Arc<Progress>| async move {
                            connection.import_csv(&import, &progress).await
                        };
                        this.write_import(&path, dialogs::rows, work, window, cx);
                    });
                });
            });
        });
    }

    pub(super) fn import_sql(
        &mut self,
        _: &ImportSql,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choose_import(window, cx, |this, path, window, cx| {
            let (target, dialect) = (path.clone(), this.session.config.dialect);
            let read = move || SqlImport::read(&target, dialect);
            this.read_import(&path.clone(), read, window, cx, move |this, import, window, cx| {
                let mut warnings = Vec::new();
                if import.removes {
                    warnings.push("This file removes tables or rows.");
                }
                if import.names_database {
                    warnings.push("This file selects its own database, not only the open one.");
                }
                if !import.in_transaction {
                    warnings.push("If a statement fails, the statements before it can stay.");
                }
                let count = dialogs::statements(import.statements);
                let review = Review {
                    title: format!("Run {count} from {}?", file_title(&path)),
                    connection: this.session.config.clone(),
                    warning: (!warnings.is_empty()).then(|| warnings.join(" ").into()),
                    statements: match import.statements {
                        0..=5 => import.start.clone(),
                        count => {
                            format!("{}… and {} more", import.start, dialogs::thousands(count - 5))
                        }
                    },
                    button: "Run",
                };
                let this = cx.entity();
                dialogs::confirm_sql(review, window, cx, move |window, cx| {
                    this.update(cx, |this, cx| {
                        let work = move |connection: Arc<Connection>, progress: Arc<Progress>| async move {
                            connection.import_sql(&import, &progress).await
                        };
                        this.write_import(&path, dialogs::statements, work, window, cx);
                    });
                });
            });
        });
    }

    /// The work that runs now, above the connection.
    pub(super) fn render_job(&self, cx: &Context<Self>) -> Option<Div> {
        let job = self.job.as_ref()?;
        let theme = cx.theme();
        let stop = Button::new("stop-job")
            .ghost()
            .xsmall()
            .icon(IconName::X)
            .accessibility_label("Stop")
            .tooltip("Stop")
            .on_click(cx.listener(|this, _, _, _| {
                if let Some(job) = &this.job {
                    job.stop();
                }
            }));
        Some(
            h_flex()
                .gap_2()
                .px_4()
                .py_2()
                .text_sm()
                .child(Spinner::new().xsmall())
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(short_text(job.title.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child((job.count)(job.progress.rows())),
                        ),
                )
                .child(stop),
        )
    }
}

fn show_file(path: &Path, count: u64, has_changes: bool, window: &mut Window, cx: &mut App) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut message = format!("{} in {name}.", dialogs::rows(count));
    if has_changes {
        message.push_str(" The changes that are not saved are not in the file.");
    }
    let path = path.to_path_buf();
    let note = Notification::success(message).action(move |_, _, _| {
        let path = path.clone();
        let label = if cfg!(target_os = "macos") {
            "Show in Finder"
        } else {
            "Show the file"
        };
        Button::new("show-file")
            .outline()
            .small()
            .label(label)
            .on_click(move |_, _, cx| cx.reveal_path(&path))
    });
    window.push_notification(note, cx);
}

#[cfg(test)]
mod tests {
    use super::{FileFormat, file_name};

    #[test]
    fn a_title_becomes_a_file_name() {
        let name = |title| file_name(title, &FileFormat::Csv);
        assert_eq!(name("orders"), "orders.csv");
        assert_eq!(name("a/b: c"), "a-b- c.csv");
        assert_eq!(name("../.."), "-.csv");
        assert_eq!(name(""), "rows.csv");
    }
}
