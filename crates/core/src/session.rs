use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use tokio::sync::RwLock;

use crate::driver::connect::{connect, Connected, Credentials};
use crate::driver::Driver;
use crate::error::{CoreError, Result};
use crate::ssh::HostKeyFiles;
use crate::store::ConnectionConfig;

/// Connexions ouvertes (driver et tunnel SSH), indexées par identifiant de session.
#[derive(Default)]
pub struct SessionManager {
    sessions: RwLock<HashMap<String, Connected>>,
}

impl SessionManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ouvre une connexion et renvoie l'identifiant de session.
    pub async fn open(
        &self,
        cfg: &ConnectionConfig,
        creds: Credentials,
        host_keys: &HostKeyFiles,
    ) -> Result<String> {
        let connected = connect(cfg, creds, host_keys).await?;
        let id = uuid::Uuid::new_v4().to_string();
        self.sessions.write().await.insert(id.clone(), connected);
        Ok(id)
    }

    pub async fn driver(&self, session_id: &str) -> Result<Arc<dyn Driver>> {
        self.sessions
            .read()
            .await
            .get(session_id)
            .map(|c| c.driver.clone())
            .ok_or_else(|| CoreError::NotFound(format!("Session inconnue : {session_id}")))
    }

    /// Adresse locale du tunnel SSH de la session, s'il y en a un.
    pub async fn tunnel_addr(&self, session_id: &str) -> Option<SocketAddr> {
        self.sessions
            .read()
            .await
            .get(session_id)?
            .tunnel
            .as_ref()
            .map(|t| t.local_addr())
    }

    /// Ferme une session (et son tunnel) ; sans effet si elle n'existe pas.
    /// Les instructions en cours sont interrompues avant : sinon elles
    /// continueraient sur une connexion que plus rien ne peut atteindre.
    pub async fn close(&self, session_id: &str) {
        if let Ok(driver) = self.driver(session_id).await {
            driver.close_all_channels().await;
        }
        self.sessions.write().await.remove(session_id);
    }
}
