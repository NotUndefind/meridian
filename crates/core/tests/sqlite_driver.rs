use meridian_core::driver::sqlite::SqliteDriver;
use meridian_core::driver::Driver;
use meridian_core::error::CoreError;
use meridian_core::model::{DbObject, ObjectKind, PageQuery, RowCount, TableRef, Value};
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
        drv.count(&table("n")).await.unwrap(),
        RowCount {
            rows: 301,
            estimated: false
        }
    );
}
