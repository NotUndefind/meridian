use meridian_core::driver::sqlite::SqliteDriver;
use meridian_core::driver::{Driver, EXPORT_BATCH_ROWS, EXPORT_CHANNEL_CAPACITY};
use meridian_core::error::CoreError;
use meridian_core::model::{
    Assign, Change, ColumnKind, DbObject, ExportBatch, ExportSource, Filter, FilterOp, KeyPart,
    ObjectKind, PageQuery, QueryChannel, RowCount, Sort, TableRef, Value,
};
use serde_json::json;
use std::path::PathBuf;
use tempfile::TempDir;

fn table(name: &str) -> TableRef {
    TableRef {
        database: None,
        schema: Some("main".into()),
        name: name.into(),
    }
}

fn q(name: &str, offset: u64, limit: u32) -> PageQuery {
    PageQuery {
        table: table(name),
        sort: vec![],
        offset,
        limit,
        filters: vec![],
    }
}

fn names_and_kinds(objs: &[DbObject]) -> Vec<(&str, ObjectKind)> {
    objs.iter().map(|o| (o.name.as_str(), o.kind)).collect()
}

/// Crée une base SQLite temporaire, exécute `setup`, puis l'ouvre avec le driver.
fn fixture(setup: &str) -> (TempDir, SqliteDriver) {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("fixture.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(setup).unwrap();
    drop(conn);
    let drv = SqliteDriver::open(&path).unwrap();
    (dir, drv)
}

fn numbers_fixture() -> (TempDir, SqliteDriver) {
    fixture(
        "CREATE TABLE n(i INTEGER);
         WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM c WHERE i < 301)
         INSERT INTO n SELECT i FROM c;",
    )
}

#[tokio::test]
async fn open_missing_file_fails_without_creating() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("absent.db");
    assert!(matches!(
        SqliteDriver::open(&p),
        Err(CoreError::Connection(_))
    ));
    assert!(!p.exists());
}

#[tokio::test]
async fn open_non_database_file_fails() {
    let f = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(f.path(), b"pas une base").unwrap();
    let err = SqliteDriver::open(f.path()).err().unwrap();
    assert!(matches!(err, CoreError::Connection(_)));
    assert!(
        err.to_string().contains("n'est pas une base SQLite"),
        "{err}"
    );
}

#[tokio::test]
async fn objects_lists_tables_then_views() {
    let (_dir, drv) = fixture("CREATE TABLE b(x); CREATE TABLE a(x); CREATE VIEW v AS SELECT 1;");
    assert_eq!(drv.databases().await.unwrap(), vec!["main".to_string()]);
    let objs = drv.objects("main").await.unwrap();
    assert_eq!(objs[0].schema.as_deref(), Some("main"));
    assert_eq!(
        names_and_kinds(&objs[0].objects),
        vec![
            ("a", ObjectKind::Table),
            ("b", ObjectKind::Table),
            ("v", ObjectKind::View)
        ]
    );
}

#[tokio::test]
async fn objects_keeps_user_tables_starting_with_sqlite() {
    let (_dir, drv) = fixture(
        "CREATE TABLE sqliteusers(x); CREATE TABLE seq(id INTEGER PRIMARY KEY AUTOINCREMENT);
         INSERT INTO seq DEFAULT VALUES;",
    );
    let objs = drv.objects("main").await.unwrap();
    // `sqlite_sequence` (interne) reste masquée, `sqliteusers` (utilisateur) est listée.
    assert_eq!(
        names_and_kinds(&objs[0].objects),
        vec![
            ("seq", ObjectKind::Table),
            ("sqliteusers", ObjectKind::Table)
        ]
    );
}

#[tokio::test]
async fn page_maps_tricky_values() {
    let (_dir, drv) = fixture(
        "CREATE TABLE t(id INTEGER, big INTEGER, s TEXT, e TEXT, j JSON, b BLOB, ok BOOLEAN, at DATETIME);
         INSERT INTO t VALUES (1, 9007199254740993, '', NULL, '{\"a\":1}', x'00ff', 1, '2026-01-02 03:04:05');
         INSERT INTO t(id, s) VALUES (2, 'émoji 🚀');
         INSERT INTO t(id, s, j) VALUES (3, '😀', '{\"e\":\"😀\"}');",
    );
    let p = drv.page(&q("t", 0, 300)).await.unwrap();
    assert_eq!(p.columns[4].type_name, "JSON");
    let r = &p.rows[0];
    assert_eq!(r[0], Value::Int(1));
    assert_eq!(r[1], Value::Int(9007199254740993));
    assert_eq!(r[2], Value::Text("".into()));
    assert_eq!(r[3], Value::Null);
    assert_eq!(r[4], Value::Json(json!({"a":1})));
    assert_eq!(
        r[5],
        Value::Bytes {
            len: 2,
            preview_hex: "00ff".into()
        }
    );
    assert_eq!(r[6], Value::Bool(true));
    assert_eq!(r[7], Value::Timestamp("2026-01-02 03:04:05".into()));
    assert_eq!(p.rows[1][2], Value::Text("émoji 🚀".into()));
    assert_eq!(p.rows[2][2], Value::Text("😀".into()));
    assert_eq!(p.rows[2][4], Value::Json(json!({"e": "😀"})));
}

#[tokio::test]
async fn page_reports_has_more() {
    let (_dir, drv) = numbers_fixture();
    let p = drv.page(&q("n", 0, 300)).await.unwrap();
    assert_eq!(p.rows.len(), 300);
    assert!(p.has_more);
    let p2 = drv.page(&q("n", 300, 300)).await.unwrap();
    assert_eq!(p2.rows.len(), 1);
    assert!(!p2.has_more);
}

#[tokio::test]
async fn count_counts() {
    let (_dir, drv) = numbers_fixture();
    assert_eq!(
        drv.count(&table("n"), &[]).await.unwrap(),
        RowCount {
            rows: 301,
            estimated: false
        }
    );
}

fn edit_fixture() -> (TempDir, SqliteDriver) {
    fixture(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, n TEXT, k INTEGER, b BLOB);
         INSERT INTO t VALUES (1,'a50%x',1,x'00'), (2,'b',2,NULL), (3,NULL,3,NULL);
         CREATE TABLE nokey(x);
         CREATE VIEW v AS SELECT id FROM t;",
    )
}

fn flt(column: &str, op: FilterOp, value: &str) -> Filter {
    Filter {
        column: column.into(),
        op,
        value: value.into(),
        to: String::new(),
    }
}

async fn ids(drv: &SqliteDriver, filters: Vec<Filter>) -> Vec<Value> {
    let mut query = q("t", 0, 300);
    query.sort = vec![meridian_core::model::Sort {
        column: "id".into(),
        descending: false,
    }];
    query.filters = filters;
    drv.page(&query)
        .await
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r[0].clone())
        .collect()
}

fn key(id: i64) -> Vec<KeyPart> {
    vec![KeyPart {
        column: "id".into(),
        value: Value::Int(id),
    }]
}

fn set(column: &str, value: Option<&str>) -> Assign {
    Assign {
        column: column.into(),
        value: value.map(String::from),
    }
}

#[tokio::test]
async fn filters_page_and_count() {
    let (_dir, drv) = edit_fixture();
    let f = vec![flt("k", FilterOp::Ge, "2")];
    assert_eq!(
        ids(&drv, f.clone()).await,
        vec![Value::Int(2), Value::Int(3)]
    );
    assert_eq!(drv.count(&table("t"), &f).await.unwrap().rows, 2);
}

#[tokio::test]
async fn contains_matches_wildcards_literally() {
    let (_dir, drv) = edit_fixture();
    assert_eq!(
        ids(&drv, vec![flt("n", FilterOp::Contains, "0%")]).await,
        vec![Value::Int(1)]
    );
    assert!(ids(&drv, vec![flt("n", FilterOp::Contains, "_")])
        .await
        .is_empty());
}

#[tokio::test]
async fn is_null_and_in() {
    let (_dir, drv) = edit_fixture();
    assert_eq!(
        ids(&drv, vec![flt("n", FilterOp::IsNull, "")]).await,
        vec![Value::Int(3)]
    );
    assert_eq!(
        ids(&drv, vec![flt("id", FilterOp::In, "1,3")]).await,
        vec![Value::Int(1), Value::Int(3)]
    );
}

#[tokio::test]
async fn primary_key_and_editable_columns() {
    let (_dir, drv) = edit_fixture();
    assert_eq!(drv.primary_key(&table("t")).await.unwrap(), vec!["id"]);
    assert!(drv.primary_key(&table("nokey")).await.unwrap().is_empty());
    assert!(drv.primary_key(&table("v")).await.unwrap().is_empty());
    let page = drv.page(&q("t", 0, 10)).await.unwrap();
    let editable: Vec<bool> = page.columns.iter().map(|c| c.editable).collect();
    assert_eq!(editable, vec![true, true, true, false]);
}

async fn rows(drv: &SqliteDriver) -> Vec<(i64, Option<String>)> {
    let page = drv.page(&q("t", 0, 300)).await.unwrap();
    page.rows
        .iter()
        .map(|r| {
            let id = match r[0] {
                Value::Int(i) => i,
                _ => panic!("id"),
            };
            let n = match &r[1] {
                Value::Text(s) => Some(s.clone()),
                Value::Null => None,
                v => panic!("{v:?}"),
            };
            (id, n)
        })
        .collect()
}

#[tokio::test]
async fn apply_update_insert_delete_in_one_go() {
    let (_dir, drv) = edit_fixture();
    drv.apply(
        &table("t"),
        &[
            Change::Delete { key: key(3) },
            Change::Update {
                key: key(1),
                set: vec![set("n", Some("z"))],
            },
            Change::Insert {
                values: vec![set("n", Some("new")), set("k", Some("9"))],
            },
        ],
    )
    .await
    .unwrap();
    // Sans AUTOINCREMENT, SQLite réutilise l'id 3 libéré : on ne dépend pas de l'id inséré.
    let got: Vec<Option<String>> = rows(&drv).await.into_iter().map(|(_, n)| n).collect();
    assert_eq!(
        got,
        vec![Some("z".into()), Some("b".into()), Some("new".into())]
    );
}

#[tokio::test]
async fn apply_rolls_back_when_row_is_gone() {
    let (_dir, drv) = edit_fixture();
    let err = drv
        .apply(
            &table("t"),
            &[
                Change::Update {
                    key: key(1),
                    set: vec![set("n", Some("ok"))],
                },
                Change::Update {
                    key: key(99),
                    set: vec![set("n", Some("x"))],
                },
            ],
        )
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Query(_)));
    assert!(err.to_string().contains("n° 2"), "{err}");
    assert_eq!(rows(&drv).await[0], (1, Some("a50%x".into())));
}

#[tokio::test]
async fn apply_sets_null_and_empty_string() {
    let (_dir, drv) = edit_fixture();
    drv.apply(
        &table("t"),
        &[
            Change::Update {
                key: key(2),
                set: vec![set("n", None)],
            },
            Change::Update {
                key: key(1),
                set: vec![set("n", Some(""))],
            },
        ],
    )
    .await
    .unwrap();
    let r = rows(&drv).await;
    assert_eq!(r[0], (1, Some("".into())));
    assert_eq!(r[1], (2, None));
}

#[tokio::test]
async fn apply_empty_is_ok() {
    let (_dir, drv) = edit_fixture();
    drv.apply(&table("t"), &[]).await.unwrap();
}

#[tokio::test]
async fn column_kinds_follow_affinity_and_between_filters() {
    let (_dir, drv) = fixture(
        "CREATE TABLE k(id INTEGER, price REAL, ok BOOLEAN, d DATE, at DATETIME, t TIME, b BLOB, s VARCHAR(9), x);
         INSERT INTO k VALUES (1, 1.5, 1, '2026-01-01', '2026-01-01 10:00:00', '10:00:00', x'00', 'a', 1),
                              (2, 2.5, 0, '2026-02-01', '2026-02-01 10:00:00', '11:00:00', NULL, 'b', 2),
                              (3, 3.5, 1, '2026-03-01', '2026-03-01 10:00:00', '12:00:00', NULL, 'c', 3);",
    );
    let p = drv.page(&q("k", 0, 10)).await.unwrap();
    let kinds: Vec<ColumnKind> = p.columns.iter().map(|c| c.kind).collect();
    use ColumnKind::*;
    assert_eq!(
        kinds,
        [Number, Number, Bool, Date, Datetime, Time, Binary, Text, Text]
    );
    let between = |column: &str, from: &str, to: &str| Filter {
        to: to.into(),
        ..flt(column, FilterOp::Between, from)
    };
    let mut query = q("k", 0, 10);
    query.filters = vec![between("d", "2026-01-15", "2026-03-01")];
    let ids: Vec<Value> = drv
        .page(&query)
        .await
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r[0].clone())
        .collect();
    assert_eq!(ids, [Value::Int(2), Value::Int(3)]);
    let f = [between("at", "2026-01-01 10:00:00", "2026-02-01 10:00:00")];
    assert_eq!(drv.count(&table("k"), &f).await.unwrap().rows, 2);
    let f = [flt("ok", FilterOp::Eq, "0")];
    assert_eq!(drv.count(&table("k"), &f).await.unwrap().rows, 1);
}

fn ch(id: &str) -> QueryChannel {
    QueryChannel {
        id: id.into(),
        database: None,
    }
}

#[tokio::test]
async fn run_returns_typed_rows() {
    let (_d, drv) = fixture(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT, at DATETIME);
         INSERT INTO t VALUES (1, 'a', '2026-01-02 03:04:05'), (2, NULL, NULL);",
    );
    let r = drv
        .run(&ch("q1"), "SELECT id, name, at FROM t ORDER BY id", 1000)
        .await
        .unwrap();
    assert_eq!(
        r.columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["id", "name", "at"]
    );
    assert!(r.columns.iter().all(|c| !c.editable));
    assert_eq!(
        r.rows[0],
        vec![
            Value::Int(1),
            Value::Text("a".into()),
            Value::Timestamp("2026-01-02 03:04:05".into())
        ]
    );
    assert_eq!(r.rows[1][1], Value::Null);
    assert_eq!((r.total_rows, r.affected), (2, None));
}

#[tokio::test]
async fn result_is_capped_and_counted() {
    let (_d, drv) = fixture("CREATE TABLE t(x);");
    let sql = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 250000) SELECT i FROM n";
    let r = drv.run(&ch("q1"), sql, 1000).await.unwrap();
    assert_eq!((r.rows.len(), r.total_rows), (1000, 250_000));
}

#[tokio::test]
async fn statement_without_rows_reports_affected() {
    let (_d, drv) = fixture(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, n INT); INSERT INTO t VALUES (1,0),(2,0),(3,5);",
    );
    let r = drv
        .run(&ch("q1"), "UPDATE t SET n = 1 WHERE n = 0", 1000)
        .await
        .unwrap();
    assert!(r.columns.is_empty());
    assert_eq!(r.affected, Some(2));
}

#[tokio::test]
async fn affected_is_not_stale() {
    let (_d, drv) = fixture("CREATE TABLE t(n INT); INSERT INTO t VALUES (0),(0);");
    drv.run(&ch("q1"), "UPDATE t SET n = 1", 1000)
        .await
        .unwrap();
    let r = drv.run(&ch("q1"), "CREATE TABLE u(x)", 1000).await.unwrap();
    assert_eq!(r.affected, Some(0));
}

#[tokio::test]
async fn channel_keeps_transaction_state() {
    let (_d, drv) = fixture("CREATE TABLE t(id INTEGER PRIMARY KEY);");
    drv.run(&ch("q1"), "BEGIN", 1000).await.unwrap();
    drv.run(&ch("q1"), "INSERT INTO t VALUES (1)", 1000)
        .await
        .unwrap();
    assert_eq!(drv.page(&q("t", 0, 10)).await.unwrap().rows.len(), 0); // invisible à la navigation
    let seen = drv
        .run(&ch("q1"), "SELECT count(*) FROM t", 1000)
        .await
        .unwrap();
    assert_eq!(seen.rows[0][0], Value::Int(1));
    drv.run(&ch("q1"), "ROLLBACK", 1000).await.unwrap();
    let after = drv
        .run(&ch("q2"), "SELECT count(*) FROM t", 1000)
        .await
        .unwrap();
    assert_eq!(after.rows[0][0], Value::Int(0));
}

#[tokio::test]
async fn cancel_interrupts_and_channel_survives() {
    let (_d, drv) = fixture("CREATE TABLE t(x);");
    let drv = std::sync::Arc::new(drv);
    let slow =
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n";
    let running = {
        let d = drv.clone();
        tokio::spawn(async move { d.run(&ch("q1"), slow, 1000).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let t0 = std::time::Instant::now();
    drv.cancel("q1").await.unwrap();
    assert_eq!(running.await.unwrap(), Err(CoreError::Cancelled));
    assert!(t0.elapsed() < std::time::Duration::from_secs(1));
    let r = drv.run(&ch("q1"), "SELECT 1", 1000).await.unwrap();
    assert_eq!(r.rows[0][0], Value::Int(1));
}

#[tokio::test]
async fn cancel_or_close_unknown_channel_is_harmless() {
    let (_d, drv) = fixture("CREATE TABLE t(x);");
    drv.cancel("nope").await.unwrap();
    drv.close_channel("nope").await;
}

#[tokio::test]
async fn run_error_is_query_error() {
    let (_d, drv) = fixture("CREATE TABLE t(x);");
    assert!(matches!(
        drv.run(&ch("q1"), "SELEC 1", 1000).await,
        Err(CoreError::Query(_))
    ));
}

#[tokio::test]
async fn close_channel_interrupts_a_running_statement() {
    let (_d, drv) = fixture("CREATE TABLE t(x);");
    let drv = std::sync::Arc::new(drv);
    let slow =
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n";
    let running = {
        let d = drv.clone();
        tokio::spawn(async move { d.run(&ch("q1"), slow, 1000).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let t0 = std::time::Instant::now();
    drv.close_channel("q1").await;
    assert_eq!(running.await.unwrap(), Err(CoreError::Cancelled));
    assert!(t0.elapsed() < std::time::Duration::from_secs(1));
}

#[tokio::test]
async fn run_refuses_several_statements_without_running_any() {
    let (_d, drv) = fixture("CREATE TABLE t(x);");
    let err = drv
        .run(
            &ch("q1"),
            "INSERT INTO t VALUES (1); INSERT INTO t VALUES (2)",
            1000,
        )
        .await
        .unwrap_err();
    assert_eq!(
        err,
        CoreError::Query(
            "Une seule instruction à la fois : le texte contient plusieurs instructions.".into()
        )
    );
    let n = drv
        .run(&ch("q1"), "SELECT count(*) FROM t", 1000)
        .await
        .unwrap();
    assert_eq!(n.rows[0][0], Value::Int(0));
}

#[tokio::test]
async fn run_accepts_a_trailing_comment_or_blank() {
    let (_d, drv) = fixture("CREATE TABLE t(x);");
    for sql in ["SELECT 1; -- fin", "SELECT 1 /* fin */", "SELECT 1;  \n"] {
        let r = drv.run(&ch("q1"), sql, 1000).await.unwrap();
        assert_eq!(r.rows[0][0], Value::Int(1), "{sql:?}");
    }
}

#[tokio::test]
async fn close_all_channels_interrupts_every_channel() {
    let (_d, drv) = fixture("CREATE TABLE t(x);");
    let drv = std::sync::Arc::new(drv);
    let slow =
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n";
    let spawn = |id: &'static str| {
        let d = drv.clone();
        tokio::spawn(async move { d.run(&ch(id), slow, 1000).await })
    };
    let (a, b) = (spawn("q1"), spawn("q2"));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    drv.close_all_channels().await;
    for running in [a, b] {
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(1), running)
            .await
            .expect("chaque canal doit s'arrêter")
            .unwrap();
        assert_eq!(outcome, Err(CoreError::Cancelled));
    }
    // Un canal fermé est rouvert au prochain run.
    let r = drv.run(&ch("q1"), "SELECT 1", 1000).await.unwrap();
    assert_eq!(r.rows[0][0], Value::Int(1));
}

const STRUCT_SCHEMA: &str = "
    CREATE TABLE parent (id INTEGER PRIMARY KEY, code TEXT UNIQUE);
    CREATE TABLE child (a INTEGER, b INTEGER, label TEXT NOT NULL DEFAULT 'x', total INTEGER GENERATED ALWAYS AS (a + b) VIRTUAL,
      pid INTEGER REFERENCES parent(id) ON DELETE CASCADE, CHECK (a >= 0), PRIMARY KEY (a, b));
    CREATE INDEX child_label_partial ON child(label) WHERE label <> '';
    CREATE VIEW v_child AS SELECT a FROM child;";

#[tokio::test]
async fn sqlite_structure_columns() {
    let (_dir, drv) = fixture(STRUCT_SCHEMA);
    let s = drv.structure(&table("child")).await.unwrap();
    let names: Vec<&str> = s.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["a", "b", "label", "total", "pid"]);
    assert!(s.columns[0].primary_key && s.columns[1].primary_key);
    assert!(!s.columns[4].primary_key);
    let label = &s.columns[2];
    assert!(!label.nullable);
    assert_eq!(label.default.as_deref(), Some("'x'"));
    assert!(s.columns[3].generated.as_deref().unwrap().contains("a + b"));
    assert!(s.columns[0].generated.is_none());
    assert_eq!(s.columns[0].type_name, "INTEGER");
}

#[tokio::test]
async fn sqlite_structure_primary_key_nullability() {
    let (_dir, drv) = fixture(
        "CREATE TABLE alias (id integer primary key, v TEXT);
         CREATE TABLE text_pk (code TEXT PRIMARY KEY);
         CREATE TABLE no_rowid (k TEXT PRIMARY KEY, v TEXT) WITHOUT ROWID;",
    );
    let nullable = |t: &'static str| {
        let d = &drv;
        async move {
            d.structure(&table(t))
                .await
                .unwrap()
                .columns
                .iter()
                .map(|c| c.nullable)
                .collect::<Vec<_>>()
        }
    };
    // INTEGER PRIMARY KEY = alias du rowid : jamais NULL, même sans NOT NULL écrit.
    assert_eq!(nullable("alias").await, [false, true]);
    // Une autre clé primaire d'une table rowid accepte NULL (bizarrerie historique de SQLite).
    assert_eq!(nullable("text_pk").await, [true]);
    // WITHOUT ROWID : les colonnes de la clé primaire sont NOT NULL.
    assert_eq!(nullable("no_rowid").await, [false, true]);
}

#[tokio::test]
async fn sqlite_structure_indexes_and_partial() {
    let (_dir, drv) = fixture(STRUCT_SCHEMA);
    let s = drv.structure(&table("child")).await.unwrap();
    let idx = s
        .indexes
        .iter()
        .find(|i| i.name == "child_label_partial")
        .unwrap();
    assert_eq!(idx.columns, ["label"]);
    assert!(!idx.unique);
    assert!(idx.predicate.as_deref().unwrap().contains("label <> ''"));
    let p = drv.structure(&table("parent")).await.unwrap();
    let auto = p.indexes.iter().find(|i| i.columns == ["code"]).unwrap();
    assert!(auto.unique);
    assert!(auto.predicate.is_none());
    assert!(p
        .constraints
        .iter()
        .any(|c| c.kind == meridian_core::model::ConstraintKind::Unique
            && c.definition == "UNIQUE (code)"));
    assert!(s.constraints.iter().any(|c| c.kind
        == meridian_core::model::ConstraintKind::PrimaryKey
        && c.definition == "PRIMARY KEY (a, b)"));
}

#[tokio::test]
async fn sqlite_structure_foreign_key() {
    let (_dir, drv) = fixture(STRUCT_SCHEMA);
    let s = drv.structure(&table("child")).await.unwrap();
    assert_eq!(s.foreign_keys.len(), 1);
    let fk = &s.foreign_keys[0];
    assert_eq!(fk.columns, ["pid"]);
    assert_eq!(fk.ref_table.name, "parent");
    assert_eq!(fk.ref_columns, ["id"]);
    assert_eq!(fk.on_delete, "CASCADE");
    assert_eq!(fk.on_update, "NO ACTION");
}

#[tokio::test]
async fn sqlite_structure_ddl_is_create_statement() {
    let (_dir, drv) = fixture(STRUCT_SCHEMA);
    let s = drv.structure(&table("child")).await.unwrap();
    assert!(s.ddl.starts_with("CREATE TABLE child"), "{}", s.ddl);
    assert!(s.ddl.ends_with(';'));
    assert!(s.ddl.contains("CREATE INDEX child_label_partial"));
}

#[tokio::test]
async fn sqlite_structure_view_has_columns_and_ddl_only() {
    let (_dir, drv) = fixture(STRUCT_SCHEMA);
    let s = drv.structure(&table("v_child")).await.unwrap();
    let names: Vec<&str> = s.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["a"]);
    assert!(s.indexes.is_empty() && s.foreign_keys.is_empty() && s.constraints.is_empty());
    assert!(s.ddl.starts_with("CREATE VIEW v_child"), "{}", s.ddl);
}

#[tokio::test]
async fn sqlite_structure_unknown_table_is_not_found() {
    let (_dir, drv) = fixture(STRUCT_SCHEMA);
    match drv.structure(&table("nope")).await {
        Err(CoreError::NotFound(m)) => assert_eq!(m, "Table introuvable : nope"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn sqlite_structure_without_rowid_table() {
    let (_dir, drv) = fixture("CREATE TABLE w(a TEXT PRIMARY KEY, b INT) WITHOUT ROWID;");
    let s = drv.structure(&table("w")).await.unwrap();
    assert!(s.indexes.iter().any(|i| i.primary && i.columns == ["a"]));
    assert!(s.columns[0].primary_key);
    assert!(s.ddl.starts_with("CREATE TABLE w"));
}

#[tokio::test]
async fn sqlite_structure_comments_and_bracket_identifiers() {
    let (_dir, drv) = fixture(
        "CREATE TABLE c ( -- don't break (
            [we(ird] INTEGER, /* it's ) a comment */
            x INTEGER,
            total INTEGER GENERATED ALWAYS AS ([we(ird] + x) VIRTUAL
        );
        CREATE INDEX c_pred ON c(x) /* it's */ WHERE x > 0;",
    );
    let s = drv.structure(&table("c")).await.unwrap();
    let names: Vec<&str> = s.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["we(ird", "x", "total"]);
    assert!(s.columns[2]
        .generated
        .as_deref()
        .unwrap()
        .contains("[we(ird] + x"));
    let idx = s.indexes.iter().find(|i| i.name == "c_pred").unwrap();
    assert!(idx.predicate.as_deref().unwrap().contains("x > 0"));
}

#[tokio::test]
async fn sqlite_structure_expression_index() {
    let (_dir, drv) = fixture("CREATE TABLE t(x TEXT); CREATE INDEX t_lower ON t(lower(x));");
    let s = drv.structure(&table("t")).await.unwrap();
    let idx = s.indexes.iter().find(|i| i.name == "t_lower").unwrap();
    assert_eq!(idx.columns, ["lower(x)"]);
}

#[tokio::test]
async fn sqlite_structure_composite_and_implicit_foreign_keys() {
    let (_dir, drv) = fixture(
        "CREATE TABLE p2(a INTEGER, b INTEGER, PRIMARY KEY (a, b));
         CREATE TABLE p1(id INTEGER PRIMARY KEY);
         CREATE TABLE k(x INTEGER, y INTEGER, z INTEGER,
           FOREIGN KEY (x, y) REFERENCES p2(a, b), FOREIGN KEY (z) REFERENCES p1);",
    );
    let s = drv.structure(&table("k")).await.unwrap();
    assert_eq!(s.foreign_keys.len(), 2);
    let comp = s
        .foreign_keys
        .iter()
        .find(|f| f.columns.len() == 2)
        .unwrap();
    assert_eq!(comp.columns, ["x", "y"]);
    assert_eq!(comp.ref_columns, ["a", "b"]);
    let imp = s.foreign_keys.iter().find(|f| f.columns == ["z"]).unwrap();
    assert_eq!(imp.ref_table.name, "p1");
    assert_eq!(imp.ref_columns, ["id"]);
}

#[tokio::test]
async fn sqlite_objects_have_no_functions() {
    let (_dir, drv) = fixture("CREATE TABLE t (id INTEGER); CREATE VIEW v AS SELECT id FROM t;");
    let objs = drv.objects("main").await.unwrap();
    assert!(objs[0]
        .objects
        .iter()
        .all(|o| o.kind != ObjectKind::Function));
}

#[tokio::test]
async fn sqlite_function_ddl_is_error() {
    let (_dir, drv) = fixture("CREATE TABLE t (id INTEGER);");
    let err = drv.function_ddl(&table("f"), None).await.unwrap_err();
    assert_eq!(
        err,
        CoreError::Unsupported("SQLite n'a pas de fonctions stockées.".into())
    );
}

// --- Export ---

/// Table `ex` de 1 203 lignes ; la ligne 1 porte un BLOB de 64 Ko.
fn export_fixture() -> (TempDir, SqliteDriver) {
    fixture(
        "CREATE TABLE ex(id INTEGER PRIMARY KEY, t TEXT, b BLOB, f REAL, d TEXT);
         WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM c WHERE i < 1203)
         INSERT INTO ex SELECT i,
                CASE WHEN i % 7 = 0 THEN NULL WHEN i % 11 = 0 THEN '' ELSE 'ligne ' || i END,
                CASE WHEN i = 1 THEN randomblob(65536) WHEN i % 3 = 0 THEN x'00ff' ELSE NULL END,
                i * 0.5,
                '2026-01-' || printf('%02d', 1 + i % 28)
         FROM c;",
    )
}

fn table_source(sort: Vec<Sort>, filters: Vec<Filter>) -> ExportSource {
    ExportSource::Table {
        table: table("ex"),
        sort,
        filters,
    }
}

fn by_id(descending: bool) -> Vec<Sort> {
    vec![Sort {
        column: "id".into(),
        descending,
    }]
}

/// Lance l'export et rassemble tous les messages reçus.
async fn collect_export(
    drv: &SqliteDriver,
    src: &ExportSource,
) -> (Result<u64, CoreError>, Vec<ExportBatch>) {
    let (tx, mut rx) = tokio::sync::mpsc::channel(EXPORT_CHANNEL_CAPACITY);
    let reader = async {
        let mut got = Vec::new();
        while let Some(b) = rx.recv().await {
            got.push(b);
        }
        got
    };
    let channel = ch("ex");
    let (res, got) = tokio::join!(drv.export(&channel, src, tx), reader);
    (res, got)
}

fn export_rows(batches: &[ExportBatch]) -> Vec<Vec<Value>> {
    batches
        .iter()
        .flat_map(|b| match b {
            ExportBatch::Rows(r) => r.clone(),
            ExportBatch::Columns(_) => vec![],
        })
        .collect()
}

#[tokio::test]
async fn sqlite_export_table_sends_columns_then_batches() {
    let (_dir, drv) = export_fixture();
    let (res, got) = collect_export(&drv, &table_source(by_id(false), vec![])).await;
    assert_eq!(res.unwrap(), 1203);
    let ExportBatch::Columns(cols) = &got[0] else {
        panic!("le premier message doit être Columns");
    };
    let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "t", "b", "f", "d"]);
    assert!(got[1..].iter().all(|b| match b {
        ExportBatch::Rows(r) => !r.is_empty() && r.len() <= EXPORT_BATCH_ROWS,
        ExportBatch::Columns(_) => false,
    }));
    let rows = export_rows(&got);
    assert_eq!(rows.len(), 1203);
    let ids: Vec<Value> = rows.iter().map(|r| r[0].clone()).collect();
    assert_eq!(ids, (1..=1203).map(Value::Int).collect::<Vec<_>>());
}

#[tokio::test]
async fn sqlite_export_table_respects_filters_and_sort() {
    let (_dir, drv) = export_fixture();
    let src = table_source(by_id(true), vec![flt("id", FilterOp::Le, "10")]);
    let (res, got) = collect_export(&drv, &src).await;
    assert_eq!(res.unwrap(), 10);
    let ids: Vec<Value> = export_rows(&got).iter().map(|r| r[0].clone()).collect();
    assert_eq!(ids, (1..=10).rev().map(Value::Int).collect::<Vec<_>>());
}

#[tokio::test]
async fn sqlite_export_bytes_are_complete() {
    let (_dir, drv) = export_fixture();
    let src = table_source(by_id(false), vec![flt("id", FilterOp::Le, "3")]);
    let (res, got) = collect_export(&drv, &src).await;
    res.unwrap();
    let rows = export_rows(&got);
    match &rows[0][2] {
        Value::Bytes { len, preview_hex } => {
            assert_eq!(*len, 65536);
            assert_eq!(preview_hex.len(), 131072);
            assert!(preview_hex
                .chars()
                .all(|c| matches!(c, '0'..='9' | 'a'..='f')));
        }
        other => panic!("BLOB attendu, reçu {other:?}"),
    }
    assert_eq!(
        rows[2][2],
        Value::Bytes {
            len: 2,
            preview_hex: "00ff".into()
        }
    );
}

#[tokio::test]
async fn sqlite_export_values_match_page() {
    let (_dir, drv) = export_fixture();
    let mut query = q("ex", 0, 300);
    query.sort = by_id(false);
    let page = drv.page(&query).await.unwrap();
    let (res, got) = collect_export(&drv, &table_source(by_id(false), vec![])).await;
    res.unwrap();
    let ExportBatch::Columns(cols) = &got[0] else {
        panic!("Columns attendu");
    };
    assert_eq!(cols, &page.columns);
    let rows = export_rows(&got);
    for (exported, shown) in rows.iter().zip(&page.rows) {
        for (e, s) in exported.iter().zip(shown) {
            if !matches!(s, Value::Bytes { .. }) {
                assert_eq!(e, s);
            }
        }
    }
    assert_eq!(page.rows.len(), 300);
}

#[tokio::test]
async fn sqlite_export_query_source() {
    let (_dir, drv) = export_fixture();
    let src = ExportSource::Query {
        database: None,
        sql: "SELECT id, t FROM ex WHERE id < 4".into(),
    };
    let (res, got) = collect_export(&drv, &src).await;
    assert_eq!(res.unwrap(), 3);
    let ExportBatch::Columns(cols) = &got[0] else {
        panic!("Columns attendu");
    };
    assert_eq!(cols.len(), 2);
    assert_eq!(export_rows(&got).len(), 3);
}

#[tokio::test]
async fn sqlite_export_query_without_rows_is_error() {
    let (_dir, drv) = export_fixture();
    let src = ExportSource::Query {
        database: None,
        sql: "UPDATE ex SET t = t".into(),
    };
    let (res, got) = collect_export(&drv, &src).await;
    assert_eq!(
        res.unwrap_err(),
        CoreError::Query("Cette instruction ne renvoie pas de lignes : rien à exporter.".into())
    );
    assert!(got.is_empty());
}

#[tokio::test]
async fn sqlite_export_query_refuses_writes() {
    // L'export relance l'instruction : un DELETE … RETURNING effacerait une seconde fois.
    let (_dir, drv) = export_fixture();
    for sql in [
        "DELETE FROM ex WHERE id <= 5 RETURNING id",
        "UPDATE ex SET t = 'x' WHERE id = 6 RETURNING id",
    ] {
        let src = ExportSource::Query {
            database: None,
            sql: sql.into(),
        };
        let (res, got) = collect_export(&drv, &src).await;
        assert!(
            matches!(&res, Err(CoreError::Query(m)) if m.contains("seules les lectures")),
            "{sql} : {res:?}"
        );
        assert!(got.is_empty(), "{sql}");
    }
    let src = ExportSource::Query {
        database: None,
        sql: "SELECT count(*), sum(t = 'x') FROM ex".into(),
    };
    let (res, got) = collect_export(&drv, &src).await;
    res.unwrap();
    assert_eq!(export_rows(&got), [vec![Value::Int(1203), Value::Int(0)]]);
}

#[tokio::test]
async fn sqlite_export_receiver_dropped_is_cancelled() {
    let (_dir, drv) = export_fixture();
    let (tx, mut rx) = tokio::sync::mpsc::channel(EXPORT_CHANNEL_CAPACITY);
    let reader = async move {
        let first = rx.recv().await;
        assert!(matches!(first, Some(ExportBatch::Columns(_))));
        drop(rx);
    };
    let (src, channel) = (table_source(by_id(false), vec![]), ch("ex"));
    let (res, ()) = tokio::join!(drv.export(&channel, &src, tx), reader);
    assert_eq!(res.unwrap_err(), CoreError::Cancelled);
}
