use std::path::{Path, PathBuf};

use base64::Engine;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

use russh::keys::HashAlg;
use russh::keys::PublicKey;

#[derive(Clone)]
pub struct HostKeyFiles {
    pub user: Option<PathBuf>,
    pub app: PathBuf,
}

impl HostKeyFiles {
    /// `~/.ssh/known_hosts` (lu seulement) et `<app_dir>/known_hosts` (écrit).
    pub fn system(app_dir: &Path) -> Self {
        Self {
            user: dirs::home_dir().map(|h| h.join(".ssh").join("known_hosts")),
            app: app_dir.join("known_hosts"),
        }
    }

    fn all(&self) -> impl Iterator<Item = &PathBuf> {
        self.user.iter().chain(std::iter::once(&self.app))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostKeyInfo {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    pub public_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyStatus {
    Known,
    Unknown,
    Changed { file: PathBuf, line: usize },
    Revoked { file: PathBuf, line: usize },
}

struct KnownEntry {
    line: usize,
    revoked: bool,
    key: PublicKey,
}

pub(super) fn host_key_info(host: &str, port: u16, key: &PublicKey) -> HostKeyInfo {
    HostKeyInfo {
        host: host.to_string(),
        port,
        algorithm: key.algorithm().to_string(),
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
        public_key: key.to_openssh().unwrap_or_default(),
    }
}

/// Cible OpenSSH : `host` pour le port 22, sinon `[host]:port`.
fn target(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    }
}

fn glob(pattern: &[char], text: &[char]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some(('*', rest)) => (0..=text.len()).any(|i| glob(rest, &text[i..])),
        Some(('?', rest)) => !text.is_empty() && glob(rest, &text[1..]),
        Some((c, rest)) => text.first() == Some(c) && glob(rest, &text[1..]),
    }
}

fn single_pattern_matches(pattern: &str, target: &str) -> bool {
    if let Some(rest) = pattern.strip_prefix("|1|") {
        let mut parts = rest.split('|');
        let (Some(salt), Some(hash), None) = (parts.next(), parts.next(), parts.next()) else {
            return false;
        };
        let b64 = base64::engine::general_purpose::STANDARD;
        let (Ok(salt), Ok(hash)) = (b64.decode(salt), b64.decode(hash)) else {
            return false;
        };
        let Ok(mut mac) = Hmac::<sha1::Sha1>::new_from_slice(&salt) else {
            return false;
        };
        mac.update(target.as_bytes());
        return mac.verify_slice(&hash).is_ok();
    }
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = target.to_lowercase().chars().collect();
    glob(&p, &t)
}

fn host_pattern_matches(patterns: &str, target: &str) -> bool {
    let mut positive = false;
    for pattern in patterns.split(',').filter(|p| !p.is_empty()) {
        if let Some(neg) = pattern.strip_prefix('!') {
            if single_pattern_matches(neg, target) {
                return false;
            }
        } else if single_pattern_matches(pattern, target) {
            positive = true;
        }
    }
    positive
}

fn matching_keys(content: &str, host: &str, port: u16) -> Vec<KnownEntry> {
    // OpenSSH passe le nom en minuscules avant de le hacher.
    let target = target(host, port).to_lowercase();
    let mut out = Vec::new();
    for (idx, raw) in content.lines().enumerate() {
        let mut tokens = raw.split_whitespace().peekable();
        let Some(first) = tokens.peek().copied() else {
            continue;
        };
        if first.starts_with('#') {
            continue;
        }
        let mut revoked = false;
        if first.starts_with('@') {
            if first != "@revoked" {
                continue;
            }
            revoked = true;
            tokens.next();
        }
        let (Some(patterns), Some(algo), Some(b64)) = (tokens.next(), tokens.next(), tokens.next())
        else {
            continue;
        };
        if !host_pattern_matches(patterns, &target) {
            continue;
        }
        if let Ok(key) = PublicKey::from_openssh(&format!("{algo} {b64}")) {
            out.push(KnownEntry {
                line: idx + 1,
                revoked,
                key,
            });
        }
    }
    out
}

fn read_file(path: &Path) -> Result<String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(CoreError::Io(format!(
            "Lecture de {} impossible : {e}",
            path.display()
        ))),
    }
}

fn same_key(a: &PublicKey, b: &PublicKey) -> bool {
    a.key_data() == b.key_data()
}

pub(super) fn check_host_key(
    files: &HostKeyFiles,
    host: &str,
    port: u16,
    key: &PublicKey,
) -> Result<HostKeyStatus> {
    let mut changed: Option<(PathBuf, usize)> = None;
    let mut known = false;
    for path in files.all() {
        let content = read_file(path)?;
        for entry in matching_keys(&content, host, port) {
            if entry.revoked {
                if same_key(&entry.key, key) {
                    return Ok(HostKeyStatus::Revoked {
                        file: path.clone(),
                        line: entry.line,
                    });
                }
            } else if entry.key.algorithm() == key.algorithm() {
                if same_key(&entry.key, key) {
                    known = true;
                } else if changed.is_none() {
                    changed = Some((path.clone(), entry.line));
                }
            }
        }
    }
    Ok(match (changed, known) {
        (Some((file, line)), _) => HostKeyStatus::Changed { file, line },
        (None, true) => HostKeyStatus::Known,
        (None, false) => HostKeyStatus::Unknown,
    })
}

pub fn trust_host_key(files: &HostKeyFiles, host: &str, port: u16, public_key: &str) -> Result<()> {
    if host.is_empty()
        || host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || ",*?!#|[]".contains(c))
    {
        return Err(CoreError::Invalid(format!(
            "Nom d'hôte SSH invalide : {host}"
        )));
    }
    let key = PublicKey::from_openssh(public_key)
        .map_err(|_| CoreError::Invalid("Clé d'hôte SSH illisible".into()))?;
    if let HostKeyStatus::Revoked { .. } = check_host_key(files, host, port, &key)? {
        return Err(CoreError::Invalid(
            "Cette clé d'hôte SSH est révoquée : elle ne peut pas être approuvée.".into(),
        ));
    }
    russh::keys::known_hosts::learn_known_hosts_path(host, port, &key, &files.app)
        .map_err(|e| CoreError::Io(format!("Enregistrement de la clé d'hôte impossible : {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use hmac::{Hmac, Mac};
    use std::fs;
    use tempfile::TempDir;

    const ED_A: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIIrPreuz/28ywUr6IQA3Dtq8oTQ6I2q594UH3+Sawpv7";
    const ED_B: &str = "AAAAC3NzaC1lZDI1NTE5AAAAID5vKQxT/Pfc5h2QIxQqNiRwtLpZrDxlBzou2S8of/qN";
    const RSA_A: &str = "AAAAB3NzaC1yc2EAAAADAQABAAABAQCoqcWaxQDe4ak7S4QfK/uH4pFQOVtJZt5tBdpdNonj9kwPWg6q1RK3MDRtBntm1kBA3tC7nBlC9UhK9emrIgSDciBLaERZxFiZYVf5+7R9hPkTTQLSdoxQZ/yxxBZGev77VPODLM6XNgBSLlz6i388ea6eFVEuRsKJU5cRWqgQKRas30n8GUt2twBhKCzRmcBtl3T1/M/WPYEpH4nugj3Fvy6ZVbKHx6Jjiawhjs+jVcIkDYuZiEgUtkiqY6y5AIkD2jVnjzgPv5WGY2+4irKzVZkw/T7pAMQF3JO+wL6lOGEqf3umY2SL4pmDTxKC4yN1rKRpiEZZyGubjd7YuWL5";

    fn key(b64: &str) -> PublicKey {
        let alg = if b64.starts_with("AAAAC3") {
            "ssh-ed25519"
        } else {
            "ssh-rsa"
        };
        PublicKey::from_openssh(&format!("{alg} {b64}")).unwrap()
    }

    struct Env {
        _dir: TempDir,
        user: PathBuf,
        app: PathBuf,
        files: HostKeyFiles,
    }

    fn env(user: Option<&str>, app: Option<&str>) -> Env {
        let dir = TempDir::new().unwrap();
        let user_p = dir.path().join("user_known_hosts");
        let app_p = dir.path().join("app").join("known_hosts");
        if let Some(c) = user {
            fs::write(&user_p, c).unwrap();
        }
        if let Some(c) = app {
            fs::create_dir_all(app_p.parent().unwrap()).unwrap();
            fs::write(&app_p, c).unwrap();
        }
        let files = HostKeyFiles {
            user: Some(user_p.clone()),
            app: app_p.clone(),
        };
        Env {
            _dir: dir,
            user: user_p,
            app: app_p,
            files,
        }
    }

    #[test]
    fn unknown_when_files_absent() {
        let e = env(None, None);
        let files = HostKeyFiles {
            user: None,
            app: e.app.clone(),
        };
        assert_eq!(
            check_host_key(&files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Unknown
        );
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn known_in_user_file_port_22_and_bracketed_port() {
        let e = env(
            Some(&format!(
                "host ssh-ed25519 {ED_A}\n[host]:2222 ssh-ed25519 {ED_B}\n"
            )),
            None,
        );
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
        assert_eq!(
            check_host_key(&e.files, "host", 2222, &key(ED_B)).unwrap(),
            HostKeyStatus::Known
        );
        let e = env(Some(&format!("[host]:2222 ssh-ed25519 {ED_A}\n")), None);
        assert_eq!(
            check_host_key(&e.files, "host", 2222, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn hashed_host_is_matched() {
        let salt = b"0123456789abcdefghij";
        let mut mac = Hmac::<sha1::Sha1>::new_from_slice(salt).unwrap();
        mac.update(b"[host]:2222");
        let b64 = base64::engine::general_purpose::STANDARD;
        let hash = b64.encode(mac.finalize().into_bytes());
        let line = format!("|1|{}|{} ssh-ed25519 {ED_A}\n", b64.encode(salt), hash);
        let e = env(Some(&line), None);
        assert_eq!(
            check_host_key(&e.files, "host", 2222, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn hashed_host_is_matched_case_insensitively() {
        let salt = b"0123456789abcdefghij";
        let mut mac = Hmac::<sha1::Sha1>::new_from_slice(salt).unwrap();
        mac.update(b"host");
        let b64 = base64::engine::general_purpose::STANDARD;
        let hash = b64.encode(mac.finalize().into_bytes());
        let line = format!("|1|{}|{} ssh-ed25519 {ED_A}\n", b64.encode(salt), hash);
        let e = env(Some(&line), None);
        assert_eq!(
            check_host_key(&e.files, "HOST", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
        assert_eq!(
            check_host_key(&e.files, "HOST", 22, &key(ED_B)).unwrap(),
            HostKeyStatus::Changed {
                file: e.user.clone(),
                line: 1
            }
        );
    }

    #[test]
    fn same_algorithm_different_key_is_changed() {
        let e = env(
            None,
            Some(&format!("# commentaire\nhost ssh-ed25519 {ED_B}\n")),
        );
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Changed {
                file: e.app.clone(),
                line: 2
            }
        );
    }

    #[test]
    fn other_algorithm_is_unknown_not_changed() {
        let e = env(Some(&format!("host ssh-rsa {RSA_A}\n")), None);
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Unknown
        );
    }

    #[test]
    fn changed_wins_over_known_elsewhere() {
        let e = env(
            Some(&format!("host ssh-ed25519 {ED_B}\n")),
            Some(&format!("host ssh-ed25519 {ED_A}\n")),
        );
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Changed {
                file: e.user.clone(),
                line: 1
            }
        );
    }

    #[test]
    fn messy_file_is_tolerated() {
        let content = format!(
            "@cert-authority * ssh-ed25519 {ED_B}\nhost\tssh-ed25519\t{ED_A}\nhost ssh-ed25519 pas-du-base64\nhost sk-ssh-ed25519@openssh.com AAAA\n\n"
        );
        let e = env(Some(&content), None);
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
    }

    #[test]
    fn revoked_key_is_refused() {
        let e = env(
            Some(&format!("@revoked host ssh-ed25519 {ED_A}\n")),
            Some(&format!("host ssh-ed25519 {ED_A}\n")),
        );
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Revoked {
                file: e.user.clone(),
                line: 1
            }
        );
        let e = env(Some(&format!("@revoked * ssh-ed25519 {ED_A}\n")), None);
        assert!(matches!(
            check_host_key(&e.files, "autre", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Revoked { .. }
        ));
        let e = env(
            Some(&format!("@revoked host ssh-ed25519 {ED_B}\n")),
            Some(&format!("host ssh-ed25519 {ED_A}\n")),
        );
        assert_eq!(
            check_host_key(&e.files, "host", 22, &key(ED_A)).unwrap(),
            HostKeyStatus::Known
        );
    }

    #[test]
    fn wildcard_and_negated_patterns() {
        let m = host_pattern_matches;
        assert!(m("*.example.com", "db.example.com"));
        assert!(m("db?.example.com", "db1.example.com"));
        assert!(m("[db.example.com]:*", "[db.example.com]:2222"));
        assert!(!m("*.example.com,!db.example.com", "db.example.com"));
        assert!(!m("!db.example.com", "other.example.com"));
        assert!(!m("*.example.com", "[db.example.com]:2222"));
    }

    #[test]
    fn trust_appends_to_app_file_only() {
        let e = env(Some(&format!("other ssh-ed25519 {ED_B}\n")), None);
        let before = fs::read_to_string(&e.user).unwrap();
        let k = key(ED_A);
        trust_host_key(&e.files, "host", 2222, &k.to_openssh().unwrap()).unwrap();
        assert!(e.app.exists());
        let written = fs::read_to_string(&e.app).unwrap();
        assert!(written.contains("[host]:2222 ssh-ed25519"), "{written}");
        assert_eq!(
            check_host_key(&e.files, "host", 2222, &k).unwrap(),
            HostKeyStatus::Known
        );
        assert_eq!(fs::read_to_string(&e.user).unwrap(), before);
    }

    #[test]
    fn trust_refuses_revoked_key() {
        let e = env(Some(&format!("@revoked host ssh-ed25519 {ED_A}\n")), None);
        let err =
            trust_host_key(&e.files, "host", 22, &key(ED_A).to_openssh().unwrap()).unwrap_err();
        match err {
            CoreError::Invalid(m) => assert!(m.contains("révoquée"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(!e.app.exists());
    }

    #[test]
    fn trust_rejects_unsafe_host_names() {
        let e = env(None, None);
        let k = key(ED_A).to_openssh().unwrap();
        for bad in [
            "a,b", "a*", "a?", "!a", "#a", "|1|x", "a b", "a\tb", "[a]", "a]", "a\nb", "a\u{7f}b",
            "",
        ] {
            match trust_host_key(&e.files, bad, 22, &k) {
                Err(CoreError::Invalid(m)) => {
                    assert!(m.starts_with("Nom d'hôte SSH invalide"), "{bad:?}: {m}")
                }
                other => panic!("{bad:?}: {other:?}"),
            }
        }
        assert!(!e.app.exists());
        trust_host_key(&e.files, "bastion.example.com", 22, &k).unwrap();
        assert!(e.app.exists());
    }

    #[test]
    fn trust_rejects_garbage_key() {
        let e = env(None, None);
        assert!(matches!(
            trust_host_key(&e.files, "host", 22, "n'importe quoi"),
            Err(CoreError::Invalid(_))
        ));
    }

    #[test]
    fn info_has_sha256_fingerprint() {
        let info = host_key_info("host", 22, &key(ED_A));
        assert!(info.fingerprint.starts_with("SHA256:"));
        assert_eq!(info.algorithm, "ssh-ed25519");
        assert_eq!(info.host, "host");
        assert!(info.public_key.starts_with("ssh-ed25519 "));
    }
}
