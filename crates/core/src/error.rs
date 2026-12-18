use thiserror::Error;

use crate::ssh::HostKeyInfo;

#[derive(Debug, Clone, PartialEq, Error)]
pub enum CoreError {
    #[error("{0}")]
    Connection(String),
    #[error("{0}")]
    Query(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Corrupt(String),
    #[error("{0}")]
    Invalid(String),
    /// Clé d'hôte SSH absente des `known_hosts` : à faire confirmer.
    #[error("Hôte SSH inconnu : {}:{} ({})", .0.host, .0.port, .0.fingerprint)]
    SshUnknownHost(HostKeyInfo),
    #[error("{0}")]
    SshHostKeyChanged(String),
    #[error("{0}")]
    SshHostKeyRevoked(String),
    /// Requête interrompue à la demande de l'utilisateur.
    #[error("Requête annulée.")]
    Cancelled,
}

impl CoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Connection(_) => "connection",
            Self::Query(_) => "query",
            Self::NotFound(_) => "not_found",
            Self::Unsupported(_) => "unsupported",
            Self::Io(_) => "io",
            Self::Corrupt(_) => "corrupt",
            Self::Invalid(_) => "invalid",
            Self::SshUnknownHost(_) => "ssh_unknown_host",
            Self::SshHostKeyChanged(_) => "ssh_host_key_changed",
            Self::SshHostKeyRevoked(_) => "ssh_host_key_revoked",
            Self::Cancelled => "cancelled",
        }
    }

    /// Données structurées pour l'interface : l'`HostKeyInfo` d'un hôte inconnu.
    pub fn details(&self) -> Option<serde_json::Value> {
        match self {
            Self::SshUnknownHost(info) => serde_json::to_value(info).ok(),
            _ => None,
        }
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes() {
        assert_eq!(CoreError::NotFound("x".into()).code(), "not_found");
        assert_eq!(CoreError::Invalid("x".into()).code(), "invalid");
    }

    fn info() -> HostKeyInfo {
        HostKeyInfo {
            host: "bastion".into(),
            port: 2222,
            algorithm: "ssh-ed25519".into(),
            fingerprint: "SHA256:abc".into(),
            public_key: "ssh-ed25519 AAAA".into(),
        }
    }

    #[test]
    fn cancelled_code_and_message() {
        assert_eq!(CoreError::Cancelled.code(), "cancelled");
        assert_eq!(CoreError::Cancelled.to_string(), "Requête annulée.");
    }

    #[test]
    fn ssh_error_codes() {
        assert_eq!(CoreError::SshUnknownHost(info()).code(), "ssh_unknown_host");
        assert_eq!(
            CoreError::SshHostKeyChanged("x".into()).code(),
            "ssh_host_key_changed"
        );
        assert_eq!(
            CoreError::SshHostKeyRevoked("x".into()).code(),
            "ssh_host_key_revoked"
        );
    }

    #[test]
    fn ssh_unknown_host_message_and_details() {
        let e = CoreError::SshUnknownHost(info());
        assert_eq!(
            e.to_string(),
            "Hôte SSH inconnu : bastion:2222 (SHA256:abc)"
        );
        let d = e.details().unwrap();
        assert_eq!(d["host"], "bastion");
        assert_eq!(d["port"], 2222);
        assert_eq!(d["fingerprint"], "SHA256:abc");
        assert_eq!(d["public_key"], "ssh-ed25519 AAAA");
        assert_eq!(CoreError::SshHostKeyChanged("x".into()).details(), None);
        assert_eq!(CoreError::Connection("x".into()).details(), None);
    }
}
