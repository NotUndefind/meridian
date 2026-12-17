//! Persistance des connexions et groupes (`connections.json`). Aucun secret ici.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

const FILE_NAME: &str = "connections.json";
const FILE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Postgres,
    #[serde(rename = "mysql")]
    MySql,
    Sqlite,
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
    pub ssl: bool,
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
}

/// Dossier de données de l'application.
pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("com.julesbourin.meridian")
}

fn new_id() -> String {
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
        };
        let path = dir.join(FILE_NAME);
        let parsed = match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return store,
            Ok(raw) => serde_json::from_slice::<FileContent>(&raw).ok(),
            Err(_) => None,
        };
        match parsed {
            Some(content) => {
                store.connections = content.connections;
                store.groups = content.groups;
            }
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
        let io = |e: std::io::Error| CoreError::Io(e.to_string());
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        let content = FileContent {
            version: FILE_VERSION,
            connections: self.connections.clone(),
            groups: self.groups.clone(),
        };
        let json =
            serde_json::to_string_pretty(&content).map_err(|e| CoreError::Io(e.to_string()))?;
        let tmp = self.dir.join(format!("{FILE_NAME}.tmp"));
        std::fs::write(&tmp, json).map_err(io)?;
        std::fs::rename(&tmp, self.dir.join(FILE_NAME)).map_err(io)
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
            ssl: false,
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
             "ssh":{"host":"bastion","port":22}}]}"#;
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
}
