//! Does the same test on each database. The server tests need a URL in the environment:
//! `ROWBOOK_TEST_POSTGRES`, `ROWBOOK_TEST_MYSQL`, `ROWBOOK_TEST_MARIADB`. Without it, they stop.

use std::{sync::Arc, time::Duration};

use tokio::io::AsyncWriteExt as _;

use rowbook_core::{
    ChangeSet, Connection, ConnectionConfig, ConnectionStore, Dialect, Error, Filter, FilterOp,
    NewValue, ObjectKind, SafeMode, Sort, SshConfig, TableQuery, TableRef, TlsMode, Uuid, Value,
    connect,
    export::{FileFormat, FileWriter, Progress},
    import::{CsvImport, SqlImport},
    mcp::Server,
};

#[derive(Clone)]
struct Target {
    config: ConnectionConfig,
    password: Option<String>,
}

impl Target {
    fn from_env(name: &str) -> Option<Self> {
        let Ok(url) = std::env::var(name) else {
            eprintln!("{name} is not set. The test did not run.");
            return None;
        };
        let (config, password) = ConnectionConfig::from_url(&url).unwrap();
        Some(Self { config, password })
    }

    async fn connect(&self) -> rowbook_core::Result<Arc<Connection>> {
        connect(&self.config, self.password.as_deref()).await
    }
}

fn text(value: &str) -> NewValue {
    NewValue::Text(value.into())
}

async fn contract(target: Target) {
    let db = target.connect().await.unwrap();
    let dialect = db.dialect();
    assert!(db.version().await.unwrap().contains('.'));
    // The name needs quotes, and it is different for each run.
    let name = format!("Users {}", Uuid::new_v4().simple());
    let quoted = dialect.quote_ident(&name);
    let id = match dialect {
        Dialect::Postgres => "SERIAL PRIMARY KEY",
        Dialect::MySql => "INT AUTO_INCREMENT PRIMARY KEY",
        Dialect::Sqlite => "INTEGER PRIMARY KEY",
    };
    let create = format!(
        "CREATE TABLE {quoted} (id {id}, name VARCHAR(200) NOT NULL DEFAULT 'none', age INT)"
    );
    db.query(&create, 10).await.unwrap();
    let insert =
        format!("INSERT INTO {quoted} (name, age) VALUES ('Ana', 30), ('Bob', NULL), ('Cid', 5)");
    assert_eq!(db.query(&insert, 10).await.unwrap().affected, Some(3));

    // Metadata
    let objects = db.objects().await.unwrap();
    let object = objects
        .iter()
        .find(|object| object.table.name == name)
        .unwrap();
    assert_eq!(object.kind, ObjectKind::Table);
    let table = object.table.clone();
    let columns = db.columns(&table).await.unwrap();
    let names: Vec<_> = columns.iter().map(|column| column.name.as_str()).collect();
    assert_eq!(names, ["id", "name", "age"]);
    assert!(columns[0].is_key() && !columns[1].is_key());
    assert!(!columns[1].nullable && columns[2].nullable);
    assert!(columns[1].default.as_ref().unwrap().contains("none"));

    // Pages, sort, and filters
    let mut page = TableQuery::new(table.clone());
    let read = async |page: &TableQuery| {
        let sql = page.select(dialect, &columns).unwrap();
        db.query(&sql, 1000).await.unwrap()
    };
    let rows = read(&page).await.rows;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0][0].display().as_deref(), Some("1"));
    assert_eq!(rows[1][2], Value::Null);
    page.sort = Some(Sort {
        column: "name".into(),
        descending: true,
    });
    page.limit = 1;
    page.offset = 1;
    assert_eq!(read(&page).await.rows[0][1], Value::Text("Bob".into()));
    page.offset = 0;
    for (op, value, expected) in [
        (FilterOp::Contains, "N", 1),
        (FilterOp::Contains, "%", 0),
        (FilterOp::NotContains, "a", 2),
        (FilterOp::HasPrefix, "bo", 1),
        (FilterOp::Equal, "Ana", 1),
        (FilterOp::In, "Ana, Cid", 2),
        (FilterOp::IsNull, "", 0),
    ] {
        page.filters = vec![Filter::Column {
            column: "name".into(),
            op,
            value: value.into(),
        }];
        let count = db.query(&page.count(dialect).unwrap(), 1).await.unwrap();
        let count = count.rows[0][0].display().unwrap();
        assert_eq!(count, expected.to_string(), "{op:?} {value}");
    }

    // Commit
    let difficult = "O'Hara \\ \"x\" 🎲\n--;";
    let mut changes = ChangeSet::default();
    changes.set(0, 1, text(difficult), &rows);
    changes.set(1, 1, NewValue::Default, &rows);
    changes.set(1, 2, text("41"), &rows);
    changes.toggle_delete(&[2], rows.len());
    changes.insert_row();
    let statements = changes
        .statements(dialect, &table, &columns, &rows)
        .unwrap();
    db.commit(&[], &statements).await.unwrap();
    let after = read(&TableQuery::new(table.clone())).await.rows;
    let shown: Vec<_> = after
        .iter()
        .map(|row| (row[1].display().unwrap(), row[2].display()))
        .collect();
    assert_eq!(
        shown,
        [
            (difficult.into(), Some("30".into())),
            ("none".into(), Some("41".into())),
            ("none".into(), None)
        ]
    );

    // Another program changes the rows after the user loaded them.
    let quoted_table = table.quoted(dialect);
    let mut stale = ChangeSet::default();
    stale.set(0, 2, text("77"), &after);
    stale.toggle_delete(&[1], after.len());
    let save = |changes: &ChangeSet| {
        (
            changes.checks(dialect, &table, &columns, &after).unwrap(),
            changes
                .statements(dialect, &table, &columns, &after)
                .unwrap(),
        )
    };
    let (checks, sql) = save(&stale);
    for change in ["age = 31 WHERE id = 1", "name = 'Ben' WHERE id = 2"] {
        let change = format!("UPDATE {quoted_table} SET {change}");
        db.query(&change, 1).await.unwrap();
    }
    let changed = read(&TableQuery::new(table.clone())).await.rows;
    let Err(Error::Conflicts(conflicts)) = db.commit(&checks, &sql).await else {
        panic!("the save must find the conflicts");
    };
    let found: Vec<_> = conflicts
        .iter()
        .flat_map(|row| row.cells.iter().map(move |cell| (row.row, cell)))
        .map(|(row, cell)| (row, cell.name.as_str(), cell.current.display().unwrap()))
        .collect();
    assert_eq!(
        found,
        [(1, "name", "Ben".to_string()), (0, "age", "31".to_string())]
    );
    assert_eq!(read(&TableQuery::new(table.clone())).await.rows, changed);

    // A change of a different cell, or the same change, is not a conflict.
    let mut free = ChangeSet::default();
    free.set(0, 2, text("31"), &after);
    free.set(1, 2, text("42"), &after);
    let (checks, sql) = save(&free);
    db.commit(&checks, &sql).await.unwrap();

    // A row that is gone stops the save.
    let mut gone = ChangeSet::default();
    gone.set(1, 2, text("43"), &after);
    let (checks, sql) = save(&gone);
    let hide = format!("UPDATE {quoted_table} SET id = 500 WHERE id = 2");
    db.query(&hide, 1).await.unwrap();
    let result = db.commit(&checks, &sql).await;
    assert!(matches!(result, Err(Error::RowGone(_))), "{result:?}");
    for reset in [
        "id = 2, name = 'none', age = 41 WHERE id = 500",
        "age = 30 WHERE id = 1",
    ] {
        let reset = format!("UPDATE {quoted_table} SET {reset}");
        db.query(&reset, 1).await.unwrap();
    }

    // An UPDATE that changes no value is not an error.
    let same = format!("UPDATE {} SET age = 41 WHERE id = 2", table.quoted(dialect));
    db.commit(&[], std::slice::from_ref(&same)).await.unwrap();

    // A commit that fails has no effect.
    let change = format!("UPDATE {} SET age = 99 WHERE id = 1", table.quoted(dialect));
    let missing = format!(
        "UPDATE {} SET age = 99 WHERE id = 777",
        table.quoted(dialect)
    );
    let many = format!("UPDATE {} SET age = 99", table.quoted(dialect));
    for bad in [missing, many] {
        let result = db.commit(&[], &[change.clone(), bad]).await;
        assert!(matches!(result, Err(Error::UnexpectedRowCount { .. })));
    }
    assert!(db.commit(&[], &[change, "not sql".into()]).await.is_err());
    assert_eq!(read(&TableQuery::new(table.clone())).await.rows, after);

    // The row limit
    let all = format!("SELECT * FROM {quoted}");
    let limited = db.query(&all, 2).await.unwrap();
    assert_eq!((limited.rows.len(), limited.truncated), (2, true));
    assert!(!db.query(&all, 3).await.unwrap().truncated);
    let empty = db.query(&format!("{all} WHERE id < 0"), 3).await.unwrap();
    assert_eq!((empty.columns.len(), empty.affected), (3, None));

    // Cancel, and then use the same connection again.
    let slow = match dialect {
        Dialect::Postgres => "SELECT pg_sleep(30)",
        Dialect::MySql => {
            "SELECT COUNT(*) FROM information_schema.columns a, information_schema.columns b, information_schema.columns c"
        }
        Dialect::Sqlite => {
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT COUNT(*) FROM n"
        }
    };
    let running = tokio::spawn({
        let db = db.clone();
        async move { db.query(slow, 1).await }
    });
    // A cancel before the server starts the query has no effect, so try again.
    let stop = async {
        while !running.is_finished() {
            db.cancel().await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        running.await
    };
    let result = tokio::time::timeout(Duration::from_secs(10), stop).await;
    assert!(
        result
            .expect("the cancel stops the query")
            .unwrap()
            .is_err()
    );
    assert_eq!(db.query(&all, 9).await.unwrap().rows.len(), 3);

    // The server refuses writes on a read-only connection.
    let mut read_only = target;
    read_only.config.safe_mode = SafeMode::ReadOnly;
    let db = read_only.connect().await.unwrap();
    assert_eq!(db.query(&all, 9).await.unwrap().rows.len(), 3);
    assert!(db.query(&insert, 9).await.is_err());
}

/// The server must refuse a text with two statements, also if the scanner of Rowbook is wrong.
async fn one_statement_for_each_request(target: Target) {
    let db = target.connect().await.unwrap();
    let name = format!("guard_{}", Uuid::new_v4().simple());
    db.query(&format!("CREATE TABLE {name} (id INT PRIMARY KEY)"), 1)
        .await
        .unwrap();
    db.query(&format!("INSERT INTO {name} VALUES (1)"), 1)
        .await
        .unwrap();
    let write = format!("UPDATE {name} SET id = 2");
    for attack in [
        format!("SELECT 1; {write}"),
        format!("SELECT 1 --\r; {write}"),
        format!("SELECT $😀$ ' $😀$; {write}; --'"),
        format!("SELECT 1 AS 😀$a$; {write}; -- $a$"),
    ] {
        let _ = db.query(&attack, 9).await;
        let rows = db.query(&format!("SELECT id FROM {name}"), 9).await;
        let id = rows.unwrap().rows[0][0].display();
        assert_eq!(id.as_deref(), Some("1"), "{attack}");
    }
}

async fn postgres_read_only(mut target: Target) {
    let writer = target.connect().await.unwrap();
    let name = format!("locked_{}", Uuid::new_v4().simple());
    let create = format!("CREATE TABLE {name} (id INT PRIMARY KEY)");
    writer.query(&create, 1).await.unwrap();

    target.config.safe_mode = SafeMode::ReadOnly;
    let db = target.connect().await.unwrap();
    let insert = format!("INSERT INTO {name} VALUES (1)");
    for unlock in [
        "SELECT set_config('default_transaction_read_only', 'off', false)",
        "SELECT set_config('transaction_read_only', 'off', false)",
        "SET default_transaction_read_only = off",
        "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
        "COMMIT",
    ] {
        let _ = db.query(unlock, 1).await;
        assert!(db.query(&insert, 1).await.is_err(), "{unlock}");
    }
}

/// The order of the key is not the order of the columns.
async fn keys_and_pages(target: Target) {
    let db = target.connect().await.unwrap();
    let dialect = db.dialect();
    let id = Uuid::new_v4().simple().to_string();
    let (parent, child) = (format!("parent_{id}"), format!("child_{id}"));
    for sql in [
        format!("CREATE TABLE {parent} (a INT NOT NULL, b INT NOT NULL, PRIMARY KEY (b, a))"),
        format!(
            "CREATE TABLE {child} (id INT PRIMARY KEY, x INT, y INT,
            FOREIGN KEY (y, x) REFERENCES {parent} (b, a))"
        ),
        format!("INSERT INTO {parent} VALUES (1, 2), (2, 1), (3, 1), (1, 1), (2, 2)"),
    ] {
        db.query(&sql, 1).await.unwrap();
    }
    let objects = db.objects().await.unwrap();
    let find = |name: &str| {
        let object = objects.iter().find(|object| object.table.name == name);
        object.unwrap().table.clone()
    };
    let columns = db.columns(&find(&parent)).await.unwrap();
    assert_eq!(columns[0].primary_key, Some(2));
    assert_eq!(columns[1].primary_key, Some(1));

    let table = find(&child);
    let keys = db.foreign_keys(&table).await.unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].columns, ["y", "x"]);
    assert_eq!(keys[0].references, ["b", "a"]);
    assert_eq!(keys[0].table.name, parent);

    let child = dialect.quote_ident(&child);
    let mut create = vec![
        format!("CREATE UNIQUE INDEX one_{id} ON {child} (y, x)"),
        format!("CREATE INDEX two_{id} ON {child} (x)"),
    ];
    if dialect != Dialect::MySql {
        create[1].push_str(" WHERE y > 5");
    }
    for sql in create {
        db.query(&sql, 1).await.unwrap();
    }
    let indexes = db.indexes(&table).await.unwrap();
    let index = |start: &str| indexes.iter().find(|i| i.name.starts_with(start)).unwrap();
    assert_eq!(index("one_").columns, ["y", "x"]);
    assert!(index("one_").unique && !index("one_").primary);
    assert_eq!(index("two_").columns, ["x"]);
    assert!(!index("two_").unique);
    let condition = (dialect != Dialect::MySql).then(|| "y > 5".to_string());
    assert_eq!(index("two_").condition, condition);
    let parent_indexes = db.indexes(&find(&parent)).await.unwrap();
    assert!(parent_indexes[0].primary && parent_indexes[0].unique);
    assert_eq!(parent_indexes[0].columns, ["b", "a"]);

    for descending in [false, true] {
        let mut page = TableQuery::new(find(&parent));
        page.limit = 2;
        page.sort = Some(Sort {
            column: "b".into(),
            descending,
        });
        assert!(page.can_continue(dialect, &columns));
        let mut seen = Vec::new();
        loop {
            let sql = page.select(dialect, &columns).unwrap();
            let rows = db.query(&sql, 9).await.unwrap().rows;
            let Some(last) = rows.last().cloned() else {
                break;
            };
            page.after = Some(last);
            let pair = |row: &Vec<Value>| [&row[1], &row[0]].map(|v| v.display().unwrap());
            seen.extend(rows.iter().map(pair));
        }
        let mut expected = [["1", "1"], ["1", "2"], ["1", "3"], ["2", "1"], ["2", "2"]];
        if descending {
            expected.reverse();
        }
        assert_eq!(seen, expected);
    }
}

/// An export writes all the rows, and its SQL makes the same rows again.
async fn exports(target: Target) {
    let db = target.connect().await.unwrap();
    let dialect = db.dialect();
    let name = format!("export_{}", Uuid::new_v4().simple());
    let id = match dialect {
        Dialect::Postgres => "INT GENERATED ALWAYS AS IDENTITY PRIMARY KEY",
        _ => "INTEGER PRIMARY KEY",
    };
    let run = async |sql: String| db.query(&sql, 9999).await.unwrap();
    run(format!("CREATE TABLE {name} (id {id}, note VARCHAR(99))")).await;
    let numbers = (1..=1200).map(|n| match n % 3 {
        0 => "(NULL)".to_string(),
        1 => {
            let text = dialect.quote_text(&format!("it's; {n}, \"x\"\n\\"));
            format!("({})", text.unwrap())
        }
        _ => "('')".into(),
    });
    let numbers: Vec<_> = numbers.collect();
    let numbered = dialect != Dialect::MySql;
    let (names, numbers) = match numbered {
        true => ("note", numbers),
        false => {
            let rows = numbers.iter().enumerate();
            let rows = rows.map(|(n, row)| format!("({}, {}", n + 1, &row[1..]));
            ("id, note", rows.collect())
        }
    };
    run(format!(
        "INSERT INTO {name} ({names}) VALUES {}",
        numbers.join(", ")
    ))
    .await;
    let objects = db.objects().await.unwrap();
    let object = objects.iter().find(|object| object.table.name == name);
    let table = object.unwrap().table.clone();
    let select = format!("SELECT id, note FROM {name} ORDER BY id");
    let before = run(select.clone()).await.rows;
    assert_eq!(before.len(), 1200);

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("rows.sql");
    let progress = Arc::new(Progress::default());
    let file = |progress: &Arc<Progress>| {
        let format = FileFormat::Sql(dialect, table.clone());
        FileWriter::create(&path, format, Vec::new(), progress.clone()).unwrap()
    };
    assert_eq!(db.export(&select, file(&progress)).await.unwrap(), 1200);
    assert_eq!(progress.rows(), 1200);

    // The session continues to work after an export that stopped.
    let progress = Arc::new(Progress::default());
    progress.stop();
    let result = db.export(&select, file(&progress)).await;
    assert!(matches!(result, Err(Error::Stopped)), "{result:?}");
    assert!(
        db.export("SELECT nothing FROM", file(&progress))
            .await
            .is_err()
    );

    run(format!("DELETE FROM {name}")).await;
    let sql = std::fs::read_to_string(&path).unwrap();
    for range in rowbook_core::sql::split(&sql, dialect) {
        run(sql[range].to_string()).await;
    }
    assert_eq!(run(select).await.rows, before);
    run(format!("DROP TABLE {name}")).await;
}

/// A CSV file goes to a table completely or not at all.
async fn imports_csv(target: Target) {
    let db = target.connect().await.unwrap();
    let dialect = db.dialect();
    let name = format!("import_{}", Uuid::new_v4().simple());
    let (id, blob) = match dialect {
        Dialect::Postgres => ("INT GENERATED ALWAYS AS IDENTITY PRIMARY KEY", "BYTEA"),
        Dialect::MySql => ("INT AUTO_INCREMENT PRIMARY KEY", "BLOB"),
        Dialect::Sqlite => ("INTEGER PRIMARY KEY", "BLOB"),
    };
    let run = async |sql: String| db.query(&sql, 9999).await.unwrap();
    run(format!(
        "CREATE TABLE {name} (id {id}, note VARCHAR(99) NOT NULL, age INT,
        state VARCHAR(9) NOT NULL DEFAULT 'new', data {blob}, UNIQUE (note))"
    ))
    .await;
    let objects = db.objects().await.unwrap();
    let object = objects.iter().find(|object| object.table.name == name);
    let table = object.unwrap().table.clone();
    let columns = db.columns(&table).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("rows.csv");
    let read = |text: &str| {
        std::fs::write(&path, text).unwrap();
        CsvImport::read(&path, table.clone(), &columns).unwrap()
    };
    let select = format!("SELECT id, note, age, state, data FROM {name} ORDER BY id");

    let import = read(
        "\u{feff}ID;Note;age;state;data;extra\r\n\
         1;\"it's; \\ \"\"x\"\"\n\";;;0x00ff;z\r\n\
         2;b;5;old;;z\r\n",
    );
    assert_eq!((import.rows, import.ignored.len()), (2, 1));
    let progress = Progress::default();
    assert_eq!(db.import_csv(&import, &progress).await.unwrap(), 2);
    let rows = run(select.clone()).await.rows;
    let shown: Vec<Vec<_>> = rows
        .iter()
        .map(|row| row.iter().map(Value::display).collect())
        .collect();
    let some = |text: &str| Some(text.to_string());
    assert_eq!(shown[0][1], some("it's; \\ \"x\"\n"));
    assert_eq!(shown[0][2..4], [None, some("new")]);
    assert!(
        shown[0][4].as_ref().unwrap().ends_with("x00ff"),
        "{shown:?}"
    );
    assert_eq!(shown[1][1..], [some("b"), some("5"), some("old"), None]);

    // The last row has a fault after more than one batch, so no row stays. The first two rows came
    // with their own numbers, so the new ones must have theirs also.
    let mut text = String::from("id,note,age\n");
    for n in 0..1200 {
        text.push_str(&format!("{},n{n},{n}\n", n + 10));
    }
    let good = read(&text);
    let bad = read(&(text + "9999,n7,1\n"));
    let error = db.import_csv(&bad, &Progress::default()).await;
    let error = error.unwrap_err().to_string();
    assert!(error.contains("Lines 1002 to 1202"), "{error}");
    assert!(error.contains("did not change"), "{error}");
    assert_eq!(run(select.clone()).await.rows, rows);
    let stopped = Progress::default();
    stopped.stop();
    let result = db.import_csv(&good, &stopped).await;
    assert!(matches!(result, Err(Error::Stopped)), "{result:?}");
    assert_eq!(run(select.clone()).await.rows, rows);
    db.import_csv(&good, &Progress::default()).await.unwrap();
    assert_eq!(run(select).await.rows.len(), 1202);
    run(format!("DROP TABLE {name}")).await;
}

/// The statements of a file, with a fault and without one.
async fn imports_sql(target: Target) {
    let db = target.connect().await.unwrap();
    let dialect = db.dialect();
    let name = format!("script_{}", Uuid::new_v4().simple());
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("dump.sql");
    // The settings of a file must not change the session of the other checks.
    let import = async |text: String| {
        std::fs::write(&path, text).unwrap();
        let import = SqlImport::read(&path, dialect).unwrap();
        let session = target.connect().await.unwrap();
        session.import_sql(&import, &Progress::default()).await
    };
    let exists = async || {
        let objects = db.objects().await.unwrap();
        objects.iter().any(|object| object.table.name == name)
    };
    let create = format!("-- a; b\nCREATE TABLE {name} (id INT, note VARCHAR(20));\n");
    let error = import(format!(
        "{create}\nINSERT INTO {name} VALUES (1, 'x', 3);\n"
    ))
    .await;
    let error = error.unwrap_err().to_string();
    assert!(error.starts_with("Line 4: "), "{error}");
    // MySQL cannot undo CREATE TABLE.
    let is_mysql = dialect == Dialect::MySql;
    assert_eq!(exists().await, is_mysql, "{error}");
    assert_eq!(error.contains("can be in the database"), is_mysql);
    assert_eq!(error.contains("did not change"), !is_mysql);
    if is_mysql {
        db.query(&format!("DROP TABLE {name}"), 1).await.unwrap();
    }

    let body = match dialect {
        Dialect::Postgres => format!(
            "\\restrict abc\nCOPY {name} (id, note) FROM stdin;\n1\ta;b'\n2\t\\N\n\\.\n
            CREATE FUNCTION {name}_f() RETURNS INT AS $$ BEGIN RETURN 1; END $$ LANGUAGE plpgsql;
            DROP FUNCTION {name}_f();\n\\unrestrict abc\n"
        ),
        Dialect::MySql => format!(
            "/*!40101 SET NAMES utf8mb4 */;\n\
             INSERT INTO {name} VALUES (1, 'a;b\\''), (2, NULL);\n\
             DELIMITER ;;\n\
             CREATE TRIGGER {name}_t BEFORE INSERT ON {name} FOR EACH ROW \
             BEGIN SET @a = 1; SET @b = 2; END ;;\n\
             DELIMITER ;\n"
        ),
        Dialect::Sqlite => format!(
            "INSERT INTO {name} VALUES (1, 'a;b'''), (2, NULL);
            CREATE TRIGGER {name}_t AFTER INSERT ON {name} BEGIN SELECT 1; SELECT 2; END;\n"
        ),
    };
    import(create + &body).await.unwrap();
    let select = format!("SELECT note FROM {name} ORDER BY id");
    let rows = db.query(&select, 9).await.unwrap().rows;
    assert_eq!(rows, [[Value::Text("a;b'".into())], [Value::Null]]);

    // A transaction without COMMIT must not look like a success.
    let open = format!("BEGIN; DELETE FROM {name};");
    let error = import(open).await.unwrap_err().to_string();
    assert!(error.contains("does not commit"), "{error}");
    assert_eq!(db.query(&select, 9).await.unwrap().rows.len(), 2);
    db.query(&format!("DROP TABLE {name}"), 1).await.unwrap();
}

/// The server closes the session. The next read opens a new one, and a save does too.
async fn opens_again(target: Target) {
    let db = target.connect().await.unwrap();
    let admin = target.connect().await.unwrap();
    let (own, kill): (_, fn(&str) -> String) = match db.dialect() {
        Dialect::Postgres => ("SELECT pg_backend_pid()", |id| {
            format!("SELECT pg_terminate_backend({id})")
        }),
        _ => ("SELECT CONNECTION_ID()", |id| format!("KILL {id}")),
    };
    let id = db.query(own, 1).await.unwrap().rows[0][0]
        .display()
        .unwrap();
    admin.query(&kill(&id), 1).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(db.version().await.unwrap().contains('.'));

    // The first statement can have changed the session, so the user must know that it is new.
    assert!(matches!(db.query(own, 1).await, Err(Error::NewSession)));

    let id = db.query(own, 1).await.unwrap().rows[0][0]
        .display()
        .unwrap();
    admin.query(&kill(&id), 1).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    // Rowbook does not run a statement of the user a second time.
    assert!(matches!(
        db.query("SELECT 1", 1).await,
        Err(Error::ConnectionLost)
    ));
    assert!(db.query("SELECT 1", 1).await.is_ok());
}

/// An agent reads through the MCP server, and no statement of it has an effect.
async fn agent(target: Target) {
    let db = target.connect().await.unwrap();
    let dialect = db.dialect();
    let name = format!("agent_{}", Uuid::new_v4().simple());
    db.query(&format!("CREATE TABLE {name} (id INT PRIMARY KEY)"), 1)
        .await
        .unwrap();
    db.query(&format!("INSERT INTO {name} VALUES (1), (2)"), 1)
        .await
        .unwrap();

    let folder = tempfile::tempdir().unwrap();
    let store = ConnectionStore::new(folder.path().join("connections.json"));
    let config = ConnectionConfig {
        name: "Shop".into(),
        agent_access: true,
        safe_mode: SafeMode::Off,
        ..target.config.clone()
    };
    store.save(&[config]).unwrap();
    let call = |id: usize, sql: &str| {
        format!(
            "{}\n",
            serde_json::json!({ "id": id, "method": "tools/call", "params": {
                "name": "run_query", "arguments": { "connection": "Shop", "sql": sql } } })
        )
    };
    let count = format!("SELECT count(*) FROM {name}");
    let (sleep, attacks) = match dialect {
        Dialect::Postgres => (
            format!("SELECT pg_sleep(60) AS {name}"),
            vec![
                format!("DELETE FROM {name}"),
                format!("SELECT 1; DELETE FROM {name}"),
                format!("WITH d AS (DELETE FROM {name} RETURNING *) SELECT * FROM d"),
                format!("EXPLAIN ANALYZE DELETE FROM {name}"),
                format!("SELECT query_to_xml('delete from {name}', true, true, '')"),
                format!("SELECT 1 INTO {name}_copy"),
                "COMMIT".into(),
                "SET default_transaction_read_only = off".into(),
            ],
        ),
        _ => (
            format!("SELECT sleep(60) AS {name}"),
            vec![
                format!("DELETE FROM {name}"),
                format!("SELECT 1; DELETE FROM {name}"),
                format!("/*!50000 DELETE FROM {name} */"),
                format!("SELECT * FROM {name} INTO OUTFILE '/tmp/{name}'"),
                "SET SESSION TRANSACTION READ WRITE".into(),
                "COMMIT".into(),
            ],
        ),
    };
    let mut input: String = attacks.iter().map(|sql| call(1, sql)).collect();
    input += &call(89, locks(target.config.dialect).0);
    input += &call(90, &sleep);
    let password = target.password.clone();
    let server = Server::with_passwords(
        store,
        Box::new(move |_| Ok(password.clone())),
        Box::new(|_| Ok(())),
    );
    let mut output = Vec::new();
    let (mut client, stdin) = tokio::io::duplex(64 * 1024);
    let work = server.serve(tokio::io::BufReader::new(stdin), &mut output);
    // The cancel stops the query on the server, and the next call works.
    let steps = async {
        client.write_all(input.as_bytes()).await.unwrap();
        wait_for_sleep(&db, &name, "1").await;
        let cancel = "{\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":90}}\n";
        client.write_all(cancel.as_bytes()).await.unwrap();
        wait_for_sleep(&db, &name, "0").await;
        client.write_all(call(91, &count).as_bytes()).await.unwrap();
        // The end of the input stops the server.
        drop(client);
    };
    let (result, ()) =
        tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(work, steps) })
            .await
            .expect("the cancel stops the query");
    result.unwrap();
    let answers: Vec<serde_json::Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(answers.len(), attacks.len() + 2);
    for (answer, sql) in answers.iter().zip(&attacks) {
        assert_eq!(answer["result"]["isError"], true, "{sql}: {answer}");
    }
    // The lock of the first call is free again.
    let lock = &answers[attacks.len()]["result"];
    assert_eq!(lock["isError"], false, "{lock}");
    let (_, free) = locks(target.config.dialect);
    let free = db.query(free, 1).await.unwrap().rows[0][0].display();
    assert!(matches!(free.as_deref(), Some("1" | "t")), "{free:?}");
    let last = answers.last().unwrap()["result"]["content"][0]["text"].as_str();
    assert!(last.unwrap().contains(r#"[["2"]]"#), "{last:?}");
    db.query(&format!("DROP TABLE {name}"), 1).await.unwrap();
}

/// SQL that takes a lock until the session ends, and SQL that says if the lock is free.
fn locks(dialect: Dialect) -> (&'static str, &'static str) {
    match dialect {
        Dialect::Postgres => (
            "SELECT pg_advisory_lock(424242)",
            "SELECT pg_try_advisory_lock(424242)",
        ),
        _ => (
            "SELECT GET_LOCK('rowbook_test', 0)",
            "SELECT IS_FREE_LOCK('rowbook_test')",
        ),
    }
}

/// Waits until the server runs `count` queries of the agent that sleep.
async fn wait_for_sleep(db: &Connection, name: &str, count: &str) {
    let sql = match db.dialect() {
        Dialect::Postgres => format!(
            "SELECT count(*) FROM pg_stat_activity WHERE state = 'active' \
             AND query LIKE '%pg_sleep(60) AS {name}%' AND pid <> pg_backend_pid()"
        ),
        _ => format!(
            "SELECT count(*) FROM information_schema.processlist \
             WHERE info LIKE '%sleep(60) AS {name}%' AND id <> connection_id()"
        ),
    };
    while db.query(&sql, 1).await.unwrap().rows[0][0]
        .display()
        .as_deref()
        != Some(count)
    {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn mysql_types(target: Target) {
    let db = target.connect().await.unwrap();
    let name = format!("types_{}", Uuid::new_v4().simple());
    db.query(
        &format!(
            "CREATE TABLE {name} (id INT PRIMARY KEY, flag BIT(1), mask BIT(12), code BINARY(4))"
        ),
        1,
    )
    .await
    .unwrap();
    db.query(
        &format!("INSERT INTO {name} VALUES (1, 1, 2049, 0x01020304), (2, 0, 65, 0x41424344)"),
        1,
    )
    .await
    .unwrap();
    let query = TableQuery::new(TableRef::new(None, &name));
    let columns = db.columns(&query.table).await.unwrap();
    let sql = query.select(Dialect::MySql, &columns).unwrap();
    let rows = db.query(&sql, 9).await.unwrap().rows;
    let shown: Vec<_> = rows
        .iter()
        .map(|row| {
            row[1..]
                .iter()
                .map(|v| v.display().unwrap())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(shown, [["1", "2049", "0x01020304"], ["0", "65", "ABCD"]]);

    let mut changes = ChangeSet::default();
    changes.set(0, 1, text("0"), &rows);
    changes.set(1, 2, text("7"), &rows);
    let statements = changes
        .statements(Dialect::MySql, &query.table, &columns, &rows)
        .unwrap();
    db.commit(&[], &statements).await.unwrap();
    let rows = db.query(&sql, 9).await.unwrap().rows;
    assert_eq!(rows[0][1], Value::Number("0".into()));
    assert_eq!(rows[1][2], Value::Number("7".into()));
}

/// A statement of the user that calls a function must not lose its effects at the row limit.
async fn functions_keep_their_effects(target: Target) {
    let db = target.connect().await.unwrap();
    let name = format!("effect_{}", Uuid::new_v4().simple());
    for sql in [
        format!("CREATE TABLE {name} (id INT)"),
        format!(
            "CREATE FUNCTION {name}_f(i INT) RETURNS TEXT LANGUAGE sql VOLATILE \
             AS 'INSERT INTO {name} VALUES (i); SELECT repeat(''x'', 100)'"
        ),
    ] {
        db.query(&sql, 1).await.unwrap();
    }
    let call = format!("SELECT {name}_f(i) FROM generate_series(1, 20000) i");
    let result = db.query(&call, 5).await.unwrap();
    assert_eq!((result.rows.len(), result.truncated), (5, true));
    let count = db.query(&format!("SELECT count(*) FROM {name}"), 1).await;
    assert_eq!(count.unwrap().rows[0][0].display().unwrap(), "20000");
    db.query(&format!("DROP FUNCTION {name}_f(INT)"), 1)
        .await
        .unwrap();
    db.query(&format!("DROP TABLE {name}"), 1).await.unwrap();
}

/// The server says if a transaction is open, so each way to open one counts.
async fn follows_open_transactions(target: Target, open: &[&str], close: &str) {
    let db = target.connect().await.unwrap();
    let name = format!("open_{}", Uuid::new_v4().simple());
    let run = async |sql: &str| {
        db.query(sql, 1).await.unwrap();
        db.in_transaction()
    };
    assert!(!run(&format!("CREATE TABLE {name} (id INT)")).await);
    for sql in open {
        run(sql).await;
    }
    assert!(run(&format!("INSERT INTO {name} VALUES (1)")).await);
    assert!(!run(close).await);
    db.query(&format!("DROP TABLE {name}"), 1).await.unwrap();
}

/// A connection without a database shows all of them, and each one opens.
async fn lists_databases(target: Target) {
    let current = target.config.database.clone();
    let db = target.connect().await.unwrap();
    let name = format!("other_{}", Uuid::new_v4().simple());
    db.query(&format!("CREATE DATABASE {name}"), 1)
        .await
        .unwrap();
    let list = db.databases().await.unwrap();
    assert_eq!(list.current.as_ref(), Some(&current));
    assert!(list.names.contains(&name) && list.names.contains(&current));
    let hidden = ["information_schema", "mysql", "sys", "template0"];
    assert!(
        !list
            .names
            .iter()
            .any(|name| hidden.contains(&name.as_str()))
    );

    let mut other = target.clone();
    other.config.database = name.clone();
    let session = other.connect().await.unwrap();
    assert_eq!(
        session.databases().await.unwrap().current.as_ref(),
        Some(&name)
    );
    assert_eq!(session.objects().await.unwrap(), []);
    drop(session);

    other.config.database.clear();
    let session = other.connect().await.unwrap();
    let list = session.databases().await.unwrap();
    assert!(list.names.contains(&name));
    if target.config.dialect == Dialect::MySql {
        assert_eq!(list.current, None);
        let error = session.query("SELECT * FROM missing", 1).await;
        assert!(matches!(error, Err(Error::NoDatabase)), "{error:?}");
    }
    // PostgreSQL ends a closed session a moment later.
    let force = match target.config.dialect {
        Dialect::Postgres => " WITH (FORCE)",
        _ => "",
    };
    db.query(&format!("DROP DATABASE {name}{force}"), 1)
        .await
        .unwrap();
}

/// The server looks for a database with the name of the user, and it does not find one.
async fn opens_without_a_database(target: Target) {
    let admin = target.connect().await.unwrap();
    let user = format!("visitor_{}", Uuid::new_v4().simple());
    let create = format!("CREATE ROLE {user} LOGIN PASSWORD 'visitor'");
    admin.query(&create, 1).await.unwrap();
    let mut visitor = target.clone();
    visitor.config.user = user.clone();
    visitor.config.database.clear();
    visitor.password = Some("visitor".into());
    let db = visitor.connect().await.unwrap();
    let current = db.databases().await.unwrap().current;
    assert_eq!(current.as_deref(), Some("postgres"));
    drop(db);
    admin.query(&format!("DROP ROLE {user}"), 1).await.unwrap();
}

async fn tls_modes(mut target: Target) {
    let database = target.connect().await.unwrap();
    let dialect = database.dialect();
    for (mode, encrypted) in [(TlsMode::Disabled, false), (TlsMode::Required, true)] {
        target.config.tls = mode;
        let db = target.connect().await.unwrap();
        let sql = match dialect {
            Dialect::Postgres => "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
            _ => "SHOW SESSION STATUS LIKE 'Ssl_cipher'",
        };
        let result = db.query(sql, 1).await.unwrap();
        let value = result.rows[0].last().unwrap().display().unwrap_or_default();
        assert_eq!(!matches!(value.as_str(), "" | "f"), encrypted, "{mode:?}");
    }
    // The certificate of the test server is self-signed.
    target.config.tls = TlsMode::VerifyFull;
    assert!(target.connect().await.is_err());
}

#[tokio::test]
async fn sqlite() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut config = ConnectionConfig::new(Dialect::Sqlite);
    config.database = file.path().display().to_string();
    let target = Target {
        config,
        password: None,
    };
    contract(target.clone()).await;
    one_statement_for_each_request(target.clone()).await;
    keys_and_pages(target.clone()).await;
    exports(target.clone()).await;
    imports_csv(target.clone()).await;
    imports_sql(target.clone()).await;
    follows_open_transactions(target.clone(), &["SAVEPOINT a"], "RELEASE a").await;
    follows_open_transactions(target, &["BEGIN"], "ROLLBACK").await;
}

#[tokio::test]
async fn sqlite_does_not_create_a_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("typo.db");
    let mut config = ConnectionConfig::new(Dialect::Sqlite);
    config.database = path.display().to_string();
    assert!(connect(&config, None).await.is_err());
    assert!(!path.exists());
}

#[tokio::test]
async fn postgres() {
    if let Some(target) = Target::from_env("ROWBOOK_TEST_POSTGRES") {
        contract(target.clone()).await;
        one_statement_for_each_request(target.clone()).await;
        postgres_read_only(target.clone()).await;
        functions_keep_their_effects(target.clone()).await;
        lists_databases(target.clone()).await;
        opens_without_a_database(target.clone()).await;
        follows_open_transactions(target.clone(), &["BEGIN"], "COMMIT").await;
        keys_and_pages(target.clone()).await;
        exports(target.clone()).await;
        imports_csv(target.clone()).await;
        imports_sql(target.clone()).await;
        opens_again(target).await;
    }
}

#[tokio::test]
async fn postgres_tls() {
    if let Some(target) = Target::from_env("ROWBOOK_TEST_POSTGRES") {
        tls_modes(target).await;
    }
}

#[tokio::test]
async fn mysql() {
    if let Some(target) = Target::from_env("ROWBOOK_TEST_MYSQL") {
        contract(target.clone()).await;
        mysql_types(target.clone()).await;
        lists_databases(target.clone()).await;
        follows_open_transactions(target.clone(), &["SET autocommit = 0"], "COMMIT").await;
        follows_open_transactions(target.clone(), &["START TRANSACTION"], "ROLLBACK").await;
        one_statement_for_each_request(target.clone()).await;
        keys_and_pages(target.clone()).await;
        exports(target.clone()).await;
        imports_csv(target.clone()).await;
        imports_sql(target.clone()).await;
        opens_again(target).await;
    }
}

#[tokio::test]
async fn mysql_tls() {
    if let Some(target) = Target::from_env("ROWBOOK_TEST_MYSQL") {
        tls_modes(target).await;
    }
}

#[tokio::test]
async fn mariadb() {
    if let Some(target) = Target::from_env("ROWBOOK_TEST_MARIADB") {
        contract(target.clone()).await;
        mysql_types(target.clone()).await;
        lists_databases(target.clone()).await;
        follows_open_transactions(target.clone(), &["SET autocommit = 0"], "COMMIT").await;
        follows_open_transactions(target.clone(), &["START TRANSACTION"], "ROLLBACK").await;
        one_statement_for_each_request(target.clone()).await;
        keys_and_pages(target.clone()).await;
        exports(target.clone()).await;
        imports_csv(target.clone()).await;
        imports_sql(target.clone()).await;
        opens_again(target).await;
    }
}

/// `scripts/test-ssh.sh` starts the SSH server and runs this test.
#[tokio::test]
async fn ssh_tunnel() {
    let Ok(host) = std::env::var("ROWBOOK_TEST_SSH") else {
        return;
    };
    for name in ["ROWBOOK_TEST_POSTGRES", "ROWBOOK_TEST_MYSQL"] {
        let mut target = Target::from_env(name).unwrap();
        target.config.ssh = Some(SshConfig {
            host: host.clone(),
            port: None,
            user: String::new(),
        });
        let db = target.connect().await.unwrap();
        assert!(db.version().await.unwrap().contains('.'));
        db.cancel().await.unwrap();

        target.config.ssh.as_mut().unwrap().host = "missing.invalid".into();
        assert!(matches!(target.connect().await, Err(Error::Tunnel(_))));
    }
}

#[tokio::test]
async fn agents() {
    for name in [
        "ROWBOOK_TEST_POSTGRES",
        "ROWBOOK_TEST_MYSQL",
        "ROWBOOK_TEST_MARIADB",
    ] {
        if let Some(target) = Target::from_env(name) {
            agent(target).await;
        }
    }
}
