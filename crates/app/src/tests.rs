//! Tests of the complete app. They use a real SQLite file and real key presses.

use std::time::{Duration, Instant};

use gpui_kit::component::{WindowExt as _, table::TableSelection};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Focusable as _, SharedString,
    TestAppContext, VisualTestContext, Window, WindowOptions,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use rowbook_core::{
    ConnectionConfig, ConnectionStore, Dialect, SafeMode, SavedQuery, Value, connect,
};
use tempfile::TempDir;

use crate::{app::AppView, runtime, welcome::Session, workspace::Workspace};

struct Harness {
    folder: TempDir,
    window: AnyWindowHandle,
    app: Entity<AppView>,
    cx: TestAppContext,
}

fn block<T: Send + 'static>(future: impl Future<Output = T> + Send + 'static) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    drop(runtime::run(async move {
        _ = sender.send(future.await);
    }));
    receiver.recv_timeout(Duration::from_secs(10)).unwrap()
}

impl Harness {
    fn new(safe_mode: SafeMode, cx: &mut TestAppContext) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("shop.db");
        std::fs::File::create(&path).unwrap();
        let config = ConnectionConfig {
            name: "Shop".into(),
            database: path.display().to_string(),
            ..ConnectionConfig::new(Dialect::Sqlite)
        };
        let setup = config.clone();
        block(async move {
            let driver = connect(&setup, None).await.unwrap();
            for sql in [
                "create table people (id integer primary key, name text not null, city text)",
                "insert into people values (1, 'Ana', 'Lima'), (2, 'Luis', null), (3, 'Eva', '')",
                "create table pets (id integer primary key, name text)",
                "create table log (line text)",
            ] {
                driver.query(sql, 1).await.unwrap();
            }
        });
        let store = ConnectionStore::new(folder.path().join("connections.json"));
        store
            .save(&[ConnectionConfig {
                safe_mode,
                ..config
            }])
            .unwrap();

        cx.executor().allow_parking();
        let app = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::actions::init(cx);
            crate::theme::apply(None, cx);
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let result = slot.clone();
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                let app = cx.new(|cx| AppView::new(store, window, cx));
                *slot.borrow_mut() = Some(app.clone());
                app
            })
            .detach();
            result
        });
        cx.run_until_parked();
        let app = app.borrow_mut().take().unwrap();
        let window = cx.windows()[0];
        let mut harness = Self {
            folder,
            window,
            app,
            cx: cx.clone(),
        };
        // The connection is the first item, so the keyboard is sufficient to open it.
        harness.keys("tab tab enter");
        harness.connected();
        harness
    }

    fn connected(&mut self) {
        self.wait("the workspace", |app, cx| {
            let workspace = app.read(cx).workspace();
            workspace.is_some_and(|workspace| !workspace.read(cx).objects().is_empty())
        });
    }

    fn wait(&mut self, what: &str, ready: impl Fn(&Entity<AppView>, &App) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            self.cx.run_until_parked();
            let app = self.app.clone();
            if self.cx.update(|cx| ready(&app, cx)) {
                return;
            }
            assert!(Instant::now() < end, "{what} did not appear in 10 seconds");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn idle(&mut self) {
        self.wait("the result", |app, cx| {
            let workspace = app.read(cx).workspace().unwrap();
            let workspace = workspace.read(cx);
            let table = workspace.active_table();
            let query = workspace.active_query();
            table.is_none_or(|tab| tab.read(cx).is_idle())
                && query.is_none_or(|tab| tab.read(cx).is_idle())
        });
    }

    /// Clicks an element, for example `ok` or `cancel` in the open dialog.
    fn click(&mut self, id: impl Into<SharedString>) {
        let id = id.into();
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    fn has(&mut self, label: &str) -> bool {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                window.try_find_by_label(label).is_some()
            })
            .unwrap()
    }

    fn keys(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.cx
                .update_window(self.window, |_, window, cx| window.press(key, cx))
                .unwrap();
            self.cx.run_until_parked();
        }
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(self.window, text);
        self.cx.run_until_parked();
    }

    fn workspace<R>(
        &mut self,
        work: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
    ) -> R {
        let app = self.app.clone();
        let result = self.cx.update_window(self.window, |_, window, cx| {
            let workspace = app.read(cx).workspace().unwrap();
            workspace.update(cx, |workspace, cx| work(workspace, window, cx))
        });
        self.cx.run_until_parked();
        result.unwrap()
    }

    fn open(&mut self, name: &str) {
        self.workspace(|workspace, window, cx| {
            let mut objects = workspace.objects().into_iter();
            let object = objects.find(|object| object.table.name == name).unwrap();
            workspace.open_table(object, window, cx);
        });
        self.idle();
    }

    fn select(&mut self, row: usize, column: usize) {
        self.workspace(|workspace, _, cx| {
            let grid = workspace.active_table().unwrap().read(cx).grid();
            grid.update(cx, |grid, cx| grid.set_selected_cell(row, column, cx));
        });
    }

    fn focus_table(&mut self) {
        self.workspace(|workspace, window, cx| {
            let table = workspace.active_table().unwrap();
            table.update(cx, |table, cx| table.focus(window, cx));
        });
    }

    /// Does the same work as a click on the header.
    fn sort_by(&mut self, column: usize) {
        self.workspace(|workspace, window, cx| {
            let grid = workspace.active_table().unwrap().read(cx).grid();
            grid.update(cx, |grid, cx| {
                grid.delegate_mut().sort_next(column, window, cx)
            });
        });
        self.idle();
    }

    fn change_count(&mut self) -> usize {
        self.workspace(|workspace, _, cx| workspace.change_count(cx))
    }

    fn query(&mut self, sql: &str) {
        self.keys("secondary-t");
        self.workspace(|workspace, window, cx| {
            let editor = workspace.active_query().unwrap().read(cx).editor();
            editor.update(cx, |editor, cx| {
                editor.set_value(sql.to_string(), window, cx);
            });
        });
    }

    fn summaries(&mut self) -> Vec<String> {
        self.workspace(|workspace, _, cx| {
            let tab = workspace.active_query().unwrap();
            tab.read(cx).summaries()
        })
    }

    /// Reads the file through a new connection, so the result does not come from the app.
    fn stored(&self, sql: &'static str) -> Vec<Vec<Option<String>>> {
        let path = self.folder.path().join("shop.db").display().to_string();
        block(async move {
            let config = ConnectionConfig {
                database: path,
                ..ConnectionConfig::new(Dialect::Sqlite)
            };
            let driver = connect(&config, None).await.unwrap();
            let rows = driver.query(sql, 100).await.unwrap().rows;
            let text =
                |row: Vec<rowbook_core::Value>| row.iter().map(|value| value.display()).collect();
            rows.into_iter().map(text).collect()
        })
    }

    fn names(&self) -> Vec<String> {
        let rows = self.stored("select name from people order by id");
        rows.into_iter()
            .map(|row| row[0].clone().unwrap())
            .collect()
    }
}

#[gpui_kit::test]
fn changes_stay_local_until_the_user_saves_them(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");

    app.select(0, 1);
    app.keys("enter secondary-a");
    app.type_text("O'Hara");
    app.keys("enter");
    app.select(1, 1);
    app.keys("backspace");
    app.keys("secondary-i");
    app.type_text("Noa");
    app.keys("enter");
    assert_eq!(app.change_count(), 3);
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);

    app.keys("secondary-s");
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);
    app.click("ok");
    app.idle();
    assert_eq!(app.change_count(), 0);
    assert_eq!(app.names(), ["O'Hara", "Eva", "Noa"]);
}

#[gpui_kit::test]
fn an_edit_without_a_change_keeps_null(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");
    app.select(1, 2);
    app.keys("enter enter");
    assert_eq!(app.change_count(), 0);

    app.keys("enter");
    app.type_text("Quito");
    app.keys("escape");
    assert_eq!(app.change_count(), 0);

    app.keys("enter");
    app.type_text("Quito");
    app.keys("enter");
    assert_eq!(app.change_count(), 1);
    app.keys("secondary-z");
    assert_eq!(app.change_count(), 0);
    app.keys("secondary-shift-z");
    assert_eq!(app.change_count(), 1);
}

#[gpui_kit::test]
fn a_failed_save_changes_nothing_and_keeps_the_edits(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.open("people");
    app.select(0, 1);
    app.keys("enter secondary-a");
    app.type_text("Zoe");
    app.keys("enter");
    // The new row uses the primary key of a row that exists.
    app.keys("secondary-i");
    app.type_text("Noa");
    app.keys("enter");
    app.select(3, 0);
    app.keys("enter");
    app.type_text("2");
    app.keys("enter secondary-s");
    // Rowbook shows the SQL of a save also on a connection that does not ask for other SQL.
    assert!(app.has("Cancel"));
    app.click("ok");
    app.idle();
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);
    assert_eq!(app.change_count(), 2);
    let error = app.workspace(|workspace, _, cx| {
        let table = workspace.active_table().unwrap();
        table.read(cx).error().unwrap().to_string()
    });
    assert!(error.starts_with("Nothing was saved."), "{error}");
    assert!(error.to_lowercase().contains("insert into"), "{error}");

    // The error is about the changes, so it goes away with them.
    app.click("discard");
    let has_error = app.workspace(|workspace, _, cx| {
        let table = workspace.active_table().unwrap();
        table.read(cx).error().is_some()
    });
    assert!(!has_error);
}

/// Stages the name Zoe for Ana. Then another program writes the name Ada.
fn conflict(cx: &mut TestAppContext) -> Harness {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");
    app.select(0, 1);
    app.keys("enter secondary-a");
    app.type_text("Zoe");
    app.keys("enter");
    app.stored("update people set name = 'Ada' where id = 1");
    app.keys("secondary-s");
    app.click("ok");
    app.idle();
    assert_eq!(app.names(), ["Ada", "Luis", "Eva"]);
    assert_eq!(app.change_count(), 1);
    assert!(app.has("Keep editing"));
    app
}

#[gpui_kit::test]
fn a_save_does_not_replace_the_change_of_another_program(cx: &mut TestAppContext) {
    let mut app = conflict(cx);
    app.click("cancel");
    // The current value is below the change, so a discard shows it.
    app.click("discard");
    let name = app.workspace(|workspace, _, cx| {
        let table = workspace.active_table().unwrap().read(cx);
        table.grid().read(cx).delegate().text(0, 1)
    });
    assert_eq!(name.as_deref(), Some("Ada"));
    // The user saw the value of the other program, so the next save works.
    app.keys("secondary-z secondary-s");
    app.click("ok");
    app.idle();
    assert_eq!(app.names(), ["Zoe", "Luis", "Eva"]);
}

#[gpui_kit::test]
fn the_user_can_replace_the_change_of_another_program(cx: &mut TestAppContext) {
    let mut app = conflict(cx);
    app.click("ok");
    app.idle();
    assert_eq!(app.names(), ["Zoe", "Luis", "Eva"]);
    assert_eq!(app.change_count(), 0);
}

#[gpui_kit::test]
fn an_edit_keeps_line_breaks(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query("insert into people values (4, 'Ada', 'a' || char(10) || char(9) || 'b')");
    app.keys("secondary-enter");
    app.idle();
    app.open("people");
    app.select(3, 2);
    // One line cannot show this value, so it opens in the panel.
    app.keys("enter");
    assert_eq!(app.change_count(), 0);
    app.keys("escape");
    assert_eq!(app.change_count(), 0);

    // The key for the end of the text is different on macOS.
    app.keys(if cfg!(target_os = "macos") {
        "enter cmd-down"
    } else {
        "enter ctrl-end"
    });
    app.type_text("c");
    assert_eq!(app.change_count(), 1);
    app.focus_table();
    app.select(0, 0);
    assert_eq!(app.change_count(), 1);
    app.keys("secondary-s");
    app.click("ok");
    app.idle();
    let city = app.stored("select city from people where id = 4");
    assert_eq!(city, [[Some("a\n\tbc".to_string())]]);
}

#[gpui_kit::test]
fn a_range_of_rows_is_deleted_and_restored_in_one_step(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");
    app.select(0, 1);
    app.focus_table();
    app.keys("shift-down shift-down shift-up backspace");
    assert_eq!(app.change_count(), 2);
    app.keys("secondary-z");
    assert_eq!(app.change_count(), 0);

    app.keys("secondary-c");
    let copied = app.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("1\tAna\tLima\n2\tLuis\t"));
}

#[gpui_kit::test]
fn a_foreign_key_opens_its_row(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query(
        "create table visits (id integer primary key, person integer references people); \
         insert into visits values (1, 2), (2, null)",
    );
    app.keys("secondary-shift-enter");
    app.idle();
    // The list shows a new table without a command.
    app.wait("the new table", |app, cx| {
        let objects = app.read(cx).workspace().unwrap().read(cx).objects();
        objects.iter().any(|object| object.table.name == "visits")
    });
    app.open("visits");
    app.select(0, 1);
    app.focus_table();
    app.keys("secondary-enter");
    app.idle();
    let names = app.workspace(|workspace, _, cx| {
        let grid = workspace.active_table().unwrap().read(cx).grid();
        let grid = grid.read(cx).delegate();
        Vec::from_iter((0..grid.rows.len()).map(|row| grid.text(row, 1).unwrap()))
    });
    assert_eq!(names, ["Luis"]);
}

#[gpui_kit::test]
fn the_last_item_opens_again_and_a_query_does_not_run(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    // `set_value` is not an edit of the user, so it does not save the query.
    app.keys("secondary-t");
    app.type_text("update people set name = 'x'");
    app.keys("secondary-shift-k");
    let store = ConnectionStore::new(app.folder.path().join("connections.json"));
    let id = store.load().unwrap()[0].id;
    app.click(format!("connection-{id}"));
    app.connected();
    app.wait("the query", |app, cx| {
        let workspace = app.read(cx).workspace().unwrap();
        workspace.read(cx).active_query().is_some()
    });
    assert!(app.summaries().is_empty());
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);
}

#[gpui_kit::test]
fn one_undo_restores_the_discarded_changes(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");
    app.select(0, 0);
    app.keys("backspace");
    app.select(1, 0);
    app.keys("backspace");
    app.click("discard");
    assert_eq!(app.change_count(), 0);
    app.keys("secondary-z");
    assert_eq!(app.change_count(), 2);
}

#[gpui_kit::test]
fn a_read_only_connection_refuses_changes(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ReadOnly, cx);
    app.open("people");
    app.select(0, 1);
    app.keys("enter");
    app.type_text("Zoe");
    app.keys("enter backspace secondary-i");
    assert_eq!(app.change_count(), 0);

    app.query("update people set name = 'x' where id = 1");
    app.keys("secondary-enter");
    app.idle();
    assert_eq!(app.summaries(), ["Error"]);
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);
}

#[gpui_kit::test]
fn a_table_without_a_key_is_read_only(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("log");
    app.keys("secondary-i");
    assert_eq!(app.change_count(), 0);
}

#[gpui_kit::test]
fn the_editor_asks_before_it_changes_data(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.query("select * from people; update people set city = 'Oslo'; select 1");
    app.keys("secondary-shift-enter");
    app.click("cancel");
    app.idle();
    assert!(app.summaries().is_empty());

    app.keys("secondary-shift-enter");
    app.click("ok");
    app.idle();
    let summaries = app.summaries();
    assert!(summaries[0].starts_with("3 rows ·"), "{summaries:?}");
    assert!(
        summaries[1].starts_with("3 rows changed ·"),
        "{summaries:?}"
    );
    assert!(summaries[2].starts_with("1 row ·"), "{summaries:?}");
    let cities = app.stored("select distinct city from people");
    assert_eq!(cities, [[Some("Oslo".to_string())]]);
}

#[gpui_kit::test]
fn an_error_stops_the_next_statements(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query("select * from nothing; update people set name = 'x' where id = 1");
    app.keys("secondary-shift-enter");
    app.idle();
    assert_eq!(app.summaries(), ["Error"]);
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);
}

#[gpui_kit::test]
fn another_table_does_not_remove_changes(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");
    app.select(0, 0);
    app.keys("backspace");
    app.open("pets");
    assert_eq!(app.change_count(), 1);
    app.keys("ctrl-tab");
    app.idle();
    app.keys("secondary-s");
    app.click("ok");
    app.idle();
    assert_eq!(app.change_count(), 0);
    assert_eq!(app.names(), ["Luis", "Eva"]);
}

#[gpui_kit::test]
fn a_query_is_saved_without_a_command(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    let titles = |app: &mut Harness| {
        app.workspace(|workspace, _, _| {
            let queries = workspace.queries().iter();
            Vec::from_iter(queries.map(|query| query.title().to_string()))
        })
    };
    app.keys("secondary-t");
    app.type_text("select 42");
    // An empty query goes away when the user leaves it.
    app.keys("secondary-t");
    assert_eq!(titles(&mut app), ["New query", "select 42"]);
    app.open("people");
    assert_eq!(titles(&mut app), ["select 42"]);

    // A new session reads the query from the disk.
    app.keys("secondary-shift-k");
    let store = ConnectionStore::new(app.folder.path().join("connections.json"));
    let id = store.load().unwrap()[0].id;
    app.click(format!("connection-{id}"));
    app.connected();
    assert_eq!(titles(&mut app), ["select 42"]);

    app.keys("secondary-t");
    app.type_text("select 43");
    app.workspace(|workspace, window, cx| workspace.delete_active_query(window, cx));
    app.click("cancel");
    assert_eq!(titles(&mut app).len(), 2);
    app.workspace(|workspace, window, cx| workspace.delete_active_query(window, cx));
    app.click("ok");
    assert_eq!(titles(&mut app), ["select 42"]);
}

#[gpui_kit::test]
fn a_scroll_to_the_end_loads_more_rows(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query(
        "with recursive n(i) as (select 1 union all select i + 1 from n where i < 700) \
         insert into pets select i, 'pet' from n",
    );
    app.keys("secondary-enter");
    app.idle();
    app.open("pets");
    let rows = |app: &Entity<AppView>, cx: &App| {
        let workspace = app.read(cx).workspace().unwrap();
        let grid = workspace.read(cx).active_table().unwrap().read(cx).grid();
        grid.read(cx).delegate().rows.len()
    };
    app.wait("the first page", |app, cx| rows(app, cx) == 300);
    // The grid can ask for the page after the next one before the test looks at it.
    for shown in [300, 600] {
        app.workspace(|workspace, _, cx| {
            let grid = workspace.active_table().unwrap().read(cx).grid();
            grid.update(cx, |grid, cx| grid.scroll_to_row(shown - 1, cx));
        });
        app.has("pets");
        app.wait("the next page", |app, cx| rows(app, cx) > shown);
    }
    app.wait("the last page", |app, cx| rows(app, cx) == 700);
    let is_complete = app.workspace(|workspace, _, cx| {
        let grid = workspace.active_table().unwrap().read(cx).grid();
        !grid.read(cx).delegate().has_more
    });
    assert!(is_complete);
}

#[gpui_kit::test]
fn a_filter_shows_only_the_rows_that_match(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");
    app.keys("secondary-f");
    app.type_text("u");
    app.keys("enter");
    app.idle();
    let rows = app.workspace(|workspace, _, cx| {
        let grid = workspace.active_table().unwrap().read(cx).grid();
        grid.read(cx).delegate().rows.len()
    });
    assert_eq!(rows, 1);
}

#[gpui_kit::test]
fn a_click_on_a_header_sorts_the_rows(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");
    let first = |app: &mut Harness| {
        app.workspace(|workspace, _, cx| {
            let grid = workspace.active_table().unwrap().read(cx).grid();
            grid.read(cx).delegate().text(0, 1).unwrap()
        })
    };
    for expected in ["Ana", "Luis", "Ana"] {
        app.sort_by(1);
        assert_eq!(first(&mut app), expected);
    }
}

#[gpui_kit::test]
fn the_window_does_not_close_with_changes(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");
    app.select(0, 0);
    app.keys("backspace");
    let mut window = VisualTestContext::from_window(app.window, &app.cx);
    assert!(!window.simulate_close());
    assert!(app.has("Keep editing"));
    app.click("cancel");
    assert_eq!(app.change_count(), 1);

    app.keys("secondary-q");
    assert!(app.has("Keep editing"));
    app.click("cancel");

    // An open dialog has the focus, and the command to quit must still ask.
    app.keys("secondary-p");
    app.keys("secondary-q");
    assert!(app.has("Keep editing"));
    app.click("cancel");
    assert_eq!(app.change_count(), 1);

    app.keys("secondary-z");
    app.keys("secondary-w");
    assert!(app.cx.windows().is_empty());
}

#[gpui_kit::test]
fn text_in_an_open_cell_is_a_change(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ConfirmWrites, cx);
    app.open("people");
    app.select(0, 1);
    app.keys("enter");
    assert_eq!(app.change_count(), 0);
    app.type_text("Zoe");
    assert_eq!(app.change_count(), 1);
    app.keys("secondary-q");
    assert!(app.has("Keep editing"));
}

#[gpui_kit::test]
fn an_open_transaction_is_visible_and_ends_with_a_click(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query("begin; update people set name = 'x' where id = 1");
    app.keys("secondary-shift-enter");
    app.idle();
    assert!(app.has("Roll back"));
    app.keys("secondary-q");
    assert!(app.has("Keep editing"));
    app.click("cancel");
    app.click("roll-back");
    app.idle();
    assert!(!app.has("Roll back"));
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);
}

#[gpui_kit::test]
fn a_stop_also_stops_the_next_statements(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query(
        "with recursive n(i) as (select 1 union all select i + 1 from n) \
         select count(*) from n; update people set name = 'x' where id = 1",
    );
    app.keys("secondary-shift-enter");
    // A cancel before the statement starts has no effect, so try again.
    let end = Instant::now() + Duration::from_secs(10);
    while !app.workspace(|w, _, cx| w.active_query().unwrap().read(cx).is_idle()) {
        assert!(Instant::now() < end, "the statement did not stop");
        app.click("cancel-query");
        std::thread::sleep(Duration::from_millis(20));
        app.cx.run_until_parked();
    }
    let summaries = app.summaries();
    assert!(summaries.len() == 1 && summaries[0].starts_with("Stopped"));
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);
}

#[gpui_kit::test]
fn a_suggestion_of_an_agent_appears_and_does_not_run(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    let store = ConnectionStore::new(app.folder.path().join("connections.json"));
    let id = store.load().unwrap()[0].id;
    let query = SavedQuery {
        sql: "-- Agent: Clean up\ndelete from people".into(),
        ..SavedQuery::new()
    };
    store.queries(id).save(&query).unwrap();
    app.workspace(|workspace, _, cx| workspace.load_new_queries(cx));
    let titles = app.workspace(|workspace, _, _| {
        let queries = workspace.queries().iter();
        queries.map(|q| q.title().to_string()).collect::<Vec<_>>()
    });
    assert_eq!(titles, ["Agent: Clean up"]);
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);
}

#[gpui_kit::test]
fn the_keyboard_goes_to_each_cell_and_sorts(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.open("people");
    app.focus_table();
    app.keys("down right enter secondary-a");
    app.type_text("Zoe");
    app.keys("enter secondary-s");
    app.click("ok");
    app.idle();
    assert_eq!(app.names(), ["Ana", "Zoe", "Eva"]);

    // After a range, the keys go back to one cell in the same column.
    app.focus_table();
    app.keys("shift-down up enter secondary-a");
    app.type_text("Bea");
    app.keys("enter");
    assert_eq!(app.change_count(), 1);
    app.keys("secondary-z");

    app.workspace(|_, window, cx| {
        window.dispatch_action(Box::new(crate::actions::SortColumn), cx);
    });
    app.idle();
    let first = app.workspace(|workspace, _, cx| {
        let grid = workspace.active_table().unwrap().read(cx).grid();
        grid.read(cx).delegate().rows[0][1].display()
    });
    assert_eq!(first.as_deref(), Some("Ana"));
}

#[gpui_kit::test]
fn the_arrow_keys_open_a_table_from_the_search(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.keys("secondary-shift-f down down enter");
    app.idle();
    let name = app.workspace(|workspace, _, cx| {
        let table = workspace.active_table().unwrap();
        table.read(cx).object.table.name.clone()
    });
    assert_eq!(name, "people");
}

#[gpui_kit::test]
fn the_keyboard_works_after_a_disconnect(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.open("people");
    app.focus_table();
    app.keys("secondary-shift-k");
    app.wait("the list", |app, cx| app.read(cx).workspace().is_none());
    app.keys("tab tab enter");
    app.connected();
}

#[gpui_kit::test]
fn a_url_with_an_error_does_not_use_the_old_fields(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.keys("secondary-shift-k");
    app.wait("the list", |app, cx| app.read(cx).workspace().is_none());
    app.click("new-connection");
    let path = app.folder.path().join("shop.db").display().to_string();
    app.type_text(&format!("sqlite://{path}"));
    app.keys("secondary-a");
    app.type_text("hello world");
    app.click("connect");
    std::thread::sleep(Duration::from_millis(200));
    app.cx.run_until_parked();
    let view = app.app.clone();
    assert!(app.cx.update(|cx| view.read(cx).workspace().is_none()));
}

#[gpui_kit::test]
fn enter_two_times_does_not_change_a_value_with_lines(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query("update people set city = 'a' || char(10) || 'b' where id = 1");
    app.keys("secondary-enter");
    app.idle();
    app.open("people");
    app.select(0, 2);
    app.focus_table();
    app.keys("enter enter");
    assert_eq!(app.change_count(), 0);
    // The focus is in the table again.
    app.keys("left enter secondary-a");
    app.type_text("Zoe");
    app.keys("enter");
    assert_eq!(app.change_count(), 1);
}

#[gpui_kit::test]
fn quick_reloads_show_the_rows_of_the_last_one(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.open("people");
    for _ in 0..50 {
        app.workspace(|workspace, window, cx| {
            let table = workspace.active_table().unwrap();
            for id in ["1", "3", "2"] {
                let value = vec![("id".to_string(), Value::Number(id.into()))];
                table.update(cx, |table, cx| table.show_rows_with(value, window, cx));
            }
        });
        app.idle();
        let (error, names) = app.workspace(|workspace, _, cx| {
            let table = workspace.active_table().unwrap().read(cx);
            let grid = table.grid().read(cx).delegate();
            let names = grid.rows.iter().map(|row| row[1].display());
            (table.error(), names.flatten().collect::<Vec<_>>())
        });
        assert_eq!((error, names), (None, vec!["Luis".to_string()]));
    }
}

#[gpui_kit::test]
fn a_range_in_a_result_becomes_a_cell_again(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query("select id, name from people order by id");
    app.keys("secondary-enter");
    app.idle();
    app.workspace(|workspace, window, cx| {
        let grid = workspace.active_query().unwrap().read(cx).grid().unwrap();
        grid.update(cx, |grid, cx| grid.set_selected_cell(0, 1, cx));
        let focus = grid.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    });
    app.keys("shift-down secondary-c");
    let copied = |app: &mut Harness| app.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied(&mut app).as_deref(), Some("1\tAna\n2\tLuis"));
    app.keys("shift-up secondary-c");
    assert_eq!(copied(&mut app).as_deref(), Some("Ana"));
}

#[gpui_kit::test]
fn an_undo_after_another_table_restores_a_discard(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.open("people");
    app.select(0, 1);
    app.focus_table();
    app.keys("backspace");
    assert_eq!(app.change_count(), 1);
    app.click("discard");
    assert_eq!(app.change_count(), 0);
    app.open("pets");
    app.open("people");
    app.focus_table();
    app.keys("secondary-z");
    assert_eq!(app.change_count(), 1);
}

#[gpui_kit::test]
fn the_panel_does_not_write_to_another_new_row(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.open("people");
    app.focus_table();
    for name in ["first", "second"] {
        app.keys("secondary-i");
        app.type_text(name);
        app.keys("enter");
    }
    app.select(3, 1);
    app.focus_table();
    app.keys("space");
    assert!(app.has("Value"));
    app.keys("backspace");
    // The second row is now at the position of the first one, and the panel shows its value.
    let text = app.workspace(|workspace, _, cx| {
        let table = workspace.active_table().unwrap().read(cx);
        (
            table.panel_text(cx),
            table.grid().read(cx).delegate().text(3, 1),
        )
    });
    assert_eq!(text, (Some("second".into()), Some("second".into())));
}

#[gpui_kit::test]
fn an_empty_query_with_a_transaction_stays(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query("begin; update people set name = 'x' where id = 1");
    app.keys("secondary-shift-enter");
    app.idle();
    app.keys("secondary-a backspace");
    app.open("pets");
    let (queries, open) = app.workspace(|workspace, _, cx| {
        let open = workspace.has_open_transaction(cx);
        (workspace.queries().len(), open)
    });
    assert_eq!((queries, open), (1, true));
}

#[gpui_kit::test]
fn the_app_asks_before_it_stops_a_script(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query(
        "with recursive n(i) as (select 1 union all select i + 1 from n) select count(*) from n",
    );
    app.keys("secondary-enter secondary-shift-k");
    assert!(app.has("Stop"));
    app.click("ok");
    app.wait("the list", |app, cx| app.read(cx).workspace().is_none());
}

#[gpui_kit::test]
fn a_query_of_an_agent_always_asks_before_it_changes_data(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query("-- Agent: Clean up\nupdate people set name = 'x'");
    app.keys("secondary-enter");
    assert!(app.summaries().is_empty());
    app.click("cancel");
    assert_eq!(app.names(), ["Ana", "Luis", "Eva"]);

    // A function can change data also in a SELECT. A read of a table does not ask.
    app.query("-- Agent: Archive\nselect archive_report()");
    app.keys("secondary-enter");
    assert!(app.summaries().is_empty());
    app.click("cancel");
    app.query("-- Agent: Names\nselect name from people");
    app.keys("secondary-enter");
    app.idle();
    assert_eq!(app.summaries().len(), 1);
}

/// The user connects without a database, chooses one, writes a query, and changes to another one.
#[gpui_kit::test]
fn a_query_runs_in_the_database_that_the_user_chose(cx: &mut TestAppContext) {
    let Ok(url) = std::env::var("ROWBOOK_TEST_MYSQL") else {
        eprintln!("ROWBOOK_TEST_MYSQL is not set. The test did not run.");
        return;
    };
    let (mut config, password) = ConnectionConfig::from_url(&url).unwrap();
    config.database.clear();
    let id = config.id;
    let [first, second] = ["a", "b"].map(|name| format!("{name}_{}", id.simple()));
    let run = |sql: Vec<String>| {
        let (config, password) = (config.clone(), password.clone());
        block(async move {
            let driver = connect(&config, password.as_deref()).await.unwrap();
            for sql in sql {
                driver.query(&sql, 1).await.unwrap();
            }
        });
    };
    let setup = |name: &String| {
        [
            format!("create database {name}"),
            format!("create table {name}.items (id int primary key, name text)"),
            format!("insert into {name}.items values (1, '{name}')"),
        ]
    };
    run([&first, &second].into_iter().flat_map(setup).collect());

    let mut app = Harness::new(SafeMode::Off, cx);
    let view = app.app.clone();
    let start = |app: &mut Harness, last: Option<String>| {
        let (config, password) = (config.clone(), password.clone());
        let session = block(Session::open(config, password, last)).ok().unwrap();
        app.cx
            .update_window(app.window, |_, window, cx| {
                view.update(cx, |view, cx| view.open_workspace(session, window, cx));
            })
            .unwrap();
    };
    start(&mut app, None);
    app.wait("the databases", |app, cx| {
        let workspace = app.read(cx).workspace().unwrap();
        !workspace.read(cx).session().databases.is_empty()
    });
    // A list with the tables of all databases looks as if one is open.
    assert!(app.workspace(|workspace, _, _| workspace.objects().is_empty()));
    assert!(!app.has("New query"));

    let choose = |app: &mut Harness, name: &str| {
        app.keys("secondary-k");
        app.type_text(name);
        app.keys("enter");
        let name = name.to_string();
        app.wait("the tables", move |app, cx| {
            let workspace = app.read(cx).workspace().unwrap();
            let workspace = workspace.read(cx);
            workspace.session().config.database == name && !workspace.objects().is_empty()
        });
    };
    choose(&mut app, &first);
    app.keys("secondary-t");
    app.type_text("select name from items");
    // Escape closes the suggestions.
    app.keys("escape secondary-enter");
    app.idle();
    let value = |app: &mut Harness| {
        app.workspace(|workspace, _, cx| {
            let tab = workspace.active_query().unwrap();
            let grid = tab.read(cx).grid().unwrap();
            grid.read(cx).delegate().text(0, 0)
        })
    };
    assert_eq!(value(&mut app).as_deref(), Some(first.as_str()));

    // The same query stays open, and it uses the new database.
    choose(&mut app, &second);
    app.workspace(|workspace, window, cx| {
        let query = workspace.active_query().unwrap();
        query.update(cx, |query, cx| query.focus(window, cx));
    });
    app.keys("secondary-enter");
    app.idle();
    assert_eq!(value(&mut app).as_deref(), Some(second.as_str()));

    // A change that is not saved stays until the user decides.
    app.open("items");
    app.select(0, 1);
    app.focus_table();
    app.keys("backspace");
    app.workspace(|workspace, window, cx| workspace.switch_database(first.clone(), window, cx));
    // The review opens before the other database does. It must not stay open.
    app.keys("secondary-s");
    app.wait("the question", |app, cx| {
        app.read(cx).workspace().unwrap().read(cx).is_ready()
    });
    app.click("cancel");
    assert_eq!(app.change_count(), 1);
    let has_dialog = app
        .cx
        .update_window(app.window, |_, window, cx| window.has_active_dialog(cx));
    assert!(!has_dialog.unwrap());

    // The next start opens the last database.
    let store = ConnectionStore::new(app.folder.path().join("connections.json"));
    let last = store.queries(id).last_database();
    assert_eq!(last.as_ref(), Some(&second));
    start(&mut app, last);
    let name = app.workspace(|workspace, _, _| workspace.session().config.database.clone());
    assert_eq!(name, second);
    run([&first, &second]
        .map(|name| format!("drop database {name}"))
        .into());
}

/// `USE` in a query must not make the app show one database and write to another.
#[gpui_kit::test]
fn a_query_shows_the_database_that_use_opened(cx: &mut TestAppContext) {
    let Ok(url) = std::env::var("ROWBOOK_TEST_MYSQL") else {
        eprintln!("ROWBOOK_TEST_MYSQL is not set. The test did not run.");
        return;
    };
    let (mut config, password) = ConnectionConfig::from_url(&url).unwrap();
    config.safe_mode = SafeMode::ConfirmWrites;
    let other = "information_schema";
    let mut app = Harness::new(SafeMode::Off, cx);
    let view = app.app.clone();
    let session = block(Session::open(config, password, None)).ok().unwrap();
    app.cx
        .update_window(app.window, |_, window, cx| {
            view.update(cx, |view, cx| view.open_workspace(session, window, cx));
        })
        .unwrap();
    // No question appears, because `USE` changes no data.
    app.query(&format!("use {other}"));
    app.keys("secondary-enter");
    app.idle();
    let used = app.workspace(|workspace, _, cx| {
        let query = workspace.active_query().unwrap();
        query.read(cx).other_database()
    });
    assert_eq!(used.as_deref(), Some(other));
}

#[gpui_kit::test]
fn a_table_from_the_list_shows_all_rows_after_a_link(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.open("people");
    let link = vec![("id".to_string(), rowbook_core::Value::Number("2".into()))];
    app.workspace(|workspace, window, cx| {
        let table = workspace.active_table().unwrap();
        table.update(cx, |table, cx| table.show_rows_with(link, window, cx));
    });
    app.idle();
    let rows = |app: &mut Harness| {
        app.workspace(|workspace, _, cx| {
            let grid = workspace.active_table().unwrap().read(cx).grid();
            grid.read(cx).delegate().rows.len()
        })
    };
    assert_eq!(rows(&mut app), 1);
    app.keys("secondary-p");
    app.type_text("people");
    app.keys("enter");
    app.idle();
    assert_eq!(rows(&mut app), 3);
}

#[gpui_kit::test]
fn tab_keeps_the_text_and_goes_to_the_next_cell(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.open("people");
    app.select(0, 1);
    app.focus_table();
    app.keys("enter");
    app.type_text("Ada");
    app.keys("tab");
    assert_eq!(app.change_count(), 1);
    let selection = app.workspace(|workspace, _, cx| {
        let grid = workspace.active_table().unwrap().read(cx).grid();
        grid.read(cx).selection()
    });
    assert!(matches!(selection, TableSelection::Cell(0, 2)));
}

#[gpui_kit::test]
fn the_user_shares_a_database_with_an_agent(cx: &mut TestAppContext) {
    use rowbook_core::agents::{Agent, Agents, Status};

    let mut app = Harness::new(SafeMode::Off, cx);
    let home = tempfile::tempdir().unwrap();
    let folder = "Library/Application Support/Claude";
    std::fs::create_dir_all(home.path().join(folder)).unwrap();
    std::fs::create_dir_all(home.path().join(".config/Claude")).unwrap();
    let agents = Agents::new(
        home.path(),
        "/Applications/Rowbook.app/Contents/MacOS/rowbook",
    );
    let store = rowbook_core::ConnectionStore::new(home.path().join("connections.json"));
    let config = ConnectionConfig::new(rowbook_core::Dialect::Sqlite);
    let id = config.id;
    store.save(&[config]).unwrap();
    app.cx
        .update_window(app.window, |_, window, cx| {
            crate::connect::open(store.clone(), agents.clone(), window, cx);
        })
        .unwrap();
    app.click("Claude");
    assert_eq!(agents.status(Agent::Claude), Status::Connected);
    app.click(format!("share-{id}"));
    assert!(store.load().unwrap()[0].agent_access);
    app.click(format!("share-{id}"));
    assert!(!store.load().unwrap()[0].agent_access);
    app.click("manage-connections");
    assert!(store.agents_can_manage());
    app.click("manage-connections");
    assert!(!store.agents_can_manage());
    app.click("Claude");
    assert_eq!(agents.status(Agent::Claude), Status::Disconnected);
}

#[gpui_kit::test]
fn the_user_gives_a_query_a_name(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query("select 'é';\nselect 2");
    let state = |app: &mut Harness| {
        app.workspace(|workspace, _, cx| {
            let query = workspace.active_query().unwrap();
            let sql = query.read(cx).editor().read(cx).value().to_string();
            (workspace.queries()[0].title().to_string(), sql)
        })
    };
    app.keys("secondary-p");
    app.type_text("rename");
    app.keys("enter");
    app.type_text("Late orders");
    app.keys("enter");
    let named = (
        "Late orders".into(),
        "-- Late orders\nselect 'é';\nselect 2".into(),
    );
    assert_eq!(state(&mut app), named);

    // The cursor stays in the SQL.
    app.type_text("0");
    assert_eq!(state(&mut app).1, "-- Late orders\n0select 'é';\nselect 2");
    app.keys("backspace");

    // Escape keeps the old name.
    app.keys("secondary-p");
    app.type_text("rename");
    app.keys("enter");
    app.type_text("Other");
    app.keys("escape");
    assert_eq!(state(&mut app), named);

    // The cursor is in the SQL again, and one undo removes the name.
    app.keys("secondary-z secondary-z secondary-z");
    assert_eq!(state(&mut app).1, "select 'é';\nselect 2");
}

#[gpui_kit::test]
fn the_structure_takes_the_place_of_the_rows(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.open("people");
    app.focus_table();
    app.select(0, 1);
    app.keys("enter");
    app.type_text("Zoe");
    app.keys("secondary-d");
    app.wait("the structure", |app, cx| {
        let workspace = app.read(cx).workspace().unwrap().read(cx);
        workspace.active_table().unwrap().read(cx).shows_structure()
    });
    // The change waits, and Escape shows the rows again.
    assert_eq!(app.change_count(), 1);
    app.keys("escape");
    let shows = |app: &mut Harness| {
        app.workspace(|w, _, cx| w.active_table().unwrap().read(cx).shows_structure())
    };
    assert!(!shows(&mut app));
    app.keys("secondary-z");
    assert_eq!(app.change_count(), 0);
}

#[gpui_kit::test]
fn an_export_writes_all_the_rows(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ReadOnly, cx);
    let folder = tempfile::tempdir().unwrap();
    let export = |app: &mut Harness, command: &str, suggested: &str| {
        let path = folder.path().join(suggested);
        app.keys("secondary-p");
        app.type_text(command);
        app.keys("enter");
        let mut name = String::new();
        let asked = app.cx.did_prompt_for_new_path();
        assert!(asked, "{command} did not ask for a file");
        app.cx.simulate_new_path_selection(|_| Some(path.clone()));
        app.wait("the file", |app, cx| {
            let workspace = app.read(cx).workspace().unwrap().read(cx);
            path.exists() && !workspace.works_with_a_file()
        });
        use std::io::Read as _;
        let mut file = std::fs::File::open(&path).unwrap();
        file.read_to_string(&mut name).unwrap();
        name
    };
    app.open("people");
    let csv = export(&mut app, "export as csv", "people.csv");
    assert_eq!(csv, "id,name,city\n1,Ana,Lima\n2,Luis,\n3,Eva,\"\"\n");
    app.sort_by(1);
    let sql = export(&mut app, "export as sql", "people.sql");
    assert!(sql.starts_with("INSERT INTO \"people\" (\"id\", \"name\", \"city\") VALUES\n(1,"));

    // The screen has only the first rows, but the file has all of them.
    app.query(
        "with recursive n as (select 1 as i union all select i + 1 from n where i < 12345) \
         select i from n",
    );
    app.keys("secondary-enter");
    app.idle();
    let json = export(&mut app, "export as json", "numbers.json");
    assert_eq!(json.matches("\"i\": ").count(), 12345);
    assert!(json.ends_with("\"i\": 12345\n  }\n]\n"));

    // An export must not run a function again, because the function can change data.
    app.query(
        "with recursive n(i) as (select 1 union all select i + 1 from n where i < 12345) \
         select i from n",
    );
    app.keys("secondary-enter");
    app.idle();
    app.keys("secondary-p");
    app.type_text("export as json");
    app.keys("enter");
    assert!(!app.cx.did_prompt_for_new_path());
}

#[gpui_kit::test]
fn the_history_opens_a_query_but_does_not_run_it(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    app.query("select name from people");
    app.keys("secondary-enter");
    app.idle();
    // The user writes other text in the same query. The first text is only in the history.
    app.workspace(|workspace, window, cx| {
        let editor = workspace.active_query().unwrap().read(cx).editor();
        editor.update(cx, |editor, cx| {
            editor.set_value(
                "-- Agent: Old\ndelete from people where id = 99",
                window,
                cx,
            );
        });
    });
    app.keys("secondary-enter");
    app.click("ok");
    app.idle();
    // Without frames, the dialog does not return the focus.
    app.workspace(|workspace, window, cx| {
        let query = workspace.active_query().unwrap();
        query.update(cx, |query, cx| query.focus(window, cx));
    });
    let text = |app: &mut Harness| {
        app.workspace(|workspace, _, cx| {
            let editor = workspace.active_query().unwrap().read(cx).editor();
            editor.read(cx).value().to_string()
        })
    };
    let show = |app: &mut Harness, words: &str| {
        app.keys(if cfg!(target_os = "macos") {
            "cmd-y"
        } else {
            "ctrl-shift-y"
        });
        app.type_text(words);
        app.keys("enter");
    };
    show(&mut app, "people name");
    assert_eq!(text(&mut app), "select name from people");
    assert!(app.summaries().is_empty());
    // The SQL of an agent keeps its mark.
    show(&mut app, "delete");
    assert_eq!(
        text(&mut app),
        "-- Agent: Old\ndelete from people where id = 99"
    );
    // A query with the same text opens again.
    let count = |app: &mut Harness| app.workspace(|workspace, _, _| workspace.queries().len());
    let before = count(&mut app);
    show(&mut app, "people name");
    assert_eq!(text(&mut app), "select name from people");
    assert_eq!(count(&mut app), before);
}

impl Harness {
    /// Chooses a file in the system dialog, and waits until the app read it.
    fn import(&mut self, command: &str, path: &std::path::Path, text: &str) {
        std::fs::write(path, text).unwrap();
        self.keys("secondary-p");
        self.type_text(command);
        self.keys("enter");
        assert!(self.cx.did_prompt_for_paths(), "{command} did not ask");
        let path = path.to_path_buf();
        self.cx.simulate_path_prompt_response(|_| Some(vec![path]));
        self.cx.run_until_parked();
        self.import_ends();
    }

    fn asks(&mut self) -> bool {
        self.workspace(|_, window, cx| window.has_active_dialog(cx))
    }

    fn import_ends(&mut self) {
        self.wait("the import", |app, cx| {
            let workspace = app.read(cx).workspace().unwrap();
            !workspace.read(cx).works_with_a_file()
        });
    }
}

#[gpui_kit::test]
fn an_import_asks_before_it_changes_the_database(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::Off, cx);
    let folder = tempfile::tempdir().unwrap();
    let csv = folder.path().join("people.csv");
    let rows = "id,name,other\n7,Zoe,x\n";
    app.open("people");
    let before = app.names();

    app.import("import csv", &csv, rows);
    assert!(app.asks());
    app.click("cancel");
    assert_eq!(app.names(), before);

    app.focus_table();
    app.import("import csv", &csv, rows);
    app.click("ok");
    app.import_ends();
    app.idle();
    assert_eq!(app.names().last().unwrap(), "Zoe");

    // A file with a fault does not come to the question.
    app.focus_table();
    app.import("import csv", &csv, "id,name\n8\n");
    assert!(!app.asks());

    let sql = "CREATE TABLE cities (id INT); DELETE FROM people WHERE id = 7;";
    app.import("import a sql", &folder.path().join("dump.sql"), sql);
    assert_eq!(app.names().last().unwrap(), "Zoe");
    app.click("ok");
    app.import_ends();
    app.idle();
    assert_eq!(app.names(), before);
    app.open("cities");
}

#[gpui_kit::test]
fn a_read_only_connection_does_not_import(cx: &mut TestAppContext) {
    let mut app = Harness::new(SafeMode::ReadOnly, cx);
    app.open("people");
    for command in ["import csv", "import a sql"] {
        app.focus_table();
        app.keys("secondary-p");
        app.type_text(command);
        app.keys("enter");
        assert!(!app.cx.did_prompt_for_paths());
    }
}
