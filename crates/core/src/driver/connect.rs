use std::sync::Arc;
use std::time::Duration;

use super::mysql::MySqlDriver;
use super::postgres::PostgresDriver;
use super::sqlite::SqliteDriver;
use super::Driver;
use crate::error::{CoreError, Result};
use crate::store::{ConnectionConfig, Engine};

/// Délai maximal d'ouverture d'une connexion réseau.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Ouvre un driver à partir d'une configuration de connexion.
pub async fn connect(cfg: &ConnectionConfig, password: Option<String>) -> Result<Arc<dyn Driver>> {
    connect_with_timeout(cfg, password, CONNECT_TIMEOUT).await
}

/// Comme [`connect`], avec un délai explicite pour les moteurs réseau.
pub async fn connect_with_timeout(
    cfg: &ConnectionConfig,
    password: Option<String>,
    timeout: Duration,
) -> Result<Arc<dyn Driver>> {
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
            Ok(Arc::new(driver))
        }
        Engine::Postgres | Engine::MySql => {
            let host = cfg
                .host
                .as_deref()
                .filter(|h| !h.trim().is_empty())
                .ok_or_else(|| CoreError::Invalid("Aucun hôte n'est renseigné".into()))?
                .to_string();
            let port = cfg.port.unwrap_or(if cfg.engine == Engine::Postgres {
                5432
            } else {
                3306
            });
            let open = async {
                let driver: Arc<dyn Driver> = match cfg.engine {
                    Engine::Postgres => {
                        Arc::new(PostgresDriver::connect(cfg, password, None).await?)
                    }
                    _ => Arc::new(MySqlDriver::connect(cfg, password, None).await?),
                };
                Ok(driver)
            };
            match tokio::time::timeout(timeout, open).await {
                Ok(r) => r,
                Err(_) => Err(CoreError::Connection(format!(
                    "Délai de connexion dépassé ({} s) vers {host}:{port}",
                    timeout.as_secs().max(1)
                ))),
            }
        }
    }
}
