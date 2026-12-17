use std::sync::Arc;

use super::sqlite::SqliteDriver;
use super::Driver;
use crate::error::{CoreError, Result};
use crate::store::{ConnectionConfig, Engine};

/// Ouvre un driver à partir d'une configuration de connexion.
pub async fn connect(cfg: &ConnectionConfig, _password: Option<String>) -> Result<Arc<dyn Driver>> {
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
        Engine::Postgres | Engine::MySql => Err(CoreError::Unsupported(
            "Ce moteur arrive à l'étape 2".into(),
        )),
    }
}
