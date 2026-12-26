//! Tunnel SSH à travers le bastion Docker de test (`docker-compose.test.yml`).
//! Lancer : `cargo test -p meridian-core --test ssh_tunnel -- --ignored`.

mod common;

use std::time::Duration;

use meridian_core::driver::connect::Credentials;
use meridian_core::driver::mysql::MySqlDriver;
use meridian_core::driver::postgres::PostgresDriver;
use meridian_core::error::CoreError;
use meridian_core::session::SessionManager;
use meridian_core::ssh::{open_tunnel, HostKeyFiles, HostKeyInfo, Tunnel};
use meridian_core::store::{ConnectionConfig, SslMode};
use meridian_core::store::{SshAuth, SshConfig};
use tempfile::TempDir;
use tokio::net::TcpStream;

use common::*;

const OTHER_ED25519: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIrPreuz/28ywUr6IQA3Dtq8oTQ6I2q594UH3+Sawpv7";

fn target(ssh: &SshConfig) -> String {
    format!("[{}]:{}", ssh.host, ssh.port.unwrap())
}

async fn open(
    ssh: &SshConfig,
    secret: Option<&str>,
    host: &str,
    port: u16,
    files: &HostKeyFiles,
) -> Result<Tunnel, CoreError> {
    open_tunnel(ssh, secret, host, port, files).await
}

async fn server_key(dir: &TempDir) -> HostKeyInfo {
    let files = empty_host_keys(dir.path());
    match open(
        &ssh_config(SshAuth::Password),
        Some("meridian"),
        "postgres",
        5432,
        &files,
    )
    .await
    {
        Err(CoreError::SshUnknownHost(info)) => info,
        Err(e) => panic!("attendu SshUnknownHost, obtenu {e:?}"),
        Ok(_) => panic!("attendu SshUnknownHost"),
    }
}

fn connection_message(r: Result<Tunnel, CoreError>) -> String {
    match r {
        Err(CoreError::Connection(m)) => m,
        Err(e) => panic!("attendu Connection, obtenu {e:?}"),
        Ok(_) => panic!("attendu une erreur, le tunnel s'est ouvert"),
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn unknown_host_reports_fingerprint() {
    let dir = TempDir::new().unwrap();
    let info = server_key(&dir).await;
    assert_eq!(info.port, 52222);
    assert!(
        info.fingerprint.starts_with("SHA256:"),
        "{}",
        info.fingerprint
    );
    assert!(!info.public_key.is_empty());
}

#[tokio::test]
#[ignore = "docker"]
async fn changed_host_key_is_refused() {
    let dir = TempDir::new().unwrap();
    let ssh = ssh_config(SshAuth::Password);
    let files = empty_host_keys(dir.path());
    std::fs::write(&files.app, format!("{} {OTHER_ED25519}\n", target(&ssh))).unwrap();
    match open(&ssh, Some("meridian"), "postgres", 5432, &files).await {
        Err(CoreError::SshHostKeyChanged(m)) => assert!(m.contains("a changé"), "{m}"),
        Err(e) => panic!("attendu SshHostKeyChanged, obtenu {e:?}"),
        Ok(_) => panic!("attendu SshHostKeyChanged"),
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn revoked_host_key_is_refused() {
    let dir = TempDir::new().unwrap();
    let info = server_key(&dir).await;
    let ssh = ssh_config(SshAuth::Password);
    let user = dir.path().join("user_known_hosts");
    std::fs::write(
        &user,
        format!("@revoked {} {}\n", target(&ssh), info.public_key),
    )
    .unwrap();
    let files = HostKeyFiles {
        user: Some(user),
        app: dir.path().join("known_hosts"),
    };
    match open(&ssh, Some("meridian"), "postgres", 5432, &files).await {
        Err(CoreError::SshHostKeyRevoked(m)) => assert!(m.contains("révoquée"), "{m}"),
        Err(e) => panic!("attendu SshHostKeyRevoked, obtenu {e:?}"),
        Ok(_) => panic!("attendu SshHostKeyRevoked"),
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn password_tunnel_reaches_postgres() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Password);
    let tunnel = open(&ssh, Some("meridian"), "postgres", 5432, &files)
        .await
        .expect("tunnel");
    let addr = tunnel.local_addr();
    assert!(addr.ip().is_loopback());
    TcpStream::connect(addr)
        .await
        .expect("port local du tunnel");
    let (cfg, pw) = pg_config();
    PostgresDriver::connect(&cfg, pw, Some(addr))
        .await
        .expect("PostgreSQL via le tunnel");
}

#[tokio::test]
#[ignore = "docker"]
async fn key_tunnel_reaches_mysql() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Key {
        path: fixture("id_ed25519"),
    });
    let tunnel = open(&ssh, None, "mysql", 3306, &files)
        .await
        .expect("tunnel");
    let (cfg, pw) = mysql_config();
    MySqlDriver::connect(&cfg, pw, Some(tunnel.local_addr()))
        .await
        .expect("MySQL via le tunnel");
}

#[tokio::test]
#[ignore = "docker"]
async fn protected_key_needs_passphrase() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Key {
        path: fixture("id_ed25519_protected"),
    });
    let m = connection_message(open(&ssh, None, "postgres", 5432, &files).await);
    assert!(m.contains("phrase secrète"), "{m}");
    open(&ssh, Some("meridian"), "postgres", 5432, &files)
        .await
        .expect("tunnel avec la phrase secrète");
}

#[tokio::test]
#[ignore = "docker"]
async fn wrong_password_is_refused() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Password);
    let m = connection_message(open(&ssh, Some("nope"), "postgres", 5432, &files).await);
    assert!(m.contains("Authentification SSH refusée"), "{m}");
}

#[tokio::test]
#[ignore = "docker"]
async fn missing_key_file_is_reported() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Key {
        path: dir.path().join("absente"),
    });
    let m = connection_message(open(&ssh, None, "postgres", 5432, &files).await);
    assert!(m.contains("Clé SSH introuvable"), "{m}");
}

#[tokio::test]
#[ignore = "docker"]
async fn unreachable_remote_fails_at_open() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Password);
    let m = connection_message(open(&ssh, Some("meridian"), "nowhere.invalid", 5432, &files).await);
    assert!(m.contains("n'a pas pu joindre nowhere.invalid:5432"), "{m}");
}

#[tokio::test]
#[ignore = "docker"]
async fn drop_closes_local_port() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Password);
    let tunnel = open(&ssh, Some("meridian"), "postgres", 5432, &files)
        .await
        .expect("tunnel");
    let addr = tunnel.local_addr();
    drop(tunnel);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        TcpStream::connect(addr).await.is_err(),
        "le port {addr} écoute encore"
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn drop_outside_runtime_closes_session() {
    use tokio::io::AsyncReadExt;

    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Password);
    let tunnel = open(&ssh, Some("meridian"), "postgres", 5432, &files)
        .await
        .expect("tunnel");
    let addr = tunnel.local_addr();
    // Client déjà relayé : PostgreSQL attend son message de démarrage sans rien envoyer.
    let mut client = TcpStream::connect(addr)
        .await
        .expect("port local du tunnel");
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Lâché depuis un thread sans runtime tokio (cas d'un thread Tauri).
    std::thread::spawn(move || drop(tunnel)).join().unwrap();

    let mut buf = [0u8; 16];
    let read = tokio::time::timeout(Duration::from_secs(3), client.read(&mut buf)).await;
    assert!(
        matches!(read, Ok(Ok(0)) | Ok(Err(_))),
        "le client relayé est resté ouvert après drop : {read:?}"
    );
    assert!(
        TcpStream::connect(addr).await.is_err(),
        "le port {addr} écoute encore"
    );
}

fn through_ssh(
    base: (ConnectionConfig, Option<String>),
    host: &str,
    port: u16,
    ssh: SshConfig,
) -> (ConnectionConfig, Option<String>) {
    let (cfg, pw) = base;
    (
        ConnectionConfig {
            host: Some(host.into()),
            port: Some(port),
            ssl: SslMode::Off,
            ssh: Some(ssh),
            ..cfg
        },
        pw,
    )
}

#[tokio::test]
#[ignore = "docker"]
async fn postgres_session_through_ssh_serves_two_databases() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let (cfg, pw) = through_ssh(pg_config(), "postgres", 5432, ssh_config(SshAuth::Password));
    let m = SessionManager::new();
    let id = m
        .open(
            &cfg,
            Credentials {
                db_password: pw,
                ssh_secret: Some("meridian".into()),
            },
            &files,
        )
        .await
        .expect("session");
    let driver = m.driver(&id).await.unwrap();
    driver.objects("meridian").await.expect("meridian");
    driver
        .objects("meridian_other")
        .await
        .expect("meridian_other");
    m.close(&id).await;
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_session_through_ssh_with_key() {
    use meridian_core::model::{PageQuery, Sort, TableRef};
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Key {
        path: fixture("id_ed25519"),
    });
    let (cfg, pw) = through_ssh(mysql_config(), "mysql", 3306, ssh);
    let m = SessionManager::new();
    let id = m
        .open(
            &cfg,
            Credentials {
                db_password: pw,
                ssh_secret: None,
            },
            &files,
        )
        .await
        .expect("session");
    let driver = m.driver(&id).await.unwrap();
    let page = driver
        .page(&PageQuery {
            table: TableRef {
                database: Some("meridian".into()),
                schema: None,
                name: "tricky".into(),
            },
            sort: vec![Sort {
                column: "id".into(),
                descending: false,
            }],
            offset: 0,
            limit: 10,
            filters: vec![],
        })
        .await
        .expect("page");
    assert!(!page.rows.is_empty());
    m.close(&id).await;
}

#[tokio::test]
#[ignore = "docker"]
async fn closing_session_closes_tunnel() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let (cfg, pw) = through_ssh(pg_config(), "postgres", 5432, ssh_config(SshAuth::Password));
    let m = SessionManager::new();
    let id = m
        .open(
            &cfg,
            Credentials {
                db_password: pw,
                ssh_secret: Some("meridian".into()),
            },
            &files,
        )
        .await
        .expect("session");
    let addr = m.tunnel_addr(&id).await.expect("tunnel");
    TcpStream::connect(addr).await.expect("tunnel ouvert");
    m.close(&id).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        TcpStream::connect(addr).await.is_err(),
        "le port {addr} écoute encore"
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_cancel_through_ssh_tunnel() {
    let dir = TempDir::new().unwrap();
    let files = trusted_host_keys(dir.path()).await;
    let ssh = ssh_config(SshAuth::Password);
    let tunnel = open(&ssh, Some("meridian"), "postgres", 5432, &files)
        .await
        .expect("tunnel");
    let (cfg, pw) = pg_config();
    let d = PostgresDriver::connect(&cfg, pw, Some(tunnel.local_addr()))
        .await
        .expect("PostgreSQL via le tunnel");
    cancel_scenario(std::sync::Arc::new(d), "SELECT pg_sleep(30)").await;
}
