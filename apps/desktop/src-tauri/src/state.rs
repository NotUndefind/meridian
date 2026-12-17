//! État de l'application, testable sans Tauri.

use std::path::PathBuf;
use std::sync::Mutex;

use meridian_core::error::CoreError;
use meridian_core::model::{Page, PageQuery, RowCount, SchemaObjects, TableRef};
use meridian_core::session::SessionManager;
use meridian_core::store::{ConnectionConfig, Group, Store};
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
}

impl AppState {
    pub fn load(dir: PathBuf) -> Self {
        Self {
            store: Mutex::new(Store::load(&dir)),
            sessions: SessionManager::new(),
        }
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

    pub fn save_connection(&self, c: ConnectionConfig) -> Result<ConnectionConfig, CommandError> {
        self.update_store(|s| Ok(s.upsert_connection(c)))
    }

    pub fn delete_connection(&self, id: &str) -> Result<(), CommandError> {
        self.update_store(|s| s.delete_connection(id))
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
        let cfg = self
            .store()
            .connections()
            .iter()
            .find(|c| c.id == connection_id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(format!("Connexion inconnue : {connection_id}")))?;
        Ok(self.sessions.open(&cfg, None).await?)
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
    use meridian_core::store::Engine;
    use tempfile::TempDir;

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
            ssl: false,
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
        let st = AppState::load(d.path().into());
        let (_fixture, path) = fixture_with_table("users", 5);
        let c = st.save_connection(sqlite_cfg(path)).unwrap();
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
        let e = AppState::load(d.path().into())
            .connect("nope")
            .await
            .unwrap_err();
        assert_eq!(e.code, "not_found");
    }

    #[tokio::test]
    async fn error_message_is_readable() {
        let d = tempdir();
        let st = AppState::load(d.path().into());
        let missing = d.path().join("absent.db");
        let c = st.save_connection(sqlite_cfg(missing.clone())).unwrap();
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
        let st = AppState::load(d.path().into());
        let g = st
            .save_group(Group {
                id: String::new(),
                name: "Prod".into(),
            })
            .unwrap();
        let c = st.save_connection(sqlite_cfg("/x.db".into())).unwrap();
        assert!(!c.id.is_empty() && !g.id.is_empty());
        let reloaded = AppState::load(d.path().into());
        assert_eq!(reloaded.list_connections().len(), 1);
        assert_eq!(reloaded.list_groups().len(), 1);
        reloaded.delete_connection(&c.id).unwrap();
        reloaded.delete_group(&g.id).unwrap();
        assert_eq!(reloaded.delete_group(&g.id).unwrap_err().code, "not_found");
        let again = AppState::load(d.path().into());
        assert!(again.list_connections().is_empty() && again.list_groups().is_empty());
    }

    /// Store dont `save` échoue : fichier illisible et `.bak` impossible à écrire.
    fn state_with_failing_save() -> (TempDir, AppState) {
        let d = tempdir();
        std::fs::write(d.path().join("connections.json"), "{ pas du json").unwrap();
        std::fs::create_dir(d.path().join("connections.json.bak")).unwrap();
        let st = AppState::load(d.path().into());
        (d, st)
    }

    #[test]
    fn failed_save_leaves_memory_unchanged() {
        let (_d, st) = state_with_failing_save();
        for _ in 0..2 {
            assert_eq!(
                st.save_connection(sqlite_cfg("/x.db".into()))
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
        let st = AppState::load(d.path().into());
        let g = st
            .save_group(Group {
                id: String::new(),
                name: "Prod".into(),
            })
            .unwrap();
        let mut cfg = sqlite_cfg("/x.db".into());
        cfg.group_id = Some(g.id.clone());
        let c = st.save_connection(cfg).unwrap();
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
        let st = AppState::load(d.path().into());
        let (_fixture, path) = fixture_with_table("big", MAX_PAGE_LIMIT as usize + 5);
        let c = st.save_connection(sqlite_cfg(path)).unwrap();
        let sid = st.connect(&c.id).await.unwrap();
        let p = st
            .get_page(&sid, page_query("big", 0, u32::MAX))
            .await
            .unwrap();
        assert_eq!(p.rows.len(), MAX_PAGE_LIMIT as usize);
        assert!(p.has_more);
    }
}
