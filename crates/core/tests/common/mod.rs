//! Configuration des bases Docker de test (voir `docker-compose.test.yml`).
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use meridian_core::driver::postgres::PostgresDriver;
use meridian_core::driver::Driver;
use meridian_core::error::CoreError;
use meridian_core::model::{QueryChannel, Value};
use meridian_core::ssh::{open_tunnel, trust_host_key, HostKeyFiles};
use meridian_core::store::{ConnectionConfig, SshAuth, SshConfig};
use meridian_core::url::parse_connection_url;

fn config_from_env(var: &str, default: &str) -> (ConnectionConfig, Option<String>) {
    let url = std::env::var(var).unwrap_or_else(|_| default.to_string());
    let parsed = parse_connection_url(&url)
        .unwrap_or_else(|e| panic!("{var} n'est pas une URL de connexion valide : {e}"));
    (parsed.connection, parsed.password)
}

pub fn pg_config() -> (ConnectionConfig, Option<String>) {
    config_from_env(
        "MERIDIAN_TEST_PG",
        "postgres://meridian:meridian@127.0.0.1:55432/meridian",
    )
}

pub fn mysql_config() -> (ConnectionConfig, Option<String>) {
    config_from_env(
        "MERIDIAN_TEST_MYSQL",
        "mysql://meridian:meridian@127.0.0.1:53306/meridian",
    )
}

pub fn mariadb_config() -> (ConnectionConfig, Option<String>) {
    config_from_env(
        "MERIDIAN_TEST_MARIADB",
        "mysql://meridian:meridian@127.0.0.1:53307/meridian",
    )
}

/// Bastion SSH de test (`MERIDIAN_TEST_SSH`, défaut `127.0.0.1:52222`, user `meridian`).
pub fn ssh_config(auth: SshAuth) -> SshConfig {
    let addr = std::env::var("MERIDIAN_TEST_SSH").unwrap_or_else(|_| "127.0.0.1:52222".into());
    let (host, port) = addr
        .rsplit_once(':')
        .unwrap_or_else(|| panic!("MERIDIAN_TEST_SSH doit être de la forme hôte:port : {addr}"));
    SshConfig {
        host: host.to_string(),
        port: Some(port.parse().expect("port SSH de test invalide")),
        user: "meridian".into(),
        auth,
    }
}

/// Chemin d'un fichier de `tests/fixtures/sshd`.
pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sshd")
        .join(name)
}

/// Fichiers `known_hosts` vides (pas de fichier utilisateur).
pub fn empty_host_keys(dir: &Path) -> HostKeyFiles {
    HostKeyFiles {
        user: None,
        app: dir.join("known_hosts"),
    }
}

/// Fichiers `known_hosts` où la clé du bastion de test est déjà approuvée.
pub async fn trusted_host_keys(dir: &Path) -> HostKeyFiles {
    let files = empty_host_keys(dir);
    let ssh = ssh_config(SshAuth::Password);
    match open_tunnel(&ssh, Some("meridian"), "postgres", 5432, &files).await {
        Err(CoreError::SshUnknownHost(info)) => {
            trust_host_key(&files, &info.host, info.port, &info.public_key).unwrap()
        }
        Err(e) => panic!("attendu SshUnknownHost, obtenu {e:?}"),
        Ok(_) => panic!("attendu SshUnknownHost, le tunnel s'est ouvert"),
    }
    files
}

/// Exécute `sql` (plusieurs instructions possibles) sur la base PostgreSQL de
/// test, par une connexion directe hors pilote.
pub async fn pg_batch(sql: &str) {
    let (cfg, password) = pg_config();
    let mut pg = tokio_postgres::Config::new();
    pg.host(cfg.host.as_deref().unwrap_or("127.0.0.1"))
        .port(cfg.port.unwrap_or(5432))
        .user(cfg.user.as_deref().unwrap_or("meridian"))
        .password(password.unwrap_or_default())
        .dbname(cfg.database.as_deref().unwrap_or("meridian"));
    let (client, conn) = pg.connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    client.batch_execute(sql).await.unwrap();
}

/// Exécute `sql` (plusieurs instructions possibles) sur la base MySQL ou
/// MariaDB de test, par une connexion directe hors pilote.
pub async fn mysql_batch(cfg: (ConnectionConfig, Option<String>), sql: &str) {
    use mysql_async::prelude::Queryable;
    let (cfg, password) = cfg;
    let opts = mysql_async::OptsBuilder::default()
        .ip_or_hostname(cfg.host.as_deref().unwrap_or("127.0.0.1"))
        .tcp_port(cfg.port.unwrap_or(3306))
        .user(cfg.user)
        .pass(password)
        .db_name(cfg.database)
        .prefer_socket(false);
    let mut conn = mysql_async::Conn::new(opts).await.unwrap();
    // Instructions séparées par `;` : une requête texte par instruction.
    for stmt in sql.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        conn.query_drop(stmt).await.unwrap();
    }
    conn.disconnect().await.unwrap();
}

fn channel(id: &str) -> QueryChannel {
    QueryChannel {
        id: id.into(),
        database: None,
    }
}

/// Lance `pg_sleep(30)` sur le canal « q », l'annule après 300 ms, puis vérifie
/// l'erreur, le délai et que le canal sert encore.
pub async fn pg_cancel_scenario(d: std::sync::Arc<PostgresDriver>) {
    cancel_scenario(d, "SELECT pg_sleep(30)").await;
}

/// Lance `sleep_sql` (une attente de 30 s) sur le canal « q », l'annule après
/// 300 ms, puis vérifie l'erreur, le délai et que le canal sert encore.
pub async fn cancel_scenario<D: Driver + 'static>(d: std::sync::Arc<D>, sleep_sql: &'static str) {
    let running = tokio::spawn({
        let d = std::sync::Arc::clone(&d);
        async move { d.run(&channel("q"), sleep_sql, 1000).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let started = std::time::Instant::now();
    d.cancel("q").await.unwrap();
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(5), running)
        .await
        .expect("run doit s'arrêter après cancel")
        .unwrap();
    assert!(matches!(outcome, Err(CoreError::Cancelled)), "{outcome:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    let r = d.run(&channel("q"), "SELECT 1", 1000).await.unwrap();
    assert_eq!(r.rows[0][0], Value::Int(1));
}
