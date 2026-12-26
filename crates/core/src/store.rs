//! Persistance des connexions et groupes (`connections.json`). Aucun secret ici.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

const FILE_NAME: &str = "connections.json";
const FILE_VERSION: u32 = 2;

/// Port SSH utilisé quand `SshConfig::port` est vide.
pub const DEFAULT_SSH_PORT: u16 = 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Postgres,
    #[serde(rename = "mysql")]
    MySql,
    Sqlite,
}

/// Mode SSL d'une connexion réseau.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SslMode {
    #[default]
    Off,
    Verify,
    NoVerify,
}

impl<'de> Deserialize<'de> for SslMode {
    /// Accepte `"off" | "verify" | "no_verify"` et les booléens hérités
    /// (`true` → `Verify`, `false` → `Off`).
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Text(String),
        }
        match Raw::deserialize(d)? {
            Raw::Bool(true) => Ok(SslMode::Verify),
            Raw::Bool(false) => Ok(SslMode::Off),
            Raw::Text(t) => match t.as_str() {
                "off" => Ok(SslMode::Off),
                "verify" => Ok(SslMode::Verify),
                "no_verify" => Ok(SslMode::NoVerify),
                other => Err(serde::de::Error::custom(format!(
                    "mode SSL inconnu : {other}"
                ))),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SshConfig {
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    pub user: String,
    pub auth: SshAuth,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum SshAuth {
    Password,
    Key { path: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectionConfig {
    pub id: String,
    pub name: String,
    pub engine: Engine,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub file: Option<PathBuf>,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub ssl: SslMode,
    #[serde(default)]
    pub ssh: Option<SshConfig>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
struct FileContent {
    version: u32,
    #[serde(default)]
    connections: Vec<ConnectionConfig>,
    #[serde(default)]
    groups: Vec<Group>,
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    connections: Vec<ConnectionConfig>,
    groups: Vec<Group>,
    /// Vrai si le fichier existant est illisible et n'a pas pu être sauvegardé :
    /// `save` refuse alors d'écraser les données de l'utilisateur.
    backup_failed: bool,
    /// Vrai si le fichier vient d'une version plus récente : jamais écrasé.
    newer_format: bool,
}

/// Dossier de données de l'application.
pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("com.julesbourin.meridian")
}

/// Écrit `value` en JSON dans `dir/file_name` : fichier `.tmp` puis rename (atomique).
pub(crate) fn write_json_atomic(
    dir: &Path,
    file_name: &str,
    value: &impl serde::Serialize,
) -> Result<()> {
    let io = |e: std::io::Error| CoreError::Io(e.to_string());
    std::fs::create_dir_all(dir).map_err(io)?;
    let json = serde_json::to_string_pretty(value).map_err(|e| CoreError::Io(e.to_string()))?;
    let tmp = dir.join(format!("{file_name}.tmp"));
    std::fs::write(&tmp, json).map_err(io)?;
    std::fs::rename(&tmp, dir.join(file_name)).map_err(io)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Store {
    /// N'échoue jamais : fichier absent → store vide ; illisible ou corrompu → store
    /// vide et copie du fichier d'origine dans `connections.json.bak` (si la copie
    /// échoue, `save` refusera d'écraser l'original).
    pub fn load(dir: &Path) -> Store {
        let mut store = Store {
            dir: dir.to_path_buf(),
            connections: vec![],
            groups: vec![],
            backup_failed: false,
            newer_format: false,
        };
        let path = dir.join(FILE_NAME);
        let raw = match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return store,
            Ok(raw) => Some(raw),
            Err(_) => None,
        };
        // Version lue indépendamment du reste : un fichier plus récent qu'on ne sait
        // pas relire n'est ni sauvegardé en .bak ni jamais écrasé.
        #[derive(Deserialize)]
        struct VersionOnly {
            version: u32,
        }
        let version = raw
            .as_deref()
            .and_then(|r| serde_json::from_slice::<VersionOnly>(r).ok())
            .map(|v| v.version);
        store.newer_format = version.is_some_and(|v| v > FILE_VERSION);
        match raw.and_then(|r| serde_json::from_slice::<FileContent>(&r).ok()) {
            Some(content) => {
                store.connections = content.connections;
                store.groups = content.groups;
            }
            None if store.newer_format => {}
            None => {
                store.backup_failed =
                    std::fs::copy(&path, dir.join(format!("{FILE_NAME}.bak"))).is_err();
            }
        }
        store
    }

    pub fn connections(&self) -> &[ConnectionConfig] {
        &self.connections
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn upsert_connection(&mut self, mut c: ConnectionConfig) -> ConnectionConfig {
        if c.id.is_empty() {
            c.id = new_id();
        }
        match self.connections.iter_mut().find(|x| x.id == c.id) {
            Some(existing) => *existing = c.clone(),
            None => self.connections.push(c.clone()),
        }
        c
    }

    pub fn delete_connection(&mut self, id: &str) -> Result<()> {
        let before = self.connections.len();
        self.connections.retain(|c| c.id != id);
        if self.connections.len() == before {
            return Err(CoreError::NotFound(format!("connexion introuvable : {id}")));
        }
        Ok(())
    }

    pub fn upsert_group(&mut self, mut g: Group) -> Group {
        if g.id.is_empty() {
            g.id = new_id();
        }
        match self.groups.iter_mut().find(|x| x.id == g.id) {
            Some(existing) => *existing = g.clone(),
            None => self.groups.push(g.clone()),
        }
        g
    }

    pub fn delete_group(&mut self, id: &str) -> Result<()> {
        let before = self.groups.len();
        self.groups.retain(|g| g.id != id);
        if self.groups.len() == before {
            return Err(CoreError::NotFound(format!("groupe introuvable : {id}")));
        }
        for c in self
            .connections
            .iter_mut()
            .filter(|c| c.group_id.as_deref() == Some(id))
        {
            c.group_id = None;
        }
        Ok(())
    }

    /// Écriture atomique : fichier `.tmp` puis rename.
    pub fn save(&self) -> Result<()> {
        if self.backup_failed {
            return Err(CoreError::Corrupt(format!(
                "{FILE_NAME} est illisible et n'a pas pu être sauvegardé : sauvegarde annulée pour ne pas écraser vos données"
            )));
        }
        if self.newer_format {
            return Err(CoreError::Io(format!(
                "{FILE_NAME} vient d'une version plus récente de Meridian : il n'est pas modifié"
            )));
        }
        write_json_atomic(
            &self.dir,
            FILE_NAME,
            &FileContent {
                version: FILE_VERSION,
                connections: self.connections.clone(),
                groups: self.groups.clone(),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;

    fn tempdir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn sqlite_cfg(id: &str, name: &str) -> ConnectionConfig {
        ConnectionConfig {
            id: id.into(),
            name: name.into(),
            engine: Engine::Sqlite,
            host: None,
            port: None,
            user: None,
            database: None,
            file: Some("/tmp/x.db".into()),
            group_id: None,
            color: None,
            ssl: SslMode::Off,
            ssh: None,
        }
    }

    #[test]
    fn load_empty_dir_gives_empty_store() {
        let d = tempdir();
        assert!(Store::load(d.path()).connections().is_empty());
    }

    #[test]
    fn upsert_assigns_id_and_persists() {
        let d = tempdir();
        let mut s = Store::load(d.path());
        let c = s.upsert_connection(sqlite_cfg("", "Local"));
        assert!(!c.id.is_empty());
        s.save().unwrap();
        assert_eq!(Store::load(d.path()).connections()[0].name, "Local");
    }

    #[test]
    fn delete_group_ungroups_connections() {
        let d = tempdir();
        let mut s = Store::load(d.path());
        let g = s.upsert_group(Group {
            id: String::new(),
            name: "Prod".into(),
        });
        let mut cfg = sqlite_cfg("", "Local");
        cfg.group_id = Some(g.id.clone());
        s.upsert_connection(cfg);
        assert_eq!(s.connections()[0].group_id.as_deref(), Some(g.id.as_str()));
        s.delete_group(&g.id).unwrap();
        assert!(s.groups().is_empty());
        assert_eq!(s.connections().len(), 1);
        assert_eq!(s.connections()[0].group_id, None);
    }

    #[test]
    fn delete_unknown_connection_is_not_found() {
        assert!(matches!(
            Store::load(tempdir().path()).delete_connection("x"),
            Err(CoreError::NotFound(_))
        ));
    }

    #[test]
    fn load_corrupted_file_keeps_backup() {
        let d = tempdir();
        std::fs::write(d.path().join("connections.json"), "{ pas du json").unwrap();
        let s = Store::load(d.path());
        assert!(s.connections().is_empty());
        assert_eq!(
            std::fs::read_to_string(d.path().join("connections.json.bak")).unwrap(),
            "{ pas du json"
        );
    }

    #[test]
    fn unknown_fields_are_tolerated() {
        let d = tempdir();
        let json = r#"{"version":1,"future":true,"groups":[],"connections":[
            {"id":"a","name":"Pg","engine":"postgres","host":"localhost","port":5432,
             "tunnel":{"host":"bastion","port":22}}]}"#;
        std::fs::write(d.path().join("connections.json"), json).unwrap();
        let s = Store::load(d.path());
        assert_eq!(s.connections().len(), 1);
        assert_eq!(s.connections()[0].engine, Engine::Postgres);
        assert_eq!(s.connections()[0].port, Some(5432));
        assert!(!d.path().join("connections.json.bak").exists());
    }

    #[test]
    fn non_utf8_file_is_backed_up_byte_for_byte() {
        let d = tempdir();
        let bytes = vec![0xff, 0xfe, 0x00, 0x80];
        std::fs::write(d.path().join("connections.json"), &bytes).unwrap();
        let s = Store::load(d.path());
        assert!(s.connections().is_empty());
        assert_eq!(
            std::fs::read(d.path().join("connections.json.bak")).unwrap(),
            bytes
        );
    }

    #[test]
    fn save_refuses_to_overwrite_when_backup_failed() {
        let d = tempdir();
        std::fs::write(d.path().join("connections.json"), "{ pas du json").unwrap();
        // Un dossier à la place du .bak fait échouer la copie de sauvegarde.
        std::fs::create_dir(d.path().join("connections.json.bak")).unwrap();
        let s = Store::load(d.path());
        assert!(matches!(s.save(), Err(CoreError::Corrupt(_))));
        assert_eq!(
            std::fs::read_to_string(d.path().join("connections.json")).unwrap(),
            "{ pas du json"
        );
    }

    #[test]
    fn legacy_ssl_bool_is_read() {
        let d = tempdir();
        let json = r#"{"version":1,"groups":[],"connections":[
            {"id":"a","name":"A","engine":"postgres","ssl":true},
            {"id":"b","name":"B","engine":"mysql","ssl":false}]}"#;
        std::fs::write(d.path().join("connections.json"), json).unwrap();
        let s = Store::load(d.path());
        assert_eq!(s.connections().len(), 2);
        assert_eq!(s.connections()[0].ssl, SslMode::Verify);
        assert_eq!(s.connections()[1].ssl, SslMode::Off);
        assert_eq!(s.connections()[0].ssh, None);
    }

    #[test]
    fn ssl_mode_and_ssh_roundtrip() {
        let d = tempdir();
        let mut s = Store::load(d.path());
        let mut cfg = sqlite_cfg("a", "Pg");
        cfg.ssl = SslMode::NoVerify;
        cfg.ssh = Some(SshConfig {
            host: "bastion".into(),
            port: None,
            user: "me".into(),
            auth: SshAuth::Key { path: "/k".into() },
        });
        s.upsert_connection(cfg.clone());
        s.save().unwrap();
        let raw = std::fs::read_to_string(d.path().join("connections.json")).unwrap();
        let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(compact.contains(r#""ssl":"no_verify""#), "{raw}");
        assert!(
            compact.contains(r#""auth":{"method":"key","path":"/k"}"#),
            "{raw}"
        );
        assert_eq!(Store::load(d.path()).connections()[0], cfg);
    }

    #[test]
    fn saves_version_2() {
        let d = tempdir();
        Store::load(d.path()).save().unwrap();
        let raw = std::fs::read_to_string(d.path().join("connections.json")).unwrap();
        let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(compact.contains(r#""version":2"#), "{raw}");
    }

    #[test]
    fn newer_version_is_never_overwritten() {
        let d = tempdir();
        let json = r#"{"version":3,"groups":[],"connections":[
            {"id":"a","name":"Pg","engine":"postgres","ssl":"verify"}]}"#;
        let path = d.path().join("connections.json");
        std::fs::write(&path, json).unwrap();
        let s = Store::load(d.path());
        assert_eq!(s.connections().len(), 1);
        match s.save() {
            Err(CoreError::Io(m)) => assert!(m.contains("version plus récente"), "{m}"),
            other => panic!("attendu Io, obtenu {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), json.as_bytes());
    }

    #[test]
    fn newer_unparsable_version_is_never_overwritten() {
        let d = tempdir();
        let json = r#"{"version":3,"connections":[
            {"id":"a","name":"Pg","engine":"postgres","ssl":"autre_mode"}]}"#;
        let path = d.path().join("connections.json");
        std::fs::write(&path, json).unwrap();
        let s = Store::load(d.path());
        match s.save() {
            Err(CoreError::Io(m)) => assert!(m.contains("version plus récente"), "{m}"),
            other => panic!("attendu Io, obtenu {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), json.as_bytes());
        assert!(!d.path().join("connections.json.bak").exists());
    }
}
