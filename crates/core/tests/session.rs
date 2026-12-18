use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use meridian_core::driver::connect::{connect_with_timeout, Credentials};
use meridian_core::error::CoreError;
use meridian_core::session::SessionManager;
use meridian_core::ssh::HostKeyFiles;
use meridian_core::store::{ConnectionConfig, Engine, SshAuth, SshConfig, SslMode};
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
        ssl: SslMode::Off,
        ssh: None,
    }
}

fn sqlite_cfg(path: &Path) -> ConnectionConfig {
    ConnectionConfig {
        file: Some(path.to_path_buf()),
        ..base_cfg(Engine::Sqlite)
    }
}

fn pg_cfg_at(host: &str, port: u16) -> ConnectionConfig {
    ConnectionConfig {
        host: Some(host.into()),
        port: Some(port),
        ..base_cfg(Engine::Postgres)
    }
}

fn keys() -> HostKeyFiles {
    HostKeyFiles {
        user: None,
        app: std::env::temp_dir().join("meridian-test-known_hosts"),
    }
}

fn ssh_to(port: u16) -> SshConfig {
    SshConfig {
        host: "127.0.0.1".into(),
        port: Some(port),
        user: "u".into(),
        auth: SshAuth::Password,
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
    let id = m
        .open(&sqlite_cfg(&path), Credentials::default(), &keys())
        .await
        .unwrap();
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
    let a = m
        .open(&sqlite_cfg(&path), Credentials::default(), &keys())
        .await
        .unwrap();
    let b = m
        .open(&sqlite_cfg(&path), Credentials::default(), &keys())
        .await
        .unwrap();
    assert_ne!(a, b);
    m.close(&a).await;
    assert!(matches!(m.driver(&a).await, Err(CoreError::NotFound(_))));
    assert!(m.driver(&b).await.is_ok());
}

#[tokio::test]
async fn closed_port_is_connection_error() {
    // Port libéré juste avant : plus personne n'écoute.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let start = Instant::now();
    let r = SessionManager::new()
        .open(
            &pg_cfg_at("127.0.0.1", port),
            Credentials::default(),
            &keys(),
        )
        .await;
    assert!(matches!(r, Err(CoreError::Connection(_))));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn connect_times_out_on_silent_server() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _held = l.accept().await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    });
    let start = Instant::now();
    let r = connect_with_timeout(
        &pg_cfg_at("127.0.0.1", port),
        Credentials::default(),
        &keys(),
        Duration::from_millis(300),
    )
    .await;
    assert!(matches!(r, Err(CoreError::Connection(m)) if m.contains("127.0.0.1")));
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn network_engine_without_host_is_invalid() {
    let cfg = base_cfg(Engine::MySql);
    assert!(matches!(
        SessionManager::new()
            .open(&cfg, Credentials::default(), &keys())
            .await,
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn sqlite_without_file_is_connection_error() {
    let cfg = base_cfg(Engine::Sqlite);
    assert!(matches!(
        SessionManager::new()
            .open(&cfg, Credentials::default(), &keys())
            .await,
        Err(CoreError::Connection(_))
    ));
}

#[tokio::test]
async fn sqlite_missing_file_error_mentions_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent.db");
    match SessionManager::new()
        .open(&sqlite_cfg(&path), Credentials::default(), &keys())
        .await
    {
        Err(CoreError::Connection(msg)) => assert!(msg.contains("absent.db"), "{msg}"),
        other => panic!("attendu Connection, obtenu {:?}", other.map(|_| ())),
    }
}

#[tokio::test]
async fn sqlite_ignores_ssh_settings() {
    let (_dir, path) = fixture_path();
    let cfg = ConnectionConfig {
        ssh: Some(ssh_to(1)),
        ..sqlite_cfg(&path)
    };
    let m = SessionManager::new();
    let id = m.open(&cfg, Credentials::default(), &keys()).await.unwrap();
    assert!(m.tunnel_addr(&id).await.is_none());
    assert!(m.driver(&id).await.is_ok());
}

#[tokio::test]
async fn silent_ssh_server_times_out() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _held = l.accept().await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    });
    let cfg = ConnectionConfig {
        ssh: Some(ssh_to(port)),
        ..pg_cfg_at("db.internal", 5432)
    };
    let start = Instant::now();
    let r = connect_with_timeout(
        &cfg,
        Credentials::default(),
        &keys(),
        Duration::from_millis(200),
    )
    .await;
    match r {
        Err(CoreError::Connection(m)) => {
            assert!(m.contains("Délai de connexion dépassé"), "{m}");
            assert!(m.contains("db.internal:5432"), "{m}");
            assert!(m.contains(&format!("via SSH 127.0.0.1:{port}")), "{m}");
        }
        other => panic!("attendu Connection, obtenu {:?}", other.map(|_| ())),
    }
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn close_stops_running_statements_of_the_session() {
    let (_dir, path) = fixture_path();
    let m = SessionManager::new();
    let id = m
        .open(&sqlite_cfg(&path), Credentials::default(), &keys())
        .await
        .unwrap();
    let driver = m.driver(&id).await.unwrap();
    let running = tokio::spawn(async move {
        let ch = meridian_core::model::QueryChannel {
            id: "q1".into(),
            database: None,
        };
        let slow = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) \
                    SELECT count(*) FROM n";
        driver.run(&ch, slow, 1000).await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    m.close(&id).await;
    let outcome = tokio::time::timeout(Duration::from_secs(1), running)
        .await
        .expect("la requête doit s'arrêter avec la session")
        .unwrap();
    assert_eq!(outcome.unwrap_err(), CoreError::Cancelled);
}
