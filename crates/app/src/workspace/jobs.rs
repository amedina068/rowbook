//! A long work with a file. It runs while the user does other things, and only one runs at a time.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use rowbook_core::{
    Connection, Value,
    export::{FileFormat, FileWriter, Progress},
};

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
    progress: Arc<Progress>,
    connection: Option<Arc<Connection>>,
    _clock: Task<()>,
}

impl Job {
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
        self.start_job(title, progress.clone(), connection, cx);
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
                                .child(dialogs::rows(job.progress.rows())),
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
