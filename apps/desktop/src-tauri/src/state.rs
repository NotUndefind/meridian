//! État de l'application, testable sans Tauri.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use meridian_core::driver::connect::Credentials;
use meridian_core::error::CoreError;
use meridian_core::model::{Page, PageQuery, RowCount, SchemaObjects, TableRef};
use meridian_core::secrets::{db_password_key, KeychainSecrets, SecretStore};
use meridian_core::session::SessionManager;
use meridian_core::ssh::HostKeyFiles;
use meridian_core::store::{ConnectionConfig, Engine, Group, Store};
use meridian_core::url::{self, ParsedUrl};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

impl From<CoreError> for CommandError {
    fn from(e: CoreError) -> Self {
        Self {
            code: e.code().to_string(),
            message: e.to_string(),
        }
    }
}

/// Nombre maximal de lignes renvoyées par `get_page`, quoi que demande l'interface.
pub const MAX_PAGE_LIMIT: u32 = 1000;

pub struct AppState {
    store: Mutex<Store>,
    sessions: SessionManager,
    secrets: Arc<dyn SecretStore>,
    dir: PathBuf,
}

impl AppState {
    pub fn new(dir: PathBuf, secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            store: Mutex::new(Store::load(&dir)),
            dir,
            sessions: SessionManager::new(),
            secrets,
        }
    }

    /// État de production : mots de passe dans le Trousseau macOS.
    pub fn load(dir: PathBuf) -> Self {
        Self::new(dir, Arc::new(KeychainSecrets))
    }

    fn host_keys(&self) -> HostKeyFiles {
        HostKeyFiles::system(&self.dir)
    }

    fn store(&self) -> std::sync::MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn list_connections(&self) -> Vec<ConnectionConfig> {
        self.store().connections().to_vec()
    }

    /// Applique `f` à une copie du store, l'enregistre, et ne remplace l'état en
    /// mémoire qu'en cas de succès : mémoire et disque ne divergent jamais.
    fn update_store<T>(
        &self,
        f: impl FnOnce(&mut Store) -> Result<T, CoreError>,
    ) -> Result<T, CommandError> {
        let mut store = self.store();
        let mut next = store.clone();
        let out = f(&mut next)?;
        next.save()?;
        *store = next;
        Ok(out)
    }

    /// `password` : `None` laisse le secret inchangé, `Some("")` le supprime,
    /// `Some(p)` l'écrit. SQLite n'a jamais de secret.
    pub fn save_connection(
        &self,
        mut c: ConnectionConfig,
        password: Option<String>,
    ) -> Result<ConnectionConfig, CommandError> {
        if c.id.is_empty() {
            c.id = uuid::Uuid::new_v4().to_string();
        }
        let is_new = !self.store().connections().iter().any(|x| x.id == c.id);
        let key = db_password_key(&c.id);
        let mut written = false;
        if c.engine == Engine::Sqlite {
            self.secrets.delete(&key)?;
        } else {
            match password.as_deref() {
                None => {}
                Some("") => self.secrets.delete(&key)?,
                Some(p) => {
                    self.secrets.set(&key, p)?;
                    written = true;
                }
            }
        }
        match self.update_store(|s| Ok(s.upsert_connection(c))) {
            Ok(saved) => Ok(saved),
            Err(e) => {
                if is_new && written {
                    // Meilleur effort : ne pas laisser un secret orphelin.
                    let _ = self.secrets.delete(&key);
                }
                Err(e)
            }
        }
    }

    pub fn delete_connection(&self, id: &str) -> Result<(), CommandError> {
        self.update_store(|s| s.delete_connection(id))?;
        self.secrets.delete(&db_password_key(id))?;
        Ok(())
    }

    fn stored_password(&self, cfg: &ConnectionConfig) -> Result<Option<String>, CommandError> {
        if cfg.engine == Engine::Sqlite {
            return Ok(None);
        }
        Ok(self.secrets.get(&db_password_key(&cfg.id))?)
    }

    pub async fn test_connection(
        &self,
        c: ConnectionConfig,
        password: Option<String>,
    ) -> Result<(), CommandError> {
        let known = !c.id.is_empty() && self.store().connections().iter().any(|x| x.id == c.id);
        let password = match password {
            None if known => self.stored_password(&c)?,
            other => other.filter(|p| !p.is_empty()),
        };
        // Le driver est lâché aussitôt : aucune session n'est créée.
        let creds = Credentials {
            db_password: password,
            ssh_secret: None,
        };
        let connected = meridian_core::driver::connect(&c, creds, &self.host_keys()).await?;
        drop(connected);
        Ok(())
    }

    pub fn parse_connection_url(&self, url: &str) -> Result<ParsedUrl, CommandError> {
        Ok(url::parse_connection_url(url)?)
    }

    pub fn connection_url(&self, id: &str, with_password: bool) -> Result<String, CommandError> {
        let cfg = self.find_connection(id)?;
        let password = if with_password {
            self.stored_password(&cfg)?
        } else {
            None
        };
        Ok(url::connection_url(&cfg, password.as_deref())?)
    }

    fn find_connection(&self, id: &str) -> Result<ConnectionConfig, CommandError> {
        Ok(self
            .store()
            .connections()
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(format!("Connexion inconnue : {id}")))?)
    }

    pub fn list_groups(&self) -> Vec<Group> {
        self.store().groups().to_vec()
    }

    pub fn save_group(&self, g: Group) -> Result<Group, CommandError> {
        self.update_store(|s| Ok(s.upsert_group(g)))
    }

    pub fn delete_group(&self, id: &str) -> Result<(), CommandError> {
        self.update_store(|s| s.delete_group(id))
    }

    pub async fn connect(&self, connection_id: &str) -> Result<String, CommandError> {
        // Le verrou est relâché avant tout `.await`.
        let cfg = self.find_connection(connection_id)?;
        let password = self.stored_password(&cfg)?;
        let creds = Credentials {
            db_password: password,
            ssh_secret: None,
        };
        Ok(self.sessions.open(&cfg, creds, &self.host_keys()).await?)
    }

    pub async fn disconnect(&self, session_id: &str) {
        self.sessions.close(session_id).await;
    }

    pub async fn list_databases(&self, session_id: &str) -> Result<Vec<String>, CommandError> {
        Ok(self.sessions.driver(session_id).await?.databases().await?)
    }

    pub async fn list_objects(
        &self,
        session_id: &str,
        database: &str,
    ) -> Result<Vec<SchemaObjects>, CommandError> {
        Ok(self
            .sessions
            .driver(session_id)
            .await?
            .objects(database)
            .await?)
    }

    pub async fn get_page(
        &self,
        session_id: &str,
        mut query: PageQuery,
    ) -> Result<Page, CommandError> {
        query.limit = query.limit.min(MAX_PAGE_LIMIT);
        Ok(self.sessions.driver(session_id).await?.page(&query).await?)
    }

    pub async fn count_rows(
        &self,
        session_id: &str,
        table: TableRef,
    ) -> Result<RowCount, CommandError> {
        Ok(self
            .sessions
            .driver(session_id)
            .await?
            .count(&table)
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meridian_core::secrets::{db_password_key, MemorySecrets};
    use meridian_core::store::{Engine, SslMode};
    use std::path::Path;
    use tempfile::TempDir;

    fn mem_state(dir: &Path) -> AppState {
        AppState::new(dir.into(), Arc::new(MemorySecrets::default()))
    }

    fn state_with_memory() -> (AppState, Arc<MemorySecrets>, TempDir) {
        let dir = tempdir();
        let secrets = Arc::new(MemorySecrets::default());
        let st = AppState::new(dir.path().into(), secrets.clone());
        (st, secrets, dir)
    }

    fn pg_cfg() -> ConnectionConfig {
        ConnectionConfig {
            id: String::new(),
            name: "pg".into(),
            engine: Engine::Postgres,
            host: Some("localhost".into()),
            port: Some(5432),
            user: Some("me".into()),
            database: Some("app".into()),
            file: None,
            group_id: None,
            color: None,
            ssl: SslMode::Off,
            ssh: None,
        }
    }

    fn tempdir() -> TempDir {
        tempfile::tempdir().unwrap()
    }

    /// Base SQLite avec une table `name` de `n_rows` lignes ; garder le TempDir en vie.
    fn fixture_with_table(name: &str, n_rows: usize) -> (TempDir, PathBuf) {
        let dir = tempdir();
        let path = dir.path().join("fixture.db");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            &format!("CREATE TABLE {name} (id INTEGER PRIMARY KEY, label TEXT)"),
            [],
        )
        .unwrap();
        for i in 0..n_rows {
            conn.execute(&format!("INSERT INTO {name} (label) VALUES ('row{i}')"), [])
                .unwrap();
        }
        (dir, path)
    }

    fn sqlite_cfg(file: PathBuf) -> ConnectionConfig {
        ConnectionConfig {
            id: String::new(),
            name: "test".into(),
            engine: Engine::Sqlite,
            host: None,
            port: None,
            user: None,
            database: None,
            file: Some(file),
            group_id: None,
            color: None,
            ssl: SslMode::Off,
            ssh: None,
        }
    }

    fn table(name: &str) -> TableRef {
        TableRef {
            database: Some("main".into()),
            schema: None,
            name: name.into(),
        }
    }

    fn page_query(name: &str, offset: u64, limit: u32) -> PageQuery {
        PageQuery {
            table: table(name),
            sort: vec![],
            offset,
            limit,
        }
    }

    #[tokio::test]
    async fn connect_and_browse_sqlite() {
        let d = tempdir();
        let st = mem_state(d.path());
        let (_fixture, path) = fixture_with_table("users", 5);
        let c = st.save_connection(sqlite_cfg(path), None).unwrap();
        let sid = st.connect(&c.id).await.unwrap();
        let objs = st.list_objects(&sid, "main").await.unwrap();
        assert_eq!(objs[0].objects[0].name, "users");
        let p = st
            .get_page(&sid, page_query("users", 0, 300))
            .await
            .unwrap();
        assert_eq!(p.rows.len(), 5);
        assert_eq!(st.count_rows(&sid, table("users")).await.unwrap().rows, 5);
        assert_eq!(
            st.list_databases(&sid).await.unwrap(),
            vec!["main".to_string()]
        );
        st.disconnect(&sid).await;
        assert_eq!(st.list_databases(&sid).await.unwrap_err().code, "not_found");
    }

    #[tokio::test]
    async fn connect_unknown_id_is_not_found() {
        let d = tempdir();
        let e = mem_state(d.path()).connect("nope").await.unwrap_err();
        assert_eq!(e.code, "not_found");
    }

    #[tokio::test]
    async fn error_message_is_readable() {
        let d = tempdir();
        let st = mem_state(d.path());
        let missing = d.path().join("absent.db");
        let c = st
            .save_connection(sqlite_cfg(missing.clone()), None)
            .unwrap();
        let e = st.connect(&c.id).await.unwrap_err();
        assert_eq!(e.code, "connection");
        assert!(
            e.message.contains(missing.to_str().unwrap()),
            "{}",
            e.message
        );
    }

    #[test]
    fn connections_and_groups_persist_and_delete() {
        let d = tempdir();
        let st = mem_state(d.path());
        let g = st
            .save_group(Group {
                id: String::new(),
                name: "Prod".into(),
            })
            .unwrap();
        let c = st
            .save_connection(sqlite_cfg("/x.db".into()), None)
            .unwrap();
        assert!(!c.id.is_empty() && !g.id.is_empty());
        let reloaded = mem_state(d.path());
        assert_eq!(reloaded.list_connections().len(), 1);
        assert_eq!(reloaded.list_groups().len(), 1);
        reloaded.delete_connection(&c.id).unwrap();
        reloaded.delete_group(&g.id).unwrap();
        assert_eq!(reloaded.delete_group(&g.id).unwrap_err().code, "not_found");
        let again = mem_state(d.path());
        assert!(again.list_connections().is_empty() && again.list_groups().is_empty());
    }

    /// Store dont `save` échoue : fichier illisible et `.bak` impossible à écrire.
    fn state_with_failing_save() -> (TempDir, AppState) {
        let d = tempdir();
        std::fs::write(d.path().join("connections.json"), "{ pas du json").unwrap();
        std::fs::create_dir(d.path().join("connections.json.bak")).unwrap();
        let st = mem_state(d.path());
        (d, st)
    }

    #[test]
    fn failed_save_leaves_memory_unchanged() {
        let (_d, st) = state_with_failing_save();
        for _ in 0..2 {
            assert_eq!(
                st.save_connection(sqlite_cfg("/x.db".into()), None)
                    .unwrap_err()
                    .code,
                "corrupt"
            );
            assert_eq!(
                st.save_group(Group {
                    id: String::new(),
                    name: "Prod".into()
                })
                .unwrap_err()
                .code,
                "corrupt"
            );
        }
        assert!(st.list_connections().is_empty());
        assert!(st.list_groups().is_empty());
    }

    #[test]
    fn failed_delete_keeps_the_item() {
        let d = tempdir();
        let st = mem_state(d.path());
        let g = st
            .save_group(Group {
                id: String::new(),
                name: "Prod".into(),
            })
            .unwrap();
        let mut cfg = sqlite_cfg("/x.db".into());
        cfg.group_id = Some(g.id.clone());
        let c = st.save_connection(cfg, None).unwrap();
        // Un dossier non vide à la place du fichier final fait échouer le rename.
        std::fs::remove_file(d.path().join("connections.json")).unwrap();
        std::fs::create_dir_all(d.path().join("connections.json").join("bloque")).unwrap();
        assert_eq!(st.delete_group(&g.id).unwrap_err().code, "io");
        assert_eq!(st.delete_connection(&c.id).unwrap_err().code, "io");
        assert_eq!(st.list_groups(), vec![g.clone()]);
        let conns = st.list_connections();
        assert_eq!(conns.len(), 1);
        assert_eq!(conns[0].group_id.as_deref(), Some(g.id.as_str()));
    }

    #[tokio::test]
    async fn get_page_caps_the_limit() {
        let d = tempdir();
        let st = mem_state(d.path());
        let (_fixture, path) = fixture_with_table("big", MAX_PAGE_LIMIT as usize + 5);
        let c = st.save_connection(sqlite_cfg(path), None).unwrap();
        let sid = st.connect(&c.id).await.unwrap();
        let p = st
            .get_page(&sid, page_query("big", 0, u32::MAX))
            .await
            .unwrap();
        assert_eq!(p.rows.len(), MAX_PAGE_LIMIT as usize);
        assert!(p.has_more);
    }

    #[test]
    fn password_goes_to_secret_store_not_disk() {
        let (st, secrets, dir) = state_with_memory();
        let c = st.save_connection(pg_cfg(), Some("s3cret".into())).unwrap();
        assert_eq!(
            secrets.get(&db_password_key(&c.id)).unwrap().as_deref(),
            Some("s3cret")
        );
        let json = std::fs::read_to_string(dir.path().join("connections.json")).unwrap();
        assert!(!json.contains("s3cret"));
    }

    #[test]
    fn save_without_password_keeps_secret_and_empty_deletes_it() {
        let (st, secrets, _d) = state_with_memory();
        let c = st.save_connection(pg_cfg(), Some("s3cret".into())).unwrap();
        let key = db_password_key(&c.id);
        let c = st.save_connection(c, None).unwrap();
        assert_eq!(secrets.get(&key).unwrap().as_deref(), Some("s3cret"));
        st.save_connection(c, Some(String::new())).unwrap();
        assert_eq!(secrets.get(&key).unwrap(), None);
    }

    #[test]
    fn delete_connection_deletes_secret() {
        let (st, secrets, _d) = state_with_memory();
        let c = st.save_connection(pg_cfg(), Some("s3cret".into())).unwrap();
        st.delete_connection(&c.id).unwrap();
        assert_eq!(secrets.get(&db_password_key(&c.id)).unwrap(), None);
    }

    #[test]
    fn failed_store_save_of_new_connection_removes_the_secret() {
        let d = tempdir();
        std::fs::write(d.path().join("connections.json"), "{ pas du json").unwrap();
        std::fs::create_dir(d.path().join("connections.json.bak")).unwrap();
        let secrets = Arc::new(MemorySecrets::default());
        let st = AppState::new(d.path().into(), secrets.clone());
        let mut cfg = pg_cfg();
        cfg.id = "new-id".into();
        assert!(st.save_connection(cfg, Some("s3cret".into())).is_err());
        assert_eq!(secrets.get(&db_password_key("new-id")).unwrap(), None);
    }

    #[test]
    fn sqlite_never_stores_a_password() {
        let (st, secrets, _d) = state_with_memory();
        let mut cfg = sqlite_cfg("/x.db".into());
        cfg.id = "lite".into();
        secrets.set(&db_password_key("lite"), "old").unwrap();
        st.save_connection(cfg, Some("s3cret".into())).unwrap();
        assert_eq!(secrets.get(&db_password_key("lite")).unwrap(), None);
    }

    #[test]
    fn connection_url_with_and_without_password() {
        let (st, _s, _d) = state_with_memory();
        let c = st
            .save_connection(pg_cfg(), Some("p@ss:w/rd".into()))
            .unwrap();
        let without = st.connection_url(&c.id, false).unwrap();
        assert!(!without.contains("p@ss") && !without.contains("p%40ss"));
        let with = st.connection_url(&c.id, true).unwrap();
        let parsed = st.parse_connection_url(&with).unwrap();
        assert_eq!(parsed.password.as_deref(), Some("p@ss:w/rd"));
        assert_eq!(
            st.connection_url("nope", false).unwrap_err().code,
            "not_found"
        );
    }

    #[test]
    fn parse_url_error_is_readable() {
        let (st, _s, _d) = state_with_memory();
        let e = st.parse_connection_url("http://x").unwrap_err();
        assert_eq!(e.code, "unsupported");
        assert!(!e.message.is_empty());
    }

    #[tokio::test]
    async fn test_connection_opens_no_session() {
        let (st, _s, d) = state_with_memory();
        let (_fixture, path) = fixture_with_table("t", 1);
        assert!(st.test_connection(sqlite_cfg(path), None).await.is_ok());
        let missing = d.path().join("absent.db");
        let e = st
            .test_connection(sqlite_cfg(missing), None)
            .await
            .unwrap_err();
        assert_eq!(e.code, "connection");
        assert!(st.list_connections().is_empty());
    }
}
