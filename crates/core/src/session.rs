use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::RwLock;

use crate::driver::{connect, Driver};
use crate::error::{CoreError, Result};
use crate::store::ConnectionConfig;

/// Pilotes ouverts, indexés par identifiant de session.
#[derive(Default)]
pub struct SessionManager {
    sessions: RwLock<HashMap<String, Arc<dyn Driver>>>,
}

impl SessionManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ouvre une connexion et renvoie l'identifiant de session.
    pub async fn open(&self, cfg: &ConnectionConfig, password: Option<String>) -> Result<String> {
        let driver = connect(cfg, password).await?;
        let id = uuid::Uuid::new_v4().to_string();
        self.sessions.write().await.insert(id.clone(), driver);
        Ok(id)
    }

    pub async fn driver(&self, session_id: &str) -> Result<Arc<dyn Driver>> {
        self.sessions
            .read()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(format!("Session inconnue : {session_id}")))
    }

    /// Ferme une session ; sans effet si elle n'existe pas.
    pub async fn close(&self, session_id: &str) {
        self.sessions.write().await.remove(session_id);
    }
}
