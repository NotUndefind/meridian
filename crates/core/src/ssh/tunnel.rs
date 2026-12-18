//! Tunnel SSH local : `127.0.0.1:<éphémère>` → bastion → `remote_host:remote_port`.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client::{self, AuthResult, Handle};
use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::Disconnect;
use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};

use super::known_hosts::{check_host_key, host_key_info, HostKeyFiles, HostKeyInfo, HostKeyStatus};
use crate::error::{CoreError, Result};
use crate::store::{SshAuth, SshConfig, DEFAULT_SSH_PORT};

/// Verdict sur la clé présentée par le serveur, rangé par le handler.
type Verdict = Arc<Mutex<Option<(Result<HostKeyStatus>, HostKeyInfo)>>>;

struct Client {
    files: HostKeyFiles,
    host: String,
    port: u16,
    verdict: Verdict,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        // Un certificat d'hôte n'est pas géré : on vérifie la clé qu'il porte.
        let key = match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(cert) => {
                russh::keys::PublicKey::from(cert.public_key().clone())
            }
        };
        let info = host_key_info(&self.host, self.port, &key);
        // Lecture des fichiers impossible : refus, l'erreur est remontée telle quelle.
        let status = check_host_key(&self.files, &self.host, self.port, &key);
        let accept = matches!(status, Ok(HostKeyStatus::Known));
        *self.verdict.lock().unwrap() = Some((status, info));
        Ok(accept)
    }
}

/// Tunnel ouvert ; fermé (écoute arrêtée, session SSH coupée) quand il est lâché.
pub struct Tunnel {
    local_addr: SocketAddr,
    handle: Arc<Handle<Client>>,
    listener: JoinHandle<()>,
    /// Runtime d'ouverture : `Drop` peut venir d'un thread sans runtime tokio.
    runtime: tokio::runtime::Handle,
}

impl Tunnel {
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        // Abandonner la tâche d'écoute lâche aussi son `JoinSet` : les relais
        // en cours sont annulés.
        self.listener.abort();
        // Lâcher le `Handle` ne termine pas la session russh : on la coupe.
        let handle = self.handle.clone();
        self.runtime.spawn(async move {
            let _ = handle.disconnect(Disconnect::ByApplication, "", "fr").await;
        });
    }
}

fn expand_home(path: &std::path::Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => dirs::home_dir()
            .map(|h| h.join(rest))
            .unwrap_or_else(|| path.to_path_buf()),
        Err(_) => path.to_path_buf(),
    }
}

fn host_key_error(status: HostKeyStatus, info: HostKeyInfo, host: &str, port: u16) -> CoreError {
    match status {
        HostKeyStatus::Changed { file, line } => CoreError::SshHostKeyChanged(format!(
            "La clé de l'hôte SSH {host}:{port} a changé (ligne {line} de {}). Connexion refusée : vérifie auprès de l'administrateur du serveur, puis retire l'ancienne ligne de ce fichier.",
            file.display()
        )),
        HostKeyStatus::Revoked { file, line } => CoreError::SshHostKeyRevoked(format!(
            "La clé de l'hôte SSH {host}:{port} est révoquée (ligne {line} de {}). Connexion refusée.",
            file.display()
        )),
        HostKeyStatus::Unknown | HostKeyStatus::Known => CoreError::SshUnknownHost(info),
    }
}

/// Mot de passe à envoyer : jamais un mot de passe vide par défaut.
fn password_secret<'a>(ssh: &SshConfig, secret: Option<&'a str>, port: u16) -> Result<&'a str> {
    match secret {
        Some(s) if !s.is_empty() => Ok(s),
        _ => Err(CoreError::Connection(format!(
            "Mot de passe SSH manquant pour {}@{}:{port}",
            ssh.user, ssh.host
        ))),
    }
}

async fn authenticate(
    handle: &mut Handle<Client>,
    ssh: &SshConfig,
    secret: Option<&str>,
    port: u16,
) -> Result<()> {
    let ssh_err = |e: russh::Error| {
        CoreError::Connection(format!("Erreur SSH avec {}:{port} : {e}", ssh.host))
    };
    let result: AuthResult = match &ssh.auth {
        SshAuth::Password => handle
            .authenticate_password(&ssh.user, password_secret(ssh, secret, port)?)
            .await
            .map_err(ssh_err)?,
        SshAuth::Key { path } => {
            let path = expand_home(path);
            if !path.exists() {
                return Err(CoreError::Connection(format!(
                    "Clé SSH introuvable : {}",
                    path.display()
                )));
            }
            let key = russh::keys::load_secret_key(&path, secret).map_err(|e| match e {
                russh::keys::Error::KeyIsEncrypted => CoreError::Connection(format!(
                    "La clé SSH {} est protégée : renseigne sa phrase secrète.",
                    path.display()
                )),
                e if secret.is_some() => CoreError::Connection(format!(
                    "Phrase secrète incorrecte ou clé SSH illisible : {e}"
                )),
                e => CoreError::Connection(format!("Clé SSH illisible : {} ({e})", path.display())),
            })?;
            let hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(ssh_err)?
                .flatten();
            handle
                .authenticate_publickey(&ssh.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
                .await
                .map_err(ssh_err)?
        }
    };
    if result.success() {
        Ok(())
    } else {
        Err(CoreError::Connection(format!(
            "Authentification SSH refusée pour {}@{}:{port}",
            ssh.user, ssh.host
        )))
    }
}

/// Ouvre un tunnel vers `remote_host:remote_port` (nom vu depuis le serveur SSH).
///
/// La clé d'hôte doit être connue ; sinon `SshUnknownHost` (à confirmer),
/// `SshHostKeyChanged` ou `SshHostKeyRevoked`. Une sonde `direct-tcpip` vérifie
/// que le serveur SSH joint la cible (TCP seulement : protocole, authentification
/// et TLS de la base sont l'affaire du driver).
pub async fn open_tunnel(
    ssh: &SshConfig,
    secret: Option<&str>,
    remote_host: &str,
    remote_port: u16,
    files: &HostKeyFiles,
) -> Result<Tunnel> {
    let host = ssh.host.as_str();
    let port = ssh.port.unwrap_or(DEFAULT_SSH_PORT);
    let config = Arc::new(client::Config {
        keepalive_interval: Some(Duration::from_secs(30)),
        inactivity_timeout: None,
        ..Default::default()
    });
    let verdict: Verdict = Arc::default();
    let handler = Client {
        files: HostKeyFiles {
            user: files.user.clone(),
            app: files.app.clone(),
        },
        host: host.to_string(),
        port,
        verdict: verdict.clone(),
    };
    let mut handle = match client::connect(config, (host, port), handler).await {
        Ok(h) => h,
        Err(e) => {
            let checked = verdict.lock().unwrap().take();
            return Err(match checked {
                Some((Err(read_err), _)) => read_err,
                Some((Ok(status), info)) if status != HostKeyStatus::Known => {
                    host_key_error(status, info, host, port)
                }
                _ => {
                    CoreError::Connection(format!("Connexion SSH à {host}:{port} impossible : {e}"))
                }
            });
        }
    };

    authenticate(&mut handle, ssh, secret, port).await?;

    let probe = handle
        .channel_open_direct_tcpip(remote_host, remote_port as u32, "127.0.0.1", 0)
        .await
        .map_err(|e| {
            CoreError::Connection(format!(
                "Le serveur SSH {host}:{port} n'a pas pu joindre {remote_host}:{remote_port} : {e}"
            ))
        })?;
    let _ = probe.close().await;

    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| {
        CoreError::Connection(format!(
            "Ouverture du port local du tunnel impossible : {e}"
        ))
    })?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| CoreError::Connection(format!("Port local du tunnel inconnu : {e}")))?;

    let handle = Arc::new(handle);
    let accept_handle = handle.clone();
    let remote_host = remote_host.to_string();
    let task = tokio::spawn(async move {
        // Relais par client, annulés avec la tâche d'écoute.
        let mut relays = JoinSet::new();
        loop {
            while relays.try_join_next().is_some() {}
            let (mut socket, peer) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(_) => {
                    // Ex. trop de fichiers ouverts : on souffle avant de réessayer.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let handle = accept_handle.clone();
            let remote_host = remote_host.clone();
            relays.spawn(async move {
                // Un canal refusé ne ferme que ce client.
                let Ok(channel) = handle
                    .channel_open_direct_tcpip(
                        remote_host,
                        remote_port as u32,
                        peer.ip().to_string(),
                        peer.port() as u32,
                    )
                    .await
                else {
                    return;
                };
                let mut stream = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut socket, &mut stream).await;
            });
        }
    });

    Ok(Tunnel {
        local_addr,
        handle,
        listener: task,
        runtime: tokio::runtime::Handle::current(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> SshConfig {
        SshConfig {
            host: "bastion".into(),
            port: Some(2222),
            user: "me".into(),
            auth: SshAuth::Password,
        }
    }

    #[test]
    fn missing_or_empty_password_fails_before_auth() {
        for secret in [None, Some("")] {
            match password_secret(&cfg(), secret, 2222) {
                Err(CoreError::Connection(m)) => {
                    assert_eq!(m, "Mot de passe SSH manquant pour me@bastion:2222")
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(password_secret(&cfg(), Some("pw"), 2222).unwrap(), "pw");
    }
}
