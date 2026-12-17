use std::path::{Path, PathBuf};

use meridian_core::error::CoreError;
use meridian_core::session::SessionManager;
use meridian_core::store::{ConnectionConfig, Engine};
use tempfile::TempDir;

fn base_cfg(engine: Engine) -> ConnectionConfig {
    ConnectionConfig {
        id: "c1".into(),
        name: "test".into(),
        engine,
        host: None,
        port: None,
        user: None,
        database: None,
        file: None,
        group_id: None,
        color: None,
        ssl: false,
    }
}

fn sqlite_cfg(path: &Path) -> ConnectionConfig {
    ConnectionConfig {
        file: Some(path.to_path_buf()),
        ..base_cfg(Engine::Sqlite)
    }
}

fn pg_cfg() -> ConnectionConfig {
    ConnectionConfig {
        host: Some("localhost".into()),
        port: Some(5432),
        ..base_cfg(Engine::Postgres)
    }
}

/// Crée une base SQLite temporaire ; le `TempDir` doit rester vivant.
fn fixture_path() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY);")
        .unwrap();
    drop(conn);
    (dir, path)
}

#[tokio::test]
async fn open_then_use_then_close() {
    let (_dir, path) = fixture_path();
    let m = SessionManager::new();
    let id = m.open(&sqlite_cfg(&path), None).await.unwrap();
    assert_eq!(
        m.driver(&id).await.unwrap().databases().await.unwrap(),
        vec!["main"]
    );
    m.close(&id).await;
    assert!(matches!(m.driver(&id).await, Err(CoreError::NotFound(_))));
    m.close(&id).await; // idempotent
}

#[tokio::test]
async fn two_sessions_are_independent() {
    let (_dir, path) = fixture_path();
    let m = SessionManager::new();
    let a = m.open(&sqlite_cfg(&path), None).await.unwrap();
    let b = m.open(&sqlite_cfg(&path), None).await.unwrap();
    assert_ne!(a, b);
    m.close(&a).await;
    assert!(matches!(m.driver(&a).await, Err(CoreError::NotFound(_))));
    assert!(m.driver(&b).await.is_ok());
}

#[tokio::test]
async fn postgres_is_unsupported_for_now() {
    assert!(matches!(
        SessionManager::new().open(&pg_cfg(), None).await,
        Err(CoreError::Unsupported(_))
    ));
}

#[tokio::test]
async fn sqlite_without_file_is_connection_error() {
    let cfg = base_cfg(Engine::Sqlite);
    assert!(matches!(
        SessionManager::new().open(&cfg, None).await,
        Err(CoreError::Connection(_))
    ));
}

#[tokio::test]
async fn sqlite_missing_file_error_mentions_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent.db");
    match SessionManager::new().open(&sqlite_cfg(&path), None).await {
        Err(CoreError::Connection(msg)) => assert!(msg.contains("absent.db"), "{msg}"),
        other => panic!("attendu Connection, obtenu {:?}", other.map(|_| ())),
    }
}
