//! Does the same test on each database. The server tests need a URL in the environment:
//! `TABLERO_TEST_POSTGRES`, `TABLERO_TEST_MYSQL`, `TABLERO_TEST_MARIADB`. Without it, they stop.

use std::{sync::Arc, time::Duration};

use tablero_core::{
    ChangeSet, ConnectionConfig, Dialect, Driver, Error, Filter, FilterOp, NewValue, ObjectKind,
    SafeMode, Sort, TableQuery, TlsMode, Uuid, Value, connect,
};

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

    async fn connect(&self) -> tablero_core::Result<Arc<dyn Driver>> {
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
    assert!(columns[0].primary_key && !columns[1].primary_key);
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
    changes.toggle_delete(2, rows.len());
    changes.insert_row();
    let statements = changes
        .statements(dialect, &table, &columns, &rows)
        .unwrap();
    db.commit(&statements).await.unwrap();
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

    // An UPDATE that changes no value is not an error.
    let same = format!("UPDATE {} SET age = 41 WHERE id = 2", table.quoted(dialect));
    db.commit(std::slice::from_ref(&same)).await.unwrap();

    // A commit that fails has no effect.
    let change = format!("UPDATE {} SET age = 99 WHERE id = 1", table.quoted(dialect));
    let missing = format!(
        "UPDATE {} SET age = 99 WHERE id = 777",
        table.quoted(dialect)
    );
    let many = format!("UPDATE {} SET age = 99", table.quoted(dialect));
    for bad in [missing, many] {
        let result = db.commit(&[change.clone(), bad]).await;
        assert!(matches!(result, Err(Error::UnexpectedRowCount { .. })));
    }
    assert!(db.commit(&[change, "not sql".into()]).await.is_err());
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
    tokio::time::sleep(Duration::from_millis(400)).await;
    db.cancel().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(10), running).await;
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
    contract(Target {
        config,
        password: None,
    })
    .await;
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
    if let Some(target) = Target::from_env("TABLERO_TEST_POSTGRES") {
        contract(target).await;
    }
}

#[tokio::test]
async fn postgres_tls() {
    if let Some(target) = Target::from_env("TABLERO_TEST_POSTGRES") {
        tls_modes(target).await;
    }
}

#[tokio::test]
async fn mysql() {
    if let Some(target) = Target::from_env("TABLERO_TEST_MYSQL") {
        contract(target).await;
    }
}

#[tokio::test]
async fn mysql_tls() {
    if let Some(target) = Target::from_env("TABLERO_TEST_MYSQL") {
        tls_modes(target).await;
    }
}

#[tokio::test]
async fn mariadb() {
    if let Some(target) = Target::from_env("TABLERO_TEST_MARIADB") {
        contract(target).await;
    }
}
