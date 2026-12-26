use std::sync::Arc;
use std::time::Duration;

use super::mysql::{self, MySqlDriver};
use super::postgres::{self, PostgresDriver};
use super::sqlite::SqliteDriver;
use super::Driver;
use crate::error::{CoreError, Result};
use crate::ssh::{open_tunnel, HostKeyFiles, Tunnel};
use crate::store::{ConnectionConfig, Engine, DEFAULT_SSH_PORT};

/// Délai maximal d'ouverture d'une connexion réseau.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Secrets d'une connexion, lus dans le Trousseau par l'appelant.
#[derive(Debug, Clone, Default)]
pub struct Credentials {
    /// Mot de passe de la base.
    pub db_password: Option<String>,
    /// Mot de passe SSH, ou phrase secrète de la clé privée.
    pub ssh_secret: Option<String>,
}

/// Driver ouvert, avec le tunnel SSH qui le porte (lâché avec lui).
pub struct Connected {
    pub driver: Arc<dyn Driver>,
    pub tunnel: Option<Tunnel>,
}

/// Ouvre un driver à partir d'une configuration de connexion.
pub async fn connect(
    cfg: &ConnectionConfig,
    creds: Credentials,
    host_keys: &HostKeyFiles,
) -> Result<Connected> {
    connect_with_timeout(cfg, creds, host_keys, CONNECT_TIMEOUT).await
}

/// Comme [`connect`], avec un délai explicite pour les moteurs réseau
/// (tunnel SSH, authentification et base compris).
pub async fn connect_with_timeout(
    cfg: &ConnectionConfig,
    creds: Credentials,
    host_keys: &HostKeyFiles,
    timeout: Duration,
) -> Result<Connected> {
    match cfg.engine {
        Engine::Sqlite => {
            let path = cfg.file.clone().ok_or_else(|| {
                CoreError::Connection("Aucun fichier SQLite n'est renseigné".into())
            })?;
            // `open` est bloquant (verrou possible) : hors du runtime async.
            let driver = tokio::task::spawn_blocking(move || SqliteDriver::open(&path))
                .await
                .map_err(|e| {
                    CoreError::Connection(format!("L'ouverture de la base a été interrompue : {e}"))
                })??;
            Ok(Connected {
                driver: Arc::new(driver),
                tunnel: None,
            })
        }
        Engine::Postgres | Engine::MySql => {
            let host = cfg
                .host
                .as_deref()
                .filter(|h| !h.trim().is_empty())
                .ok_or_else(|| CoreError::Invalid("Aucun hôte n'est renseigné".into()))?
                .to_string();
            let port = cfg.port.unwrap_or(if cfg.engine == Engine::Postgres {
                postgres::DEFAULT_PORT
            } else {
                mysql::DEFAULT_PORT
            });
            let open = async {
                let tunnel = match &cfg.ssh {
                    Some(ssh) => Some(
                        open_tunnel(ssh, creds.ssh_secret.as_deref(), &host, port, host_keys)
                            .await?,
                    ),
                    None => None,
                };
                let via = tunnel.as_ref().map(Tunnel::local_addr);
                let password = creds.db_password;
                // En cas d'erreur, `tunnel` est lâché et la session SSH coupée.
                let driver: Arc<dyn Driver> = match cfg.engine {
                    Engine::Postgres => {
                        Arc::new(PostgresDriver::connect(cfg, password, via).await?)
                    }
                    _ => Arc::new(MySqlDriver::connect(cfg, password, via).await?),
                };
                Ok(Connected { driver, tunnel })
            };
            match tokio::time::timeout(timeout, open).await {
                Ok(r) => r,
                Err(_) => {
                    let via = cfg.ssh.as_ref().map_or(String::new(), |s| {
                        format!(" via SSH {}:{}", s.host, s.port.unwrap_or(DEFAULT_SSH_PORT))
                    });
                    Err(CoreError::Connection(format!(
                        "Délai de connexion dépassé ({} s) vers {host}:{port}{via}",
                        timeout.as_secs().max(1)
                    )))
                }
            }
        }
    }
}
