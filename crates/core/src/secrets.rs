//! Stockage des secrets (mots de passe) : Trousseau macOS ou mémoire (tests).

use std::collections::HashMap;
use std::sync::Mutex;

use crate::error::{CoreError, Result};

pub const KEYCHAIN_SERVICE: &str = "com.julesbourin.meridian";

/// Clé du mot de passe de base de données d'une connexion.
pub fn db_password_key(connection_id: &str) -> String {
    format!("{connection_id}/db")
}

/// Clé du secret SSH d'une connexion : mot de passe SSH ou phrase secrète de la clé.
pub fn ssh_secret_key(connection_id: &str) -> String {
    format!("{connection_id}/ssh")
}

pub trait SecretStore: Send + Sync {
    /// Secret absent → `Ok(None)`.
    fn get(&self, key: &str) -> Result<Option<String>>;
    fn set(&self, key: &str, secret: &str) -> Result<()>;
    /// Secret absent → `Ok(())`.
    fn delete(&self, key: &str) -> Result<()>;
}

#[derive(Default)]
pub struct MemorySecrets {
    map: Mutex<HashMap<String, String>>,
}

impl MemorySecrets {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl SecretStore for MemorySecrets {
    fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.lock().get(key).cloned())
    }
    fn set(&self, key: &str, secret: &str) -> Result<()> {
        self.lock().insert(key.to_string(), secret.to_string());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.lock().remove(key);
        Ok(())
    }
}

pub struct KeychainSecrets;

fn keychain_err(e: keyring::Error) -> CoreError {
    CoreError::Io(format!("Trousseau : {e}"))
}

fn entry(key: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, key).map_err(keychain_err)
}

impl SecretStore for KeychainSecrets {
    fn get(&self, key: &str) -> Result<Option<String>> {
        match entry(key)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_err(e)),
        }
    }
    fn set(&self, key: &str, secret: &str) -> Result<()> {
        entry(key)?.set_password(secret).map_err(keychain_err)
    }
    fn delete(&self, key: &str) -> Result<()> {
        match entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_err(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_format() {
        assert_eq!(db_password_key("abc"), "abc/db");
    }

    #[test]
    fn memory_store_set_get_delete() {
        let s = MemorySecrets::default();
        assert_eq!(s.get("k").unwrap(), None);
        s.set("k", "v").unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some("v"));
        s.delete("k").unwrap();
        s.delete("k").unwrap();
        assert_eq!(s.get("k").unwrap(), None);
    }

    #[test]
    fn memory_store_keeps_unicode() {
        let s = MemorySecrets::default();
        s.set("k", "pâss 🚀 \"'").unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some("pâss 🚀 \"'"));
    }

    #[test]
    #[ignore = "keychain"]
    fn keychain_roundtrip() {
        let s = KeychainSecrets;
        let k = "meridian-test/db";
        s.delete(k).unwrap();
        assert_eq!(s.get(k).unwrap(), None);
        s.set(k, "v").unwrap();
        assert_eq!(s.get(k).unwrap().as_deref(), Some("v"));
        s.delete(k).unwrap();
        s.delete(k).unwrap();
        assert_eq!(s.get(k).unwrap(), None);
    }
}
