//! État de l'application, testable sans Tauri.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use meridian_core::driver::connect::Credentials;
use meridian_core::error::CoreError;
use meridian_core::export::{run_export, ExportOptions};
use meridian_core::model::{
    Change, ExportSource, Filter, Page, PageQuery, QueryChannel, QueryResult, RowCount,
    SchemaObjects, TableRef, TableStructure,
};
use meridian_core::secrets::{db_password_key, ssh_secret_key, KeychainSecrets, SecretStore};
use meridian_core::session::SessionManager;
use meridian_core::settings::Settings;
use meridian_core::sql::{split_statements, StatementSpan};
use meridian_core::ssh::{trust_host_key, HostKeyFiles};
use meridian_core::store::{ConnectionConfig, Engine, Group, SshAuth, Store, DEFAULT_SSH_PORT};
use meridian_core::url::{self, ParsedUrl};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommandError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl From<CoreError> for CommandError {
    fn from(e: CoreError) -> Self {
        Self {
            code: e.code().to_string(),
            message: e.to_string(),
            details: e.details(),
        }
    }
}

/// Vrai si les deux connexions utilisent SSH avec la même méthode (mot de passe ou clé).
/// Seule cette égalité autorise à réutiliser un secret SSH enregistré.
fn same_ssh_method(a: &ConnectionConfig, b: &ConnectionConfig) -> bool {
    match (&a.ssh, &b.ssh) {
        (Some(x), Some(y)) => {
            matches!(x.auth, SshAuth::Password) == matches!(y.auth, SshAuth::Password)
        }
        _ => false,
    }
}

/// Vrai si les deux connexions visent le même serveur SSH (hôte, port effectif, utilisateur).
fn same_ssh_server(a: &ConnectionConfig, b: &ConnectionConfig) -> bool {
    match (&a.ssh, &b.ssh) {
        (Some(x), Some(y)) => {
            x.host == y.host
                && x.user == y.user
                && x.port.unwrap_or(DEFAULT_SSH_PORT) == y.port.unwrap_or(DEFAULT_SSH_PORT)
        }
        _ => false,
    }
}

/// Nombre maximal de lignes renvoyées par `get_page`, quoi que demande l'interface.
pub const MAX_PAGE_LIMIT: u32 = 1000;

/// Nombre maximal de lignes gardées par un résultat de requête SQL.
pub const MAX_RESULT_ROWS: u32 = 1000;

pub struct AppState {
    store: Mutex<Store>,
    sessions: SessionManager,
    secrets: Arc<dyn SecretStore>,
    host_keys: HostKeyFiles,
    dir: PathBuf,
}

/// Canal de requête dédié à un export (indépendant des onglets).
fn export_channel_id(export_id: &str) -> String {
    format!("export:{export_id}")
}

impl AppState {
    pub fn new(dir: PathBuf, secrets: Arc<dyn SecretStore>, host_keys: HostKeyFiles) -> Self {
        Self {
            store: Mutex::new(Store::load(&dir)),
            dir,
            host_keys,
            sessions: SessionManager::new(),
            secrets,
        }
    }

    /// État de production : mots de passe dans le Trousseau macOS.
    pub fn load(dir: PathBuf) -> Self {
        let host_keys = HostKeyFiles::system(&dir);
        Self::new(dir, Arc::new(KeychainSecrets), host_keys)
    }

    fn host_keys(&self) -> &HostKeyFiles {
        &self.host_keys
    }

    /// Enregistre la clé d'hôte confirmée par l'utilisateur dans `<data_dir>/known_hosts`.
    pub fn trust_ssh_host(
        &self,
        host: &str,
        port: u16,
        public_key: &str,
    ) -> Result<(), CommandError> {
        Ok(trust_host_key(&self.host_keys, host, port, public_key)?)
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

    /// `password` et `ssh_secret` : `None` laisse le secret inchangé, `Some("")` le
    /// supprime, `Some(s)` l'écrit. SQLite n'a jamais de secret. Le secret SSH est aussi
    /// supprimé quand SSH disparaît ou que la méthode change sans nouveau secret : l'ancien
    /// mot de passe ne doit jamais servir de phrase secrète (ni l'inverse).
    pub fn save_connection(
        &self,
        mut c: ConnectionConfig,
        password: Option<String>,
        ssh_secret: Option<String>,
    ) -> Result<ConnectionConfig, CommandError> {
        if c.id.is_empty() {
            c.id = meridian_core::store::new_id();
        }
        let previous = self
            .store()
            .connections()
            .iter()
            .find(|x| x.id == c.id)
            .cloned();
        let db_key = db_password_key(&c.id);
        let ssh_key = ssh_secret_key(&c.id);
        let old_db = self.secrets.get(&db_key)?;
        let old_ssh = self.secrets.get(&ssh_key)?;

        let result = self
            .write_secrets(
                &c,
                previous.as_ref(),
                password,
                ssh_secret,
                &db_key,
                &ssh_key,
            )
            .and_then(|()| self.update_store(|s| Ok(s.upsert_connection(c))));
        if result.is_err() {
            // Meilleur effort : remettre le Trousseau dans son état d'avant.
            for (key, old) in [(&db_key, old_db), (&ssh_key, old_ssh)] {
                let _ = match (previous.is_some(), old) {
                    (true, Some(v)) => self.secrets.set(key, &v),
                    _ => self.secrets.delete(key),
                };
            }
        }
        result
    }

    fn write_secrets(
        &self,
        c: &ConnectionConfig,
        previous: Option<&ConnectionConfig>,
        password: Option<String>,
        ssh_secret: Option<String>,
        db_key: &str,
        ssh_key: &str,
    ) -> Result<(), CommandError> {
        let sqlite = c.engine == Engine::Sqlite;
        let apply = |key: &str, value: Option<String>| -> Result<(), CommandError> {
            match value.as_deref() {
                None => {}
                Some("") => self.secrets.delete(key)?,
                Some(v) => self.secrets.set(key, v)?,
            }
            Ok(())
        };
        if sqlite {
            self.secrets.delete(db_key)?;
        } else {
            apply(db_key, password)?;
        }
        let method_changed = !previous.is_some_and(|p| same_ssh_method(c, p));
        if sqlite || c.ssh.is_none() || (method_changed && ssh_secret.is_none()) {
            self.secrets.delete(ssh_key)?;
        } else {
            apply(ssh_key, ssh_secret)?;
        }
        Ok(())
    }

    pub fn delete_connection(&self, id: &str) -> Result<(), CommandError> {
        self.update_store(|s| s.delete_connection(id))?;
        self.secrets.delete(&db_password_key(id))?;
        self.secrets.delete(&ssh_secret_key(id))?;
        Ok(())
    }

    fn stored_password(&self, cfg: &ConnectionConfig) -> Result<Option<String>, CommandError> {
        if cfg.engine == Engine::Sqlite {
            return Ok(None);
        }
        Ok(self.secrets.get(&db_password_key(&cfg.id))?)
    }

    /// Secret SSH enregistré, seulement si `cfg` utilise SSH.
    fn stored_ssh_secret(&self, cfg: &ConnectionConfig) -> Result<Option<String>, CommandError> {
        if cfg.ssh.is_none() {
            return Ok(None);
        }
        Ok(self.secrets.get(&ssh_secret_key(&cfg.id))?)
    }

    /// Identifiants d'un test : une valeur saisie l'emporte ; sinon, pour une connexion
    /// connue, le secret enregistré. Le secret SSH n'est réutilisé que si la méthode
    /// enregistrée est celle soumise et que le serveur SSH (hôte, port, utilisateur) est
    /// inchangé (jamais un mot de passe comme phrase secrète, ni
    /// l'inverse).
    fn credentials_for_test(
        &self,
        c: &ConnectionConfig,
        password: Option<String>,
        ssh_secret: Option<String>,
    ) -> Result<Credentials, CommandError> {
        let stored = if c.id.is_empty() {
            None
        } else {
            self.store()
                .connections()
                .iter()
                .find(|x| x.id == c.id)
                .cloned()
        };
        let db_password = match (password, &stored) {
            (None, Some(_)) => self.stored_password(c)?,
            (other, _) => other.filter(|p| !p.is_empty()),
        };
        let ssh_secret = match (ssh_secret, &stored) {
            (None, Some(prev)) if same_ssh_method(c, prev) && same_ssh_server(c, prev) => {
                self.stored_ssh_secret(c)?
            }
            (None, _) => None,
            (other, _) => other.filter(|p| !p.is_empty()),
        };
        Ok(Credentials {
            db_password,
            ssh_secret,
        })
    }

    fn credentials_for_connect(&self, cfg: &ConnectionConfig) -> Result<Credentials, CommandError> {
        Ok(Credentials {
            db_password: self.stored_password(cfg)?,
            ssh_secret: self.stored_ssh_secret(cfg)?,
        })
    }

    pub async fn test_connection(
        &self,
        c: ConnectionConfig,
        password: Option<String>,
        ssh_secret: Option<String>,
    ) -> Result<(), CommandError> {
        let creds = self.credentials_for_test(&c, password, ssh_secret)?;
        // Le driver est lâché aussitôt : aucune session n'est créée.
        let connected = meridian_core::driver::connect(&c, creds, self.host_keys()).await?;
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

    /// Réglages lus à chaque appel : jamais d'erreur (défauts si le fichier est absent ou illisible).
    pub fn get_settings(&self) -> Settings {
        Settings::load(&self.dir)
    }

    /// Enregistre les réglages bornés et renvoie la version bornée.
    pub fn save_settings(&self, settings: Settings) -> Result<Settings, CommandError> {
        Ok(settings.save(&self.dir)?)
    }

    pub fn list_groups(&self) -> Vec<Group> {
        self.store().groups().to_vec()
    }

    pub fn save_group(&self, g: Group) -> Result<Group, CommandError> {
        self.update_store(|s| Ok(s.upsert_group(g)))
    }

    pub async fn connect(&self, connection_id: &str) -> Result<String, CommandError> {
        // Le verrou est relâché avant tout `.await`.
        let cfg = self.find_connection(connection_id)?;
        let creds = self.credentials_for_connect(&cfg)?;
        Ok(self.sessions.open(&cfg, creds, self.host_keys()).await?)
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

    /// Découpe un script SQL en instructions (positions en unités UTF-16).
    pub fn split_sql(&self, engine: Engine, sql: &str) -> Vec<StatementSpan> {
        split_statements(engine, sql)
    }

    pub async fn run_statement(
        &self,
        session_id: &str,
        channel: QueryChannel,
        sql: &str,
    ) -> Result<QueryResult, CommandError> {
        Ok(self
            .sessions
            .driver(session_id)
            .await?
            .run(&channel, sql, MAX_RESULT_ROWS)
            .await?)
    }

    pub async fn cancel_query(
        &self,
        session_id: &str,
        channel_id: &str,
    ) -> Result<(), CommandError> {
        Ok(self
            .sessions
            .driver(session_id)
            .await?
            .cancel(channel_id)
            .await?)
    }

    pub async fn get_structure(
        &self,
        session_id: &str,
        table: TableRef,
    ) -> Result<TableStructure, CommandError> {
        Ok(self
            .sessions
            .driver(session_id)
            .await?
            .structure(&table)
            .await?)
    }

    pub async fn function_ddl(
        &self,
        session_id: &str,
        function: TableRef,
        detail: Option<String>,
    ) -> Result<String, CommandError> {
        Ok(self
            .sessions
            .driver(session_id)
            .await?
            .function_ddl(&function, detail.as_deref())
            .await?)
    }

    /// Exporte vers `path` sur un canal dédié `export:<id>` (indépendant des onglets de requête).
    /// Attend la fin : `run_export` doit aller au bout pour fermer le canal et nettoyer le `.part`.
    pub async fn export_data(
        &self,
        session_id: &str,
        export_id: &str,
        source: ExportSource,
        options: ExportOptions,
        path: PathBuf,
        progress: impl Fn(u64) + Send + 'static,
    ) -> Result<u64, CommandError> {
        let driver = self.sessions.driver(session_id).await?;
        let database = match &source {
            ExportSource::Table { table, .. } => table.database.clone(),
            ExportSource::Query { database, .. } => database.clone(),
        };
        let channel = QueryChannel {
            id: export_channel_id(export_id),
            database,
        };
        Ok(run_export(driver, channel, source, options, path, progress).await?)
    }

    pub async fn cancel_export(
        &self,
        session_id: &str,
        export_id: &str,
    ) -> Result<(), CommandError> {
        Ok(self
            .sessions
            .driver(session_id)
            .await?
            .cancel(&export_channel_id(export_id))
            .await?)
    }

    /// Ferme le canal ; sans effet si la session n'existe plus.
    pub async fn close_query_channel(&self, session_id: &str, channel_id: &str) {
        if let Ok(driver) = self.sessions.driver(session_id).await {
            driver.close_channel(channel_id).await;
        }
    }

    pub async fn count_rows(
        &self,
        session_id: &str,
        table: TableRef,
        filters: Vec<Filter>,
    ) -> Result<RowCount, CommandError> {
        Ok(self
            .sessions
            .driver(session_id)
            .await?
            .count(&table, &filters)
            .await?)
    }

    pub async fn primary_key(
        &self,
        session_id: &str,
        table: TableRef,
    ) -> Result<Vec<String>, CommandError> {
        Ok(self
            .sessions
            .driver(session_id)
            .await?
            .primary_key(&table)
            .await?)
    }

    /// Applique les modifications après avoir vérifié que la table a une clé primaire
    /// et que chaque clé d'Update/Delete la nomme exactement.
    pub async fn apply_changes(
        &self,
        session_id: &str,
        table: TableRef,
        changes: Vec<Change>,
    ) -> Result<(), CommandError> {
        let driver = self.sessions.driver(session_id).await?;
        let pk = driver.primary_key(&table).await?;
        if pk.is_empty() {
            return Err(
                CoreError::Unsupported("Table sans clé primaire : lecture seule.".into()).into(),
            );
        }
        let pk_set: HashSet<&str> = pk.iter().map(String::as_str).collect();
        for change in &changes {
            let key = match change {
                Change::Update { key, .. } | Change::Delete { key } => key,
                Change::Insert { .. } => continue,
            };
            let key_set: HashSet<&str> = key.iter().map(|k| k.column.as_str()).collect();
            if key_set != pk_set || key.len() != pk.len() {
                return Err(CoreError::Invalid(
                    "La clé ne correspond pas à la clé primaire de la table.".into(),
                )
                .into());
            }
        }
        Ok(driver.apply(&table, &changes).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meridian_core::model::{Assign, FilterOp, KeyPart, Value};
    use meridian_core::secrets::{db_password_key, ssh_secret_key, MemorySecrets};
    use meridian_core::ssh::HostKeyInfo;
    use meridian_core::store::{Engine, SslMode};
    use meridian_core::store::{SshAuth, SshConfig};
    use std::path::Path;
    use tempfile::TempDir;

    fn files(dir: &Path) -> HostKeyFiles {
        HostKeyFiles {
            user: None,
            app: dir.join("known_hosts"),
        }
    }

    fn mem_state(dir: &Path) -> AppState {
        AppState::new(dir.into(), Arc::new(MemorySecrets::default()), files(dir))
    }

    #[test]
    fn settings_default_then_saved_and_clamped() {
        let dir = tempdir();
        let st = mem_state(dir.path());
        assert_eq!(st.get_settings(), Settings::default());
        let saved = st
            .save_settings(Settings {
                page_size: 99999,
                ..Settings::default()
            })
            .unwrap();
        assert_eq!(saved.page_size, 1000);
        assert_eq!(st.get_settings().page_size, 1000);
    }

    fn state_with_memory() -> (AppState, Arc<MemorySecrets>, TempDir) {
        let dir = tempdir();
        let secrets = Arc::new(MemorySecrets::default());
        let st = AppState::new(dir.path().into(), secrets.clone(), files(dir.path()));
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
            filters: vec![],
        }
    }

    #[tokio::test]
    async fn connect_and_browse_sqlite() {
        let d = tempdir();
        let st = mem_state(d.path());
        let (_fixture, path) = fixture_with_table("users", 5);
        let c = st.save_connection(sqlite_cfg(path), None, None).unwrap();
        let sid = st.connect(&c.id).await.unwrap();
        let objs = st.list_objects(&sid, "main").await.unwrap();
        assert_eq!(objs[0].objects[0].name, "users");
        let p = st
            .get_page(&sid, page_query("users", 0, 300))
            .await
            .unwrap();
        assert_eq!(p.rows.len(), 5);
        assert_eq!(
            st.count_rows(&sid, table("users"), vec![])
                .await
                .unwrap()
                .rows,
            5
        );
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
            .save_connection(sqlite_cfg(missing.clone()), None, None)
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
            .save_connection(sqlite_cfg("/x.db".into()), None, None)
            .unwrap();
        assert!(!c.id.is_empty() && !g.id.is_empty());
        let reloaded = mem_state(d.path());
        assert_eq!(reloaded.list_connections().len(), 1);
        assert_eq!(reloaded.list_groups().len(), 1);
        reloaded.delete_connection(&c.id).unwrap();
        reloaded.update_store(|s| s.delete_group(&g.id)).unwrap();
        assert_eq!(
            reloaded
                .update_store(|s| s.delete_group(&g.id))
                .unwrap_err()
                .code,
            "not_found"
        );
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
                st.save_connection(sqlite_cfg("/x.db".into()), None, None)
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
        let c = st.save_connection(cfg, None, None).unwrap();
        // Un dossier non vide à la place du fichier final fait échouer le rename.
        std::fs::remove_file(d.path().join("connections.json")).unwrap();
        std::fs::create_dir_all(d.path().join("connections.json").join("bloque")).unwrap();
        assert_eq!(
            st.update_store(|s| s.delete_group(&g.id)).unwrap_err().code,
            "io"
        );
        assert_eq!(st.delete_connection(&c.id).unwrap_err().code, "io");
        assert_eq!(st.list_groups(), vec![g.clone()]);
        let conns = st.list_connections();
        assert_eq!(conns.len(), 1);
        assert_eq!(conns[0].group_id.as_deref(), Some(g.id.as_str()));
    }

    async fn sqlite_session(st: &AppState, path: PathBuf) -> String {
        let c = st.save_connection(sqlite_cfg(path), None, None).unwrap();
        st.connect(&c.id).await.unwrap()
    }

    #[tokio::test]
    async fn run_statement_caps_rows() {
        let (st, _s, _d) = state_with_memory();
        let (_f, path) = fixture_with_table("big", MAX_RESULT_ROWS as usize + 5);
        let sid = sqlite_session(&st, path).await;
        let ch = QueryChannel {
            id: "t1".into(),
            database: None,
        };
        let r = st
            .run_statement(&sid, ch, "SELECT * FROM big")
            .await
            .unwrap();
        assert_eq!(
            (r.rows.len(), r.total_rows),
            (MAX_RESULT_ROWS as usize, MAX_RESULT_ROWS as u64 + 5)
        );
    }

    #[tokio::test]
    async fn cancelled_error_has_its_code() {
        let err: CommandError = CoreError::Cancelled.into();
        assert_eq!(
            (err.code.as_str(), err.message.as_str()),
            ("cancelled", "Requête annulée.")
        );
    }

    #[test]
    fn split_sql_uses_the_engine() {
        let (st, _s, _d) = state_with_memory();
        assert_eq!(
            st.split_sql(Engine::MySql, "SELECT 1 # ;\n; SELECT 2")
                .len(),
            2
        );
    }

    #[tokio::test]
    async fn unknown_session_is_not_found() {
        let (st, _s, _d) = state_with_memory();
        let ch = QueryChannel {
            id: "c".into(),
            database: None,
        };
        let e = st.run_statement("nope", ch, "SELECT 1").await.unwrap_err();
        assert_eq!(e.code, "not_found");
        let e = st.cancel_query("nope", "c").await.unwrap_err();
        assert_eq!(e.code, "not_found");
        st.close_query_channel("nope", "c").await;
    }

    #[tokio::test]
    async fn count_rows_applies_filters() {
        let d = tempdir();
        let st = mem_state(d.path());
        let (_fixture, path) = fixture_with_table("t", 10);
        let sid = sqlite_session(&st, path).await;
        let f = Filter {
            column: "label".into(),
            op: FilterOp::Eq,
            value: "row3".into(),
            to: String::new(),
        };
        assert_eq!(
            st.count_rows(&sid, table("t"), vec![f]).await.unwrap().rows,
            1
        );
        assert_eq!(
            st.count_rows(&sid, table("t"), vec![]).await.unwrap().rows,
            10
        );
    }

    #[tokio::test]
    async fn primary_key_returns_pk_columns() {
        let d = tempdir();
        let st = mem_state(d.path());
        let (_fixture, path) = fixture_with_table("t", 1);
        let sid = sqlite_session(&st, path).await;
        assert_eq!(st.primary_key(&sid, table("t")).await.unwrap(), vec!["id"]);
    }

    fn id_key(id: i64) -> Vec<KeyPart> {
        vec![KeyPart {
            column: "id".into(),
            value: Value::Int(id),
        }]
    }

    #[tokio::test]
    async fn apply_changes_updates_sqlite() {
        let d = tempdir();
        let st = mem_state(d.path());
        let (_fixture, path) = fixture_with_table("t", 3);
        let sid = sqlite_session(&st, path).await;
        let change = Change::Update {
            key: id_key(1),
            set: vec![Assign {
                column: "label".into(),
                value: Some("x".into()),
            }],
        };
        st.apply_changes(&sid, table("t"), vec![change])
            .await
            .unwrap();
        let p = st.get_page(&sid, page_query("t", 0, 10)).await.unwrap();
        assert!(
            format!("{:?}", p.rows[0]).contains("\"x\""),
            "{:?}",
            p.rows[0]
        );
    }

    #[tokio::test]
    async fn apply_changes_refuses_table_without_key() {
        let d = tempdir();
        let st = mem_state(d.path());
        let (_fixture, path) = fixture_with_table("t", 1);
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute("CREATE TABLE nokey (x)", [])
            .unwrap();
        let sid = sqlite_session(&st, path).await;
        let change = Change::Insert {
            values: vec![Assign {
                column: "x".into(),
                value: Some("1".into()),
            }],
        };
        let e = st
            .apply_changes(&sid, table("nokey"), vec![change])
            .await
            .unwrap_err();
        assert_eq!(e.code, "unsupported");
        assert_eq!(
            st.count_rows(&sid, table("nokey"), vec![])
                .await
                .unwrap()
                .rows,
            0
        );
    }

    #[tokio::test]
    async fn apply_changes_refuses_key_not_matching_pk() {
        let d = tempdir();
        let st = mem_state(d.path());
        let (_fixture, path) = fixture_with_table("t", 2);
        let sid = sqlite_session(&st, path).await;
        let bad_key = vec![KeyPart {
            column: "label".into(),
            value: Value::Text("row0".into()),
        }];
        let change = Change::Delete { key: bad_key };
        let e = st
            .apply_changes(&sid, table("t"), vec![change])
            .await
            .unwrap_err();
        assert_eq!(e.code, "invalid");
        assert_eq!(
            st.count_rows(&sid, table("t"), vec![]).await.unwrap().rows,
            2
        );
    }

    #[tokio::test]
    async fn get_page_caps_the_limit() {
        let d = tempdir();
        let st = mem_state(d.path());
        let (_fixture, path) = fixture_with_table("big", MAX_PAGE_LIMIT as usize + 5);
        let c = st.save_connection(sqlite_cfg(path), None, None).unwrap();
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
        let c = st
            .save_connection(pg_cfg(), Some("s3cret".into()), None)
            .unwrap();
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
        let c = st
            .save_connection(pg_cfg(), Some("s3cret".into()), None)
            .unwrap();
        let key = db_password_key(&c.id);
        let c = st.save_connection(c, None, None).unwrap();
        assert_eq!(secrets.get(&key).unwrap().as_deref(), Some("s3cret"));
        st.save_connection(c, Some(String::new()), None).unwrap();
        assert_eq!(secrets.get(&key).unwrap(), None);
    }

    #[test]
    fn delete_connection_deletes_secret() {
        let (st, secrets, _d) = state_with_memory();
        let c = st
            .save_connection(pg_cfg(), Some("s3cret".into()), None)
            .unwrap();
        st.delete_connection(&c.id).unwrap();
        assert_eq!(secrets.get(&db_password_key(&c.id)).unwrap(), None);
    }

    #[test]
    fn failed_store_save_of_new_connection_removes_the_secret() {
        let d = tempdir();
        std::fs::write(d.path().join("connections.json"), "{ pas du json").unwrap();
        std::fs::create_dir(d.path().join("connections.json.bak")).unwrap();
        let secrets = Arc::new(MemorySecrets::default());
        let st = AppState::new(d.path().into(), secrets.clone(), files(d.path()));
        let mut cfg = pg_cfg();
        cfg.id = "new-id".into();
        assert!(st
            .save_connection(cfg, Some("s3cret".into()), None)
            .is_err());
        assert_eq!(secrets.get(&db_password_key("new-id")).unwrap(), None);
    }

    #[test]
    fn sqlite_never_stores_a_password() {
        let (st, secrets, _d) = state_with_memory();
        let mut cfg = sqlite_cfg("/x.db".into());
        cfg.id = "lite".into();
        secrets.set(&db_password_key("lite"), "old").unwrap();
        st.save_connection(cfg, Some("s3cret".into()), None)
            .unwrap();
        assert_eq!(secrets.get(&db_password_key("lite")).unwrap(), None);
    }

    #[test]
    fn connection_url_with_and_without_password() {
        let (st, _s, _d) = state_with_memory();
        let c = st
            .save_connection(pg_cfg(), Some("p@ss:w/rd".into()), None)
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
        assert!(st
            .test_connection(sqlite_cfg(path), None, None)
            .await
            .is_ok());
        let missing = d.path().join("absent.db");
        let e = st
            .test_connection(sqlite_cfg(missing), None, None)
            .await
            .unwrap_err();
        assert_eq!(e.code, "connection");
        assert!(st.list_connections().is_empty());
    }

    fn ssh_cfg(auth: SshAuth) -> ConnectionConfig {
        let mut c = pg_cfg();
        c.ssh = Some(SshConfig {
            host: "bastion".into(),
            port: Some(2222),
            user: "me".into(),
            auth,
        });
        c
    }

    fn key_auth() -> SshAuth {
        SshAuth::Key { path: "/k".into() }
    }

    #[test]
    fn saves_ssh_secret_under_its_own_key() {
        let (st, secrets, dir) = state_with_memory();
        let c = st
            .save_connection(
                ssh_cfg(SshAuth::Password),
                Some("dbpw".into()),
                Some("pw".into()),
            )
            .unwrap();
        assert_eq!(
            secrets.get(&ssh_secret_key(&c.id)).unwrap().as_deref(),
            Some("pw")
        );
        assert_eq!(
            secrets.get(&db_password_key(&c.id)).unwrap().as_deref(),
            Some("dbpw")
        );
        let json = std::fs::read_to_string(dir.path().join("connections.json")).unwrap();
        assert!(!json.contains("\"pw\""));
    }

    #[test]
    fn none_keeps_and_empty_deletes_ssh_secret() {
        let (st, secrets, _d) = state_with_memory();
        let c = st
            .save_connection(ssh_cfg(SshAuth::Password), None, Some("pw".into()))
            .unwrap();
        let key = ssh_secret_key(&c.id);
        let c = st.save_connection(c, None, None).unwrap();
        assert_eq!(secrets.get(&key).unwrap().as_deref(), Some("pw"));
        st.save_connection(c, None, Some(String::new())).unwrap();
        assert_eq!(secrets.get(&key).unwrap(), None);
    }

    #[test]
    fn removing_ssh_deletes_its_secret() {
        let (st, secrets, _d) = state_with_memory();
        let c = st
            .save_connection(ssh_cfg(SshAuth::Password), None, Some("pw".into()))
            .unwrap();
        let mut plain = c.clone();
        plain.ssh = None;
        // L'interface envoie `null` quand SSH est désactivé.
        st.save_connection(plain, None, None).unwrap();
        assert_eq!(secrets.get(&ssh_secret_key(&c.id)).unwrap(), None);
    }

    #[test]
    fn changing_ssh_method_without_secret_deletes_it() {
        let (st, secrets, _d) = state_with_memory();
        let c = st
            .save_connection(ssh_cfg(SshAuth::Password), None, Some("pw".into()))
            .unwrap();
        let mut keyed = c.clone();
        keyed.ssh.as_mut().unwrap().auth = key_auth();
        st.save_connection(keyed, None, None).unwrap();
        assert_eq!(secrets.get(&ssh_secret_key(&c.id)).unwrap(), None);
    }

    #[test]
    fn same_ssh_method_keeps_secret_when_none() {
        let (st, secrets, _d) = state_with_memory();
        let c = st
            .save_connection(ssh_cfg(key_auth()), None, Some("kp".into()))
            .unwrap();
        let mut other = c.clone();
        other.ssh.as_mut().unwrap().auth = SshAuth::Key {
            path: "/autre".into(),
        };
        st.save_connection(other, None, None).unwrap();
        assert_eq!(
            secrets.get(&ssh_secret_key(&c.id)).unwrap().as_deref(),
            Some("kp")
        );
    }

    #[test]
    fn sqlite_deletes_both_secrets() {
        let (st, secrets, _d) = state_with_memory();
        let mut cfg = sqlite_cfg("/x.db".into());
        cfg.id = "lite".into();
        secrets.set(&db_password_key("lite"), "a").unwrap();
        secrets.set(&ssh_secret_key("lite"), "b").unwrap();
        st.save_connection(cfg, Some("x".into()), Some("y".into()))
            .unwrap();
        assert_eq!(secrets.get(&db_password_key("lite")).unwrap(), None);
        assert_eq!(secrets.get(&ssh_secret_key("lite")).unwrap(), None);
    }

    #[test]
    fn delete_connection_deletes_ssh_secret() {
        let (st, secrets, _d) = state_with_memory();
        let c = st
            .save_connection(
                ssh_cfg(SshAuth::Password),
                Some("d".into()),
                Some("pw".into()),
            )
            .unwrap();
        st.delete_connection(&c.id).unwrap();
        assert_eq!(secrets.get(&ssh_secret_key(&c.id)).unwrap(), None);
        assert_eq!(secrets.get(&db_password_key(&c.id)).unwrap(), None);
    }

    #[cfg(unix)]
    fn set_readonly(dir: &Path, ro: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = if ro { 0o555 } else { 0o755 };
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn failed_save_of_new_connection_removes_written_secrets() {
        let (st, secrets, dir) = state_with_memory();
        set_readonly(dir.path(), true);
        let mut cfg = ssh_cfg(SshAuth::Password);
        cfg.id = "new-id".into();
        let r = st.save_connection(cfg, Some("d".into()), Some("pw".into()));
        set_readonly(dir.path(), false);
        assert!(r.is_err());
        assert_eq!(secrets.get(&db_password_key("new-id")).unwrap(), None);
        assert_eq!(secrets.get(&ssh_secret_key("new-id")).unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn failed_save_of_existing_connection_restores_secrets() {
        let (st, secrets, dir) = state_with_memory();
        let c = st
            .save_connection(
                ssh_cfg(SshAuth::Password),
                Some("d".into()),
                Some("pw".into()),
            )
            .unwrap();
        let mut keyed = c.clone();
        keyed.ssh.as_mut().unwrap().auth = key_auth();
        set_readonly(dir.path(), true);
        let r = st.save_connection(keyed, Some("d2".into()), Some("kp".into()));
        set_readonly(dir.path(), false);
        assert!(r.is_err());
        assert_eq!(
            secrets.get(&ssh_secret_key(&c.id)).unwrap().as_deref(),
            Some("pw")
        );
        assert_eq!(
            secrets.get(&db_password_key(&c.id)).unwrap().as_deref(),
            Some("d")
        );
        let reloaded = AppState::new(dir.path().into(), secrets.clone(), files(dir.path()));
        assert_eq!(
            reloaded.list_connections()[0].ssh.as_ref().unwrap().auth,
            SshAuth::Password
        );
    }

    #[test]
    fn unknown_host_error_carries_details() {
        let info = HostKeyInfo {
            host: "bastion".into(),
            port: 2222,
            algorithm: "ssh-ed25519".into(),
            fingerprint: "SHA256:abc".into(),
            public_key: "ssh-ed25519 AAAA".into(),
        };
        let e = CommandError::from(CoreError::SshUnknownHost(info.clone()));
        assert_eq!(e.code, "ssh_unknown_host");
        assert_eq!(e.details, Some(serde_json::to_value(&info).unwrap()));
        let plain = CommandError::from(CoreError::NotFound("x".into()));
        assert_eq!(plain.details, None);
        assert!(!serde_json::to_string(&plain).unwrap().contains("details"));
    }

    const ED_A: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIrPreuz/28ywUr6IQA3Dtq8oTQ6I2q594UH3+Sawpv7";

    #[test]
    fn trust_ssh_host_writes_app_known_hosts() {
        let (st, _s, dir) = state_with_memory();
        st.trust_ssh_host("bastion", 2222, ED_A).unwrap();
        let txt = std::fs::read_to_string(dir.path().join("known_hosts")).unwrap();
        assert!(txt.contains("[bastion]:2222 ssh-ed25519 "), "{txt}");
    }

    #[test]
    fn trust_ssh_host_rejects_garbage() {
        let (st, _s, _d) = state_with_memory();
        assert_eq!(
            st.trust_ssh_host("bastion", 22, "pas une clé")
                .unwrap_err()
                .code,
            "invalid"
        );
    }

    #[test]
    fn same_ssh_method_helper() {
        let pw = ssh_cfg(SshAuth::Password);
        let key = ssh_cfg(key_auth());
        let other_key = ssh_cfg(SshAuth::Key {
            path: "/autre".into(),
        });
        let none = pg_cfg();
        assert!(same_ssh_method(&pw, &pw));
        assert!(same_ssh_method(&key, &other_key));
        assert!(!same_ssh_method(&pw, &key));
        assert!(!same_ssh_method(&key, &pw));
        assert!(!same_ssh_method(&none, &pw));
        assert!(!same_ssh_method(&pw, &none));
        assert!(!same_ssh_method(&none, &none));
    }

    #[test]
    fn test_credentials_never_reuse_secret_after_method_change() {
        let (st, _s, _d) = state_with_memory();
        let c = st
            .save_connection(
                ssh_cfg(SshAuth::Password),
                Some("d".into()),
                Some("pw".into()),
            )
            .unwrap();
        // Même méthode : secret enregistré.
        let creds = st.credentials_for_test(&c, None, None).unwrap();
        assert_eq!(creds.ssh_secret.as_deref(), Some("pw"));
        assert_eq!(creds.db_password.as_deref(), Some("d"));
        // Mot de passe -> clé : l'ancien mot de passe ne sert pas de phrase secrète.
        let mut keyed = c.clone();
        keyed.ssh.as_mut().unwrap().auth = key_auth();
        assert_eq!(
            st.credentials_for_test(&keyed, None, None)
                .unwrap()
                .ssh_secret,
            None
        );
        // Une valeur saisie reste utilisée telle quelle.
        let typed = st
            .credentials_for_test(&keyed, None, Some("kp".into()))
            .unwrap();
        assert_eq!(typed.ssh_secret.as_deref(), Some("kp"));
        // SSH retiré.
        let mut plain = c.clone();
        plain.ssh = None;
        assert_eq!(
            st.credentials_for_test(&plain, None, None)
                .unwrap()
                .ssh_secret,
            None
        );
    }

    #[test]
    fn test_credentials_never_send_secret_to_another_ssh_server() {
        let (st, _s, _d) = state_with_memory();
        let c = st
            .save_connection(ssh_cfg(SshAuth::Password), None, Some("pw".into()))
            .unwrap();
        let reuse = |edit: &dyn Fn(&mut meridian_core::store::SshConfig)| {
            let mut x = c.clone();
            edit(x.ssh.as_mut().unwrap());
            st.credentials_for_test(&x, None, None).unwrap().ssh_secret
        };
        assert_eq!(reuse(&|_| {}).as_deref(), Some("pw"));
        assert_eq!(reuse(&|s| s.host = "evil".into()), None);
        assert_eq!(reuse(&|s| s.port = Some(2223)), None);
        assert_eq!(reuse(&|s| s.port = None), None);
        assert_eq!(reuse(&|s| s.user = "root".into()), None);
        // Un port implicite vaut 22.
        let mut implicit = c.clone();
        implicit.ssh.as_mut().unwrap().port = None;
        let saved = st
            .save_connection(implicit.clone(), None, Some("pw22".into()))
            .unwrap();
        let mut explicit = saved.clone();
        explicit.ssh.as_mut().unwrap().port = Some(22);
        assert_eq!(
            st.credentials_for_test(&explicit, None, None)
                .unwrap()
                .ssh_secret
                .as_deref(),
            Some("pw22")
        );
    }

    #[test]
    fn test_credentials_never_send_passphrase_as_password() {
        let (st, _s, _d) = state_with_memory();
        let c = st
            .save_connection(ssh_cfg(key_auth()), None, Some("phrase".into()))
            .unwrap();
        let mut pw = c.clone();
        pw.ssh.as_mut().unwrap().auth = SshAuth::Password;
        assert_eq!(
            st.credentials_for_test(&pw, None, None).unwrap().ssh_secret,
            None
        );
    }

    #[test]
    fn connect_credentials_carry_stored_ssh_secret() {
        let (st, _s, _d) = state_with_memory();
        let c = st
            .save_connection(
                ssh_cfg(SshAuth::Password),
                Some("d".into()),
                Some("pw".into()),
            )
            .unwrap();
        let creds = st.credentials_for_connect(&c).unwrap();
        assert_eq!(creds.ssh_secret.as_deref(), Some("pw"));
        assert_eq!(creds.db_password.as_deref(), Some("d"));
    }

    fn csv_opts() -> meridian_core::export::ExportOptions {
        meridian_core::export::ExportOptions {
            format: meridian_core::export::ExportFormat::Csv,
            bom: false,
        }
    }

    fn table_source(name: &str) -> ExportSource {
        ExportSource::Table {
            table: table(name),
            sort: vec![],
            filters: vec![],
        }
    }

    #[tokio::test]
    async fn get_structure_delegates() {
        let (st, _s, _d) = state_with_memory();
        let (_f, path) = fixture_with_table("t", 1);
        let sid = sqlite_session(&st, path).await;
        let s = st.get_structure(&sid, table("t")).await.unwrap();
        assert!(!s.columns.is_empty());
    }

    #[tokio::test]
    async fn export_data_writes_file_and_reports() {
        let (st, _s, _d) = state_with_memory();
        let (_f, path) = fixture_with_table("t", 25);
        let sid = sqlite_session(&st, path).await;
        let out_dir = tempdir();
        let out = out_dir.path().join("t.csv");
        let seen = Arc::new(Mutex::new(Vec::<u64>::new()));
        let seen2 = seen.clone();
        let n = st
            .export_data(
                &sid,
                "e1",
                table_source("t"),
                csv_opts(),
                out.clone(),
                move |r| seen2.lock().unwrap().push(r),
            )
            .await
            .unwrap();
        assert_eq!(n, 25);
        assert_eq!(seen.lock().unwrap().last().copied(), Some(25));
        assert!(out.exists());
    }

    #[tokio::test]
    async fn export_data_unknown_session_is_error() {
        let (st, _s, _d) = state_with_memory();
        let out_dir = tempdir();
        let e = st
            .export_data(
                "nope",
                "e1",
                table_source("t"),
                csv_opts(),
                out_dir.path().join("x.csv"),
                |_| {},
            )
            .await
            .unwrap_err();
        assert_eq!(e.code, "not_found");
        let e = st.cancel_export("nope", "e1").await.unwrap_err();
        assert_eq!(e.code, "not_found");
        let e = st.get_structure("nope", table("t")).await.unwrap_err();
        assert_eq!(e.code, "not_found");
    }

    #[tokio::test]
    async fn cancel_export_stops_running_export() {
        let (st, _s, _d) = state_with_memory();
        let st = Arc::new(st);
        let (_f, path) = fixture_with_table("big", 200_000);
        let sid = sqlite_session(&st, path).await;
        let out_dir = tempdir();
        let out = out_dir.path().join("big.csv");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
        let task = {
            let (st, sid, out) = (st.clone(), sid.clone(), out.clone());
            tokio::spawn(async move {
                st.export_data(&sid, "e1", table_source("big"), csv_opts(), out, move |r| {
                    let _ = tx.send(r);
                })
                .await
            })
        };
        rx.recv().await.expect("l'export doit démarrer");
        st.cancel_export(&sid, "e1").await.unwrap();
        let e = task.await.unwrap().unwrap_err();
        assert_eq!(e.code, "cancelled");
        assert!(!out.exists());
        assert!(!out_dir.path().join("big.csv.part").exists());
    }

    #[tokio::test]
    async fn export_channel_is_separate_from_query_channel() {
        let (st, _s, _d) = state_with_memory();
        let (_f, path) = fixture_with_table("t", 5);
        let sid = sqlite_session(&st, path).await;
        let q = QueryChannel {
            id: "query:1".into(),
            database: None,
        };
        st.run_statement(&sid, q, "BEGIN").await.unwrap();
        let out_dir = tempdir();
        let n = st
            .export_data(
                &sid,
                "e2",
                table_source("t"),
                csv_opts(),
                out_dir.path().join("t.csv"),
                |_| {},
            )
            .await
            .unwrap();
        assert_eq!(n, 5);
    }
}
