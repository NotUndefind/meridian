use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::BytesMut;
use futures_util::{pin_mut, StreamExt};
use postgres_native_tls::MakeTlsConnector;
use tokio::sync::Mutex;
use tokio_postgres::error::SqlState;
use tokio_postgres::types::{to_sql_checked, Format, IsNull, Kind, ToSql, Type};
use tokio_postgres::{CancelToken, Client, NoTls, Row, SimpleQueryMessage, SimpleQueryRow};

mod ddl;
mod export;

use super::{row_gone_error, Driver, SELF_SIGNED_HINT};
use crate::error::{CoreError, Result};
use crate::model::{
    Change, Column, ColumnInfo, ColumnKind, ConstraintInfo, ConstraintKind, DbObject, ExportBatch,
    ExportSource, Filter, ForeignKeyInfo, IndexInfo, ObjectKind, Page, PageQuery, QueryChannel,
    QueryResult, RowCount, SchemaObjects, TableRef, TableStructure, Value,
};
use crate::sql::{
    build_change, count_rows, qualified_table, select_page_projected, Built, Dialect, Postgres,
    Projection,
};
use crate::store::{ConnectionConfig, SslMode};

const DEFAULT_PORT: u16 = 5432;
const DEFAULT_DATABASE: &str = "postgres";
const APPLICATION_NAME: &str = "Meridian";
const KEEPALIVE_IDLE: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Au-delà de ce nombre de lignes estimé, `count` renvoie l'estimation du moteur.
const ESTIMATE_THRESHOLD: f64 = 1_000_000.0;
/// Octets montrés dans l'aperçu d'un `bytea` d'un résultat SQL.
const RESULT_PREVIEW_BYTES: usize = 32;

pub struct PostgresDriver {
    /// Paramètres de connexion, sans la base (choisie à chaque client).
    config: tokio_postgres::Config,
    ssl: SslMode,
    /// `hôte:port` réel, cité dans les erreurs de connexion (suffixé « via SSH » avec `via`).
    address: String,
    connect_timeout: Duration,
    initial_db: String,
    clients: Pool<Client>,
    /// Tenu pendant tout `apply` : une seule transaction à la fois sur les clients `Write`.
    write_lock: Mutex<()>,
    /// Connexions des onglets de requête, hors de `clients`.
    channels: std::sync::Mutex<HashMap<String, Arc<PgChannel>>>,
}

/// Connexion dédiée à un onglet de requête : sa session (transaction, `SET`…)
/// persiste d'une instruction à l'autre.
struct PgChannel {
    database: String,
    /// Tenu pendant tout `run` : une instruction à la fois par canal.
    client: Mutex<Client>,
    /// Pris à l'ouverture : `cancel` l'utilise sans verrouiller `client`.
    cancel: CancelToken,
    /// Annulation demandée pendant l'export en cours (remis à faux par chaque export) :
    /// une demande arrivée au serveur avant le début de la lecture serait perdue,
    /// l'export lit donc aussi ce drapeau entre deux lignes.
    cancelled: AtomicBool,
}

/// Usage d'un client : `count` a le sien, pour qu'un `COUNT(*)` lent ne bloque
/// pas l'affichage des pages ; `apply` aussi, pour que les lectures en cours
/// ne tombent pas dans sa transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Purpose {
    Browse,
    Count,
    Write,
}

/// Paramètre envoyé au format texte : le serveur en déduit le type d'après
/// le contexte (colonne comparée ou affectée).
#[derive(Debug)]
struct TextParam<'a>(Option<&'a str>);

impl ToSql for TextParam<'_> {
    fn to_sql(
        &self,
        _ty: &Type,
        out: &mut BytesMut,
    ) -> std::result::Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match self.0 {
            Some(s) => {
                out.extend_from_slice(s.as_bytes());
                Ok(IsNull::No)
            }
            None => Ok(IsNull::Yes),
        }
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }

    fn encode_format(&self, _ty: &Type) -> Format {
        Format::Text
    }

    to_sql_checked!();
}

/// Paramètres de `built`, au format attendu par `tokio_postgres`.
fn text_params(built: &Built) -> Vec<TextParam<'_>> {
    built
        .params
        .iter()
        .map(|p| TextParam(p.as_deref()))
        .collect()
}

fn as_sql<'a>(params: &'a [TextParam<'_>]) -> Vec<&'a (dyn ToSql + Sync)> {
    params.iter().map(|p| p as &(dyn ToSql + Sync)).collect()
}

impl PostgresDriver {
    pub async fn connect(
        cfg: &ConnectionConfig,
        password: Option<String>,
        via: Option<SocketAddr>,
    ) -> Result<PostgresDriver> {
        Self::connect_with_timeout(cfg, password, via, CONNECT_TIMEOUT).await
    }

    async fn connect_with_timeout(
        cfg: &ConnectionConfig,
        password: Option<String>,
        via: Option<SocketAddr>,
        connect_timeout: Duration,
    ) -> Result<PostgresDriver> {
        let host = cfg.host.as_deref().unwrap_or("localhost");
        let port = cfg.port.unwrap_or(DEFAULT_PORT);
        let mut config = pg_config(cfg, password, via);
        config.connect_timeout(connect_timeout);
        let initial_db = cfg
            .database
            .clone()
            .unwrap_or_else(|| DEFAULT_DATABASE.to_string());
        let driver = PostgresDriver {
            config,
            ssl: cfg.ssl,
            address: match via {
                Some(_) => format!("{host}:{port} (via SSH)"),
                None => format!("{host}:{port}"),
            },
            connect_timeout,
            initial_db: initial_db.clone(),
            clients: Pool::default(),
            write_lock: Mutex::new(()),
            channels: std::sync::Mutex::new(HashMap::new()),
        };
        driver.client(&initial_db, Purpose::Browse).await?;
        Ok(driver)
    }

    /// Client de la base `db` pour `purpose` ; recréé s'il a été fermé
    /// (serveur redémarré, session coupée…).
    async fn client(&self, db: &str, purpose: Purpose) -> Result<Arc<Client>> {
        self.clients
            .get_or_open((db.to_string(), purpose), || self.open(db))
            .await
    }

    async fn client_for(&self, t: &TableRef, purpose: Purpose) -> Result<Arc<Client>> {
        self.client(t.database.as_deref().unwrap_or(&self.initial_db), purpose)
            .await
    }

    /// Ouvre un client ; l'ensemble (TCP, TLS, authentification, `SET`) est
    /// borné par `connect_timeout`.
    async fn open(&self, db: &str) -> Result<Client> {
        tokio::time::timeout(self.connect_timeout, self.open_untimed(db))
            .await
            .map_err(|_| {
                CoreError::Connection(format!(
                    "Délai de connexion dépassé ({} s) pour {}",
                    self.connect_timeout.as_secs_f32(),
                    self.address
                ))
            })?
    }

    async fn open_untimed(&self, db: &str) -> Result<Client> {
        let mut config = self.config.clone();
        config.dbname(db);
        let conn_err = |e| connection_err(&self.address, e);
        let client = if self.ssl != SslMode::Off {
            let tls = tls_connector(self.ssl)?;
            config.ssl_mode(tokio_postgres::config::SslMode::Require);
            let (client, conn) = config
                .connect(postgres_native_tls::MakeTlsConnector::new(tls))
                .await
                .map_err(|e| tls_connection_err(&self.address, self.ssl, e))?;
            tokio::spawn(conn);
            client
        } else {
            let (client, conn) = config.connect(NoTls).await.map_err(conn_err)?;
            tokio::spawn(conn);
            client
        };
        client
            .batch_execute("SET DateStyle = 'ISO, YMD'; SET extra_float_digits = 3")
            .await
            .map_err(conn_err)?;
        Ok(client)
    }

    fn lock_channels(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<PgChannel>>> {
        self.channels.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Canal `ch`, ouvert au premier appel ; rouvert si sa base a changé ou
    /// si sa connexion est fermée.
    async fn channel(&self, ch: &QueryChannel) -> Result<Arc<PgChannel>> {
        let db = ch.database.as_deref().unwrap_or(&self.initial_db);
        let existing = self.lock_channels().get(&ch.id).cloned();
        if let Some(c) = existing {
            if c.database == db && !c.client.lock().await.is_closed() {
                return Ok(c);
            }
        }
        let client = self.open(db).await?;
        let channel = Arc::new(PgChannel {
            database: db.to_string(),
            cancel: client.cancel_token(),
            client: Mutex::new(client),
            cancelled: AtomicBool::new(false),
        });
        self.lock_channels()
            .insert(ch.id.clone(), Arc::clone(&channel));
        Ok(channel)
    }

    /// Demande au serveur d'interrompre l'instruction en cours de `channel`
    /// (nouvelle connexion, comme l'exige le protocole).
    async fn cancel_running(&self, channel: &PgChannel) -> Result<()> {
        // Posé avant l'envoi : un export le voit même si la demande arrive trop tôt au serveur.
        channel.cancelled.store(true, Ordering::SeqCst);
        let sent = if self.ssl != SslMode::Off {
            let tls = MakeTlsConnector::new(tls_connector(self.ssl)?);
            channel.cancel.cancel_query(tls).await
        } else {
            channel.cancel.cancel_query(NoTls).await
        };
        sent.map_err(|e| connection_err(&self.address, e))
    }
}

/// Configuration de connexion (sans base). Avec `via`, on se connecte à
/// l'adresse locale du tunnel mais `host` reste le vrai hôte : tokio-postgres
/// vérifie le certificat TLS contre lui.
fn pg_config(
    cfg: &ConnectionConfig,
    password: Option<String>,
    via: Option<SocketAddr>,
) -> tokio_postgres::Config {
    let host = cfg.host.as_deref().unwrap_or("localhost");
    let mut config = tokio_postgres::Config::new();
    config
        .host(host)
        .port(via.map_or(cfg.port.unwrap_or(DEFAULT_PORT), |v| v.port()))
        .application_name(APPLICATION_NAME)
        .connect_timeout(CONNECT_TIMEOUT)
        .keepalives(true)
        // Sondes TCP après 30 s d'inactivité (2 h par défaut) : une connexion morte ne bloque pas.
        .keepalives_idle(KEEPALIVE_IDLE);
    if let Some(via) = via {
        config.hostaddr(via.ip());
    }
    if let Some(user) = &cfg.user {
        config.user(user);
    }
    if let Some(password) = password {
        config.password(password);
    }
    config
}

/// Connecteur TLS : `Verify` contrôle certificat et nom d'hôte, `NoVerify` accepte tout.
fn tls_connector(mode: SslMode) -> Result<native_tls::TlsConnector> {
    let mut builder = native_tls::TlsConnector::builder();
    if mode == SslMode::NoVerify {
        builder
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true);
    }
    builder
        .build()
        .map_err(|e| CoreError::Connection(format!("TLS indisponible : {e}")))
}

/// Erreur TLS (source convertible en `native_tls::Error`) ?
fn is_tls_error(e: &tokio_postgres::Error) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(err) = source {
        if err.is::<native_tls::Error>() {
            return true;
        }
        source = err.source();
    }
    false
}

/// Comme [`connection_err`] ; en mode `Verify`, une erreur TLS suggère « SSL sans vérification ».
fn tls_connection_err(address: &str, mode: SslMode, e: tokio_postgres::Error) -> CoreError {
    let hint = mode == SslMode::Verify && e.as_db_error().is_none() && is_tls_error(&e);
    match connection_err(address, e) {
        CoreError::Connection(m) if hint => {
            CoreError::Connection(format!("{m} {SELF_SIGNED_HINT}"))
        }
        other => other,
    }
}

/// Client réutilisable tant qu'il n'est pas fermé.
trait Reusable {
    fn is_closed(&self) -> bool;
}

impl Reusable for Client {
    fn is_closed(&self) -> bool {
        Client::is_closed(self)
    }
}

type Slot<C> = Arc<Mutex<Option<Arc<C>>>>;

/// Clients ouverts à la demande, un par (base, usage). Chaque entrée a son
/// propre verrou : une ouverture lente ne bloque que les appels sur la même entrée.
struct Pool<C> {
    slots: std::sync::Mutex<HashMap<(String, Purpose), Slot<C>>>,
}

impl<C> Default for Pool<C> {
    fn default() -> Self {
        Pool {
            slots: std::sync::Mutex::new(HashMap::new()),
        }
    }
}

impl<C: Reusable> Pool<C> {
    async fn get_or_open<F, Fut>(&self, key: (String, Purpose), open: F) -> Result<Arc<C>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<C>>,
    {
        let slot = {
            // Verrou de la table tenu sans aucun `.await`.
            let mut slots = self
                .slots
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            Arc::clone(slots.entry(key).or_default())
        };
        let mut slot = slot.lock().await;
        if let Some(c) = slot.as_ref().filter(|c| !c.is_closed()) {
            return Ok(Arc::clone(c));
        }
        let client = Arc::new(open().await?);
        *slot = Some(Arc::clone(&client));
        Ok(client)
    }
}

/// Message du serveur s'il y en a un, sinon description de l'erreur.
fn server_message(e: &tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(db) => db.message().to_string(),
        None => e.to_string(),
    }
}

/// Erreur du serveur telle quelle ; erreur réseau préfixée par `hôte:port`.
fn connection_err(address: &str, e: tokio_postgres::Error) -> CoreError {
    match e.as_db_error() {
        Some(db) => CoreError::Connection(db.message().to_string()),
        None => CoreError::Connection(format!("{address} : {e}")),
    }
}

/// Ajoute aux schémas les fonctions et procédures (hors agrégats et extensions),
/// une entrée par surcharge, `detail` = arguments d'identité.
async fn push_functions(client: &Client, out: &mut [SchemaObjects]) -> Result<()> {
    let rows = client
        .query(
            "SELECT n.nspname, p.proname, pg_get_function_identity_arguments(p.oid) \
             FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
             WHERE p.prokind IN ('f', 'p') \
               AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
               AND n.nspname NOT LIKE 'pg\\_toast%' AND n.nspname NOT LIKE 'pg\\_temp\\_%' \
               AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.objid = p.oid AND d.deptype = 'e') \
             ORDER BY n.nspname COLLATE \"C\", p.proname COLLATE \"C\", pg_get_function_identity_arguments(p.oid) COLLATE \"C\"",
            &[],
        )
        .await
        .map_err(query_err)?;
    for r in &rows {
        let schema: String = r.get(0);
        if let Some(s) = out
            .iter_mut()
            .find(|s| s.schema.as_deref() == Some(&schema))
        {
            s.objects.push(DbObject {
                name: r.get(1),
                kind: ObjectKind::Function,
                detail: Some(r.get(2)),
            });
        }
    }
    Ok(())
}

fn query_err(e: tokio_postgres::Error) -> CoreError {
    CoreError::Query(server_message(&e))
}

/// Comme [`query_err`], mais une instruction annulée devient `CoreError::Cancelled`.
fn run_err(e: tokio_postgres::Error) -> CoreError {
    if e.code() == Some(&SqlState::QUERY_CANCELED) {
        CoreError::Cancelled
    } else {
        query_err(e)
    }
}

#[async_trait]
impl Driver for PostgresDriver {
    fn dialect(&self) -> &dyn Dialect {
        &Postgres
    }

    async fn databases(&self) -> Result<Vec<String>> {
        let client = self.client(&self.initial_db, Purpose::Browse).await?;
        let rows = client
            .query(
                "SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate \
                 ORDER BY datname COLLATE \"C\"",
                &[],
            )
            .await
            .map_err(query_err)?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    async fn objects(&self, database: &str) -> Result<Vec<SchemaObjects>> {
        const USER_SCHEMA: &str = "n.nspname NOT IN ('pg_catalog', 'information_schema') \
             AND n.nspname NOT LIKE 'pg\\_toast%' AND n.nspname NOT LIKE 'pg\\_temp\\_%'";
        let client = self.client(database, Purpose::Browse).await?;
        let schemas = client
            .query(
                &format!(
                    "SELECT n.nspname FROM pg_namespace n WHERE {USER_SCHEMA} \
                     ORDER BY n.nspname COLLATE \"C\""
                ),
                &[],
            )
            .await
            .map_err(query_err)?;
        let mut out: Vec<SchemaObjects> = schemas
            .iter()
            .map(|r| SchemaObjects {
                schema: Some(r.get(0)),
                objects: vec![],
            })
            .collect();
        let rels = client
            .query(
                &format!(
                    "SELECT n.nspname, c.relname, c.relkind IN ('v', 'm') AS is_view \
                     FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                     WHERE c.relkind IN ('r', 'p', 'v', 'm') AND NOT c.relispartition \
                     AND {USER_SCHEMA} \
                     ORDER BY n.nspname COLLATE \"C\", is_view, c.relname COLLATE \"C\""
                ),
                &[],
            )
            .await
            .map_err(query_err)?;
        for r in &rels {
            let schema: String = r.get(0);
            let kind = if r.get::<_, bool>(2) {
                ObjectKind::View
            } else {
                ObjectKind::Table
            };
            if let Some(s) = out
                .iter_mut()
                .find(|s| s.schema.as_deref() == Some(&schema))
            {
                s.objects.push(DbObject {
                    name: r.get(1),
                    kind,
                    detail: None,
                });
            }
        }
        push_functions(&client, &mut out).await?;
        Ok(out)
    }

    async fn page(&self, q: &PageQuery) -> Result<Page> {
        let client = self.client_for(&q.table, Purpose::Browse).await?;
        let (columns, types) = table_columns(&client, &q.table).await?;
        let projected = projections(&columns, &types, Projection::BytesPreview);
        let built = select_page_projected(&Postgres, q, &projected);
        let params = text_params(&built);
        let rows = client
            .query(&built.sql, &as_sql(&params))
            .await
            .map_err(query_err)?;

        let limit = q.limit as usize;
        let mut out = Vec::with_capacity(rows.len().min(limit + 1));
        for row in &rows {
            out.push(projected_row(row, &types)?);
        }
        let has_more = out.len() > limit;
        out.truncate(limit);
        Ok(Page {
            columns,
            rows: out,
            offset: q.offset,
            has_more,
        })
    }

    async fn primary_key(&self, t: &TableRef) -> Result<Vec<String>> {
        let client = self.client_for(t, Purpose::Browse).await?;
        let rows = client
            .query(
                "SELECT a.attname FROM pg_index i \
                 JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey) \
                 WHERE i.indrelid = to_regclass($1) AND i.indisprimary \
                 ORDER BY array_position(i.indkey::int2[], a.attnum)",
                &[&qualified_table(&Postgres, t)],
            )
            .await
            .map_err(query_err)?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    async fn structure(&self, t: &TableRef) -> Result<TableStructure> {
        let client = self.client_for(t, Purpose::Browse).await?;
        let rel = qualified_table(&Postgres, t);
        let Some(row) = client
            .query_opt(
                "SELECT c.relkind::text, \
                        CASE WHEN c.relkind IN ('v', 'm') THEN pg_get_viewdef(c.oid, true) END, \
                        CASE WHEN c.relkind = 'p' THEN pg_get_partkeydef(c.oid) END \
                 FROM pg_class c WHERE c.oid = to_regclass($1)",
                &[&rel],
            )
            .await
            .map_err(query_err)?
        else {
            return Err(CoreError::NotFound(format!("Table introuvable : {rel}")));
        };
        let relkind: String = row.get(0);
        let view_def: Option<String> = row.get(1);
        let part_key: Option<String> = row.get(2);
        let kind = match (relkind.as_str(), view_def, part_key) {
            ("v", Some(def), _) => ddl::PgRelKind::View { def },
            ("m", Some(def), _) => ddl::PgRelKind::MaterializedView { def },
            ("p", _, Some(key)) => ddl::PgRelKind::Partitioned { key },
            _ => ddl::PgRelKind::Table,
        };

        let columns: Vec<ColumnInfo> = client
            .query(
                "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod), \
                        NOT a.attnotnull, pg_get_expr(d.adbin, d.adrelid), \
                        a.attgenerated::text, a.attidentity::text, \
                        EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = a.attrelid \
                                AND i.indisprimary AND a.attnum = ANY(i.indkey)) \
                 FROM pg_attribute a \
                 LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
                 WHERE a.attrelid = to_regclass($1) AND a.attnum > 0 AND NOT a.attisdropped \
                 ORDER BY a.attnum",
                &[&rel],
            )
            .await
            .map_err(query_err)?
            .iter()
            .map(|r| {
                let expr: Option<String> = r.get(3);
                let generated: String = r.get(4);
                let identity: String = r.get(5);
                let (default, generated) = match (generated.as_str(), identity.as_str()) {
                    ("s", _) => (
                        None,
                        Some(format!(
                            "GENERATED ALWAYS AS ({}) STORED",
                            expr.unwrap_or_default()
                        )),
                    ),
                    ("v", _) => (
                        None,
                        Some(format!(
                            "GENERATED ALWAYS AS ({}) VIRTUAL",
                            expr.unwrap_or_default()
                        )),
                    ),
                    (_, "a") => (None, Some("GENERATED ALWAYS AS IDENTITY".to_string())),
                    (_, "d") => (None, Some("GENERATED BY DEFAULT AS IDENTITY".to_string())),
                    _ => (expr, None),
                };
                ColumnInfo {
                    name: r.get(0),
                    type_name: r.get(1),
                    nullable: r.get(2),
                    default,
                    primary_key: r.get(6),
                    generated,
                }
            })
            .collect();

        let mut indexes = Vec::new();
        let mut loose_index_defs = Vec::new();
        let index_rows = client
            .query(
                "SELECT ic.relname::text, i.indisunique, i.indisprimary, \
                        pg_get_expr(i.indpred, i.indrelid), \
                        ARRAY(SELECT pg_get_indexdef(i.indexrelid, k, true) \
                              FROM generate_series(1, i.indnkeyatts::int) k ORDER BY k)::text[], \
                        pg_get_indexdef(i.indexrelid), \
                        EXISTS (SELECT 1 FROM pg_constraint co WHERE co.conindid = i.indexrelid \
                                AND co.conrelid = i.indrelid AND co.contype IN ('p', 'u', 'x')) \
                 FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid \
                 WHERE i.indrelid = to_regclass($1) AND i.indisvalid \
                 ORDER BY i.indisprimary DESC, ic.relname COLLATE \"C\"",
                &[&rel],
            )
            .await
            .map_err(query_err)?;
        for r in &index_rows {
            indexes.push(IndexInfo {
                name: r.get(0),
                unique: r.get(1),
                primary: r.get(2),
                predicate: r.get(3),
                columns: r.get(4),
            });
            if !r.get::<_, bool>(6) {
                loose_index_defs.push(r.get::<_, String>(5));
            }
        }

        const COLS: &str =
            "ARRAY(SELECT a.attname::text FROM unnest({keys}) WITH ORDINALITY k(n, o) \
             JOIN pg_attribute a ON a.attrelid = {rel} AND a.attnum = k.n ORDER BY k.o)";
        let fk_rows = client
            .query(
                &format!(
                    "SELECT co.conname::text, {}, rn.nspname::text, rc.relname::text, {}, \
                            co.confupdtype::text, co.confdeltype::text \
                     FROM pg_constraint co \
                     JOIN pg_class rc ON rc.oid = co.confrelid \
                     JOIN pg_namespace rn ON rn.oid = rc.relnamespace \
                     WHERE co.conrelid = to_regclass($1) AND co.contype = 'f' \
                     ORDER BY co.conname COLLATE \"C\"",
                    COLS.replace("{keys}", "co.conkey")
                        .replace("{rel}", "co.conrelid"),
                    COLS.replace("{keys}", "co.confkey")
                        .replace("{rel}", "co.confrelid"),
                ),
                &[&rel],
            )
            .await
            .map_err(query_err)?;
        let action = |code: String| {
            match code.as_str() {
                "r" => "RESTRICT",
                "c" => "CASCADE",
                "n" => "SET NULL",
                "d" => "SET DEFAULT",
                _ => "NO ACTION",
            }
            .to_string()
        };
        let foreign_keys: Vec<ForeignKeyInfo> = fk_rows
            .iter()
            .map(|r| ForeignKeyInfo {
                name: r.get(0),
                columns: r.get(1),
                ref_table: TableRef {
                    database: t.database.clone(),
                    schema: Some(r.get(2)),
                    name: r.get(3),
                },
                ref_columns: r.get(4),
                on_update: action(r.get(5)),
                on_delete: action(r.get(6)),
            })
            .collect();

        let constraint_rows = client
            .query(
                "SELECT conname::text, contype::text, pg_get_constraintdef(oid) \
                 FROM pg_constraint \
                 WHERE conrelid = to_regclass($1) AND contype IN ('p', 'u', 'c', 'x', 'f') \
                 ORDER BY array_position(ARRAY['p', 'u', 'c', 'x', 'f'], contype::text), \
                          conname COLLATE \"C\"",
                &[&rel],
            )
            .await
            .map_err(query_err)?;
        let mut constraints = Vec::new();
        let mut ddl_constraints = Vec::new();
        for r in &constraint_rows {
            let name: String = r.get(0);
            let kind = match r.get::<_, String>(1).as_str() {
                "p" => Some(ConstraintKind::PrimaryKey),
                "u" => Some(ConstraintKind::Unique),
                "c" => Some(ConstraintKind::Check),
                "x" => Some(ConstraintKind::Exclusion),
                _ => None,
            };
            let definition: String = r.get(2);
            if let Some(kind) = kind {
                constraints.push(ConstraintInfo {
                    name: name.clone(),
                    kind,
                    definition: definition.clone(),
                });
            }
            ddl_constraints.push((name, definition));
        }

        let ddl = ddl::table_ddl(t, &kind, &columns, &ddl_constraints, &loose_index_defs);
        Ok(TableStructure {
            columns,
            indexes,
            foreign_keys,
            constraints,
            ddl,
        })
    }

    async fn function_ddl(&self, f: &TableRef, detail: Option<&str>) -> Result<String> {
        let client = self.client_for(f, Purpose::Browse).await?;
        let detail = detail.unwrap_or("");
        // `to_regprocedure` refuse les noms d'arguments (« t text ») que renvoie `detail` :
        // on compare donc directement aux arguments d'identité.
        let def: Option<String> = client
            .query_opt(
                "SELECT pg_get_functiondef(p.oid) FROM pg_proc p \
                 JOIN pg_namespace n ON n.oid = p.pronamespace \
                 WHERE p.prokind IN ('f', 'p') \
                   AND n.nspname = COALESCE($1::text, current_schema()) \
                   AND p.proname = $2::text \
                   AND pg_get_function_identity_arguments(p.oid) = $3::text",
                &[&f.schema, &f.name, &detail],
            )
            .await
            .map_err(query_err)?
            .map(|r| r.get(0));
        def.ok_or_else(|| {
            CoreError::NotFound(format!(
                "Fonction introuvable : {}.{}({detail})",
                f.schema.as_deref().unwrap_or("?"),
                f.name
            ))
        })
    }

    async fn apply(&self, t: &TableRef, changes: &[Change]) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let built = changes
            .iter()
            .map(|c| build_change(&Postgres, t, c))
            .collect::<Result<Vec<_>>>()?;
        let _write = self.write_lock.lock().await;
        let client = self.client_for(t, Purpose::Write).await?;
        // Un appel précédent abandonné en cours (future lâchée) a pu laisser une transaction
        // ouverte : on l'annule d'abord, sinon notre COMMIT validerait ses restes.
        // (ROLLBACK hors transaction : simple avertissement du serveur.)
        client
            .batch_execute("ROLLBACK; BEGIN")
            .await
            .map_err(query_err)?;
        let outcome = run_changes(&client, changes, &built).await;
        let result = match outcome {
            Ok(()) => client.batch_execute("COMMIT").await.map_err(query_err),
            Err(e) => Err(e),
        };
        if result.is_err() {
            // Échec du ROLLBACK ignoré : l'erreur d'origine est plus utile.
            let _ = client.batch_execute("ROLLBACK").await;
        }
        result
    }

    async fn run(&self, ch: &QueryChannel, sql: &str, max_rows: u32) -> Result<QueryResult> {
        let channel = self.channel(ch).await?;
        let client = channel.client.lock().await;
        // `prepare` donne les types des colonnes ; une instruction qui ne se
        // prépare pas (plusieurs commandes…) s'exécute quand même, types inconnus.
        let prepared = match client.prepare(sql).await {
            Ok(stmt) => Some(stmt),
            // Annulée pendant la préparation : on n'exécute pas.
            Err(e) if e.code() == Some(&SqlState::QUERY_CANCELED) => {
                return Err(CoreError::Cancelled)
            }
            Err(_) => None,
        };
        let prepared_columns = prepared.as_ref().map_or(&[][..], |s| s.columns());
        let mut types: Vec<Type> = prepared_columns.iter().map(|c| c.type_().clone()).collect();
        let mut columns: Vec<Column> = prepared_columns
            .iter()
            .map(|c| result_column(c.name(), c.type_()))
            .collect();
        let started = Instant::now();
        let stream = client.simple_query_raw(sql).await.map_err(run_err)?;
        pin_mut!(stream);
        let keep = max_rows as usize;
        let (mut rows, mut total_rows, mut affected) = (Vec::new(), 0u64, None);
        while let Some(msg) = stream.next().await {
            match msg.map_err(run_err)? {
                // Sans `prepare`, chaque jeu de lignes remplace le précédent :
                // on garde le dernier.
                SimpleQueryMessage::RowDescription(desc) if prepared.is_none() => {
                    types = vec![Type::UNKNOWN; desc.len()];
                    columns = desc
                        .iter()
                        .map(|c| result_column(c.name(), &Type::UNKNOWN))
                        .collect();
                    rows.clear();
                    total_rows = 0;
                }
                SimpleQueryMessage::Row(row) => {
                    total_rows += 1;
                    if rows.len() < keep {
                        rows.push(result_row(&row, &types, Some(RESULT_PREVIEW_BYTES))?);
                    }
                }
                SimpleQueryMessage::CommandComplete(n) if columns.is_empty() => {
                    affected = Some(n);
                }
                _ => {}
            }
        }
        Ok(QueryResult {
            columns,
            rows,
            total_rows,
            affected,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    async fn cancel(&self, channel_id: &str) -> Result<()> {
        let channel = self.lock_channels().get(channel_id).cloned();
        match channel {
            // `client` libre : rien ne tourne. Ne rien envoyer, sinon la demande
            // pourrait interrompre la prochaine instruction du canal.
            Some(c) if c.client.try_lock().is_err() => self.cancel_running(&c).await,
            _ => Ok(()),
        }
    }

    async fn close_channel(&self, channel_id: &str) {
        // Retiré puis interrompu : une instruction en cours s'arrête et libère
        // la connexion, au lieu de la garder après la fermeture de l'onglet.
        let channel = self.lock_channels().remove(channel_id);
        if let Some(c) = channel {
            if c.client.try_lock().is_err() {
                // Échec ignoré : la connexion est fermée quand `run` se termine.
                let _ = self.cancel_running(&c).await;
            }
        }
    }

    async fn close_all_channels(&self) {
        let channels: Vec<_> = self.lock_channels().drain().map(|(_, c)| c).collect();
        for c in channels {
            if c.client.try_lock().is_err() {
                // Échec ignoré, comme dans `close_channel`.
                let _ = self.cancel_running(&c).await;
            }
        }
    }

    async fn export(
        &self,
        ch: &QueryChannel,
        src: &ExportSource,
        tx: tokio::sync::mpsc::Sender<ExportBatch>,
    ) -> Result<u64> {
        let channel = self.channel(ch).await?;
        let client = channel.client.lock().await;
        // Remis à faux verrou pris : une demande visant une instruction précédente ne compte pas.
        channel.cancelled.store(false, Ordering::SeqCst);
        export::stream(self, &channel, &client, src, tx).await
    }

    async fn count(&self, t: &TableRef, filters: &[Filter]) -> Result<RowCount> {
        let client = self.client_for(t, Purpose::Count).await?;
        if filters.is_empty() {
            let estimate: Option<f64> = client
                .query_opt(
                    "SELECT reltuples::float8 FROM pg_class WHERE oid = to_regclass($1)",
                    &[&qualified_table(&Postgres, t)],
                )
                .await
                .map_err(query_err)?
                .map(|r| r.get(0));
            if let Some(n) = estimate.filter(|n| *n >= ESTIMATE_THRESHOLD) {
                return Ok(RowCount {
                    rows: n as u64,
                    estimated: true,
                });
            }
        }
        let built = count_rows(&Postgres, t, filters);
        let params = text_params(&built);
        let n: i64 = client
            .query_one(&built.sql, &as_sql(&params))
            .await
            .map_err(query_err)?
            .get(0);
        Ok(RowCount {
            rows: u64::try_from(n).unwrap_or(0),
            estimated: false,
        })
    }
}

/// Exécute les modifications dans l'ordre ; Update/Delete doivent toucher
/// exactement une ligne.
async fn run_changes(client: &Client, changes: &[Change], built: &[Built]) -> Result<()> {
    for (i, (c, b)) in changes.iter().zip(built).enumerate() {
        let params = text_params(b);
        let n = client
            .execute(&b.sql, &as_sql(&params))
            .await
            .map_err(query_err)?;
        if !matches!(c, Change::Insert { .. }) && n != 1 {
            return Err(row_gone_error(i));
        }
    }
    Ok(())
}

/// Colonne d'un résultat SQL : jamais modifiable.
fn result_column(name: &str, ty: &Type) -> Column {
    Column {
        name: name.to_string(),
        type_name: type_name(ty),
        editable: false,
        kind: column_kind(ty),
        enum_values: enum_values(ty),
    }
}

/// Colonnes d'une lecture de table (`page`, export) et leurs types.
async fn table_columns(client: &Client, t: &TableRef) -> Result<(Vec<Column>, Vec<Type>)> {
    let stmt = client
        .prepare(&format!("SELECT * FROM {}", qualified_table(&Postgres, t)))
        .await
        .map_err(query_err)?;
    let types: Vec<Type> = stmt.columns().iter().map(|c| c.type_().clone()).collect();
    let columns = stmt
        .columns()
        .iter()
        .map(|c| Column {
            name: c.name().to_string(),
            type_name: type_name(c.type_()),
            editable: is_editable(c.type_()),
            kind: column_kind(c.type_()),
            enum_values: enum_values(c.type_()),
        })
        .collect();
    Ok((columns, types))
}

/// Lecture de chaque colonne : texte, ou `bytes` (aperçu ou valeur entière) pour un `bytea`.
fn projections(columns: &[Column], types: &[Type], bytes: Projection) -> Vec<(String, Projection)> {
    columns
        .iter()
        .zip(types)
        .map(|(c, t)| {
            let p = if is_bytea(t) { bytes } else { Projection::Text };
            (c.name.clone(), p)
        })
        .collect()
}

/// Convertit une ligne lue avec [`projections`] (colonnes `_m{i}`, `_m{i}_len`).
fn projected_row(row: &Row, types: &[Type]) -> Result<Vec<Value>> {
    let mut cells = Vec::with_capacity(types.len());
    for (i, ty) in types.iter().enumerate() {
        let name = format!("_m{i}");
        let cell = if is_bytea(ty) {
            let len: Option<i32> = row
                .try_get(format!("{name}_len").as_str())
                .map_err(query_err)?;
            let hex: Option<String> = row.try_get(name.as_str()).map_err(query_err)?;
            match len {
                None => Value::Null,
                Some(len) => Value::Bytes {
                    len: usize::try_from(len).unwrap_or(0),
                    preview_hex: hex.unwrap_or_default(),
                },
            }
        } else {
            let text: Option<&str> = row.try_get(name.as_str()).map_err(query_err)?;
            text.map_or(Value::Null, |t| pg_text_to_value(ty, t))
        };
        cells.push(cell);
    }
    Ok(cells)
}

/// Convertit une ligne reçue au format texte ; `types` donne le type de chaque colonne.
/// `preview_bytes` : octets gardés d'un `bytea` (`None` : tous, pour l'export).
fn result_row(
    row: &SimpleQueryRow,
    types: &[Type],
    preview_bytes: Option<usize>,
) -> Result<Vec<Value>> {
    types
        .iter()
        .enumerate()
        .map(|(i, ty)| {
            let text = row.try_get(i).map_err(query_err)?;
            Ok(match text {
                None => Value::Null,
                Some(t) if is_bytea(ty) => bytea_value(t, preview_bytes),
                Some(t) => pg_text_to_value(ty, t),
            })
        })
        .collect()
}

/// `bytea` au format `\x…` : longueur en octets et hexadécimal des `preview_bytes`
/// premiers octets (`None` : tous).
fn bytea_value(text: &str, preview_bytes: Option<usize>) -> Value {
    match text.strip_prefix("\\x") {
        Some(hex) => Value::Bytes {
            len: hex.len() / 2,
            preview_hex: match preview_bytes {
                Some(n) => hex[..hex.len().min(n * 2)].to_string(),
                None => hex.to_string(),
            },
        },
        None => Value::Unknown {
            type_name: "bytea".into(),
            text: text.to_string(),
        },
    }
}

/// Modifiable si le type de base n'est ni binaire ni un tableau et que
/// [`scalar`] sait le lire.
fn is_editable(ty: &Type) -> bool {
    let base = base_type(ty);
    *base != Type::BYTEA && !matches!(base.kind(), Kind::Array(_)) && is_scalar(base)
}

/// Type de base d'un domaine (récursivement).
fn base_type(ty: &Type) -> &Type {
    match ty.kind() {
        Kind::Domain(base) => base_type(base),
        _ => ty,
    }
}

fn is_bytea(ty: &Type) -> bool {
    *base_type(ty) == Type::BYTEA
}

/// Famille de type (domaines déroulés).
fn column_kind(ty: &Type) -> ColumnKind {
    let ty = base_type(ty);
    match ty.kind() {
        Kind::Enum(_) => return ColumnKind::Enum,
        Kind::Array(_) => return ColumnKind::Array,
        _ => {}
    }
    if is_text_like(ty) {
        return ColumnKind::Text;
    }
    if ty.schema() != "pg_catalog" {
        return ColumnKind::Other;
    }
    match ty.name() {
        "bool" => ColumnKind::Bool,
        "int2" | "int4" | "int8" | "oid" | "float4" | "float8" | "numeric" => ColumnKind::Number,
        "date" => ColumnKind::Date,
        "timestamp" | "timestamptz" => ColumnKind::Datetime,
        "time" | "timetz" => ColumnKind::Time,
        "uuid" => ColumnKind::Uuid,
        "json" | "jsonb" => ColumnKind::Json,
        "bytea" => ColumnKind::Binary,
        _ => ColumnKind::Other,
    }
}

/// Valeurs d'un enum (domaine déroulé), dans l'ordre `enumsortorder`.
fn enum_values(ty: &Type) -> Vec<String> {
    match base_type(ty).kind() {
        Kind::Enum(values) => values.clone(),
        _ => vec![],
    }
}

/// Nom affiché : `int4`, `text[]`…
fn type_name(ty: &Type) -> String {
    match ty.kind() {
        Kind::Array(elem) => format!("{}[]", elem.name()),
        _ => ty.name().to_string(),
    }
}

/// Convertit la représentation texte d'une valeur non NULL ; n'échoue jamais
/// (repli sur `Value::Unknown`).
pub fn pg_text_to_value(ty: &Type, text: &str) -> Value {
    let ty = base_type(ty);
    let unknown = || Value::Unknown {
        type_name: type_name(ty),
        text: text.to_string(),
    };
    match ty.kind() {
        Kind::Enum(_) => return Value::Text(text.to_string()),
        Kind::Array(elem) => {
            let elem = base_type(elem);
            if !is_scalar(elem) {
                return unknown();
            }
            return match parse_array(text) {
                Some(items) => Value::Array(
                    items
                        .into_iter()
                        .map(|item| {
                            item.map_or(Value::Null, |s| {
                                scalar(elem, &s).unwrap_or_else(|| Value::Unknown {
                                    type_name: type_name(elem),
                                    text: s,
                                })
                            })
                        })
                        .collect(),
                ),
                None => unknown(),
            };
        }
        _ => {}
    }
    scalar(ty, text).unwrap_or_else(unknown)
}

/// Vrai pour les types que [`scalar`] sait convertir.
fn is_scalar(ty: &Type) -> bool {
    matches!(ty.kind(), Kind::Enum(_))
        || is_text_like(ty)
        || (ty.schema() == "pg_catalog"
            && matches!(
                ty.name(),
                "bool"
                    | "int2"
                    | "int4"
                    | "int8"
                    | "oid"
                    | "float4"
                    | "float8"
                    | "numeric"
                    | "json"
                    | "jsonb"
                    | "uuid"
                    | "date"
                    | "time"
                    | "timetz"
                    | "timestamp"
                    | "timestamptz"
            ))
}

fn is_text_like(ty: &Type) -> bool {
    (ty.schema() == "pg_catalog" && matches!(ty.name(), "text" | "varchar" | "bpchar" | "name"))
        || ty.name() == "citext"
}

/// Conversion d'un scalaire pris en charge ; `None` si le type n'est pas géré
/// ou si le texte est illisible.
fn scalar(ty: &Type, text: &str) -> Option<Value> {
    if matches!(ty.kind(), Kind::Enum(_)) || is_text_like(ty) {
        return Some(Value::Text(text.to_string()));
    }
    if ty.schema() != "pg_catalog" {
        return None;
    }
    let v = match ty.name() {
        // `bool::text` donne `true`/`false`, la sortie native `t`/`f`.
        "bool" => match text {
            "t" | "true" => Value::Bool(true),
            "f" | "false" => Value::Bool(false),
            _ => return None,
        },
        "int2" | "int4" | "int8" => Value::Int(text.parse().ok()?),
        "oid" => Value::Int(i64::from(text.parse::<u32>().ok()?)),
        "float4" | "float8" => {
            let f: f64 = text.parse().ok()?;
            if f.is_finite() {
                Value::Float(f)
            } else {
                Value::Decimal(text.to_string())
            }
        }
        "numeric" => Value::Decimal(text.to_string()),
        "json" | "jsonb" => Value::Json(serde_json::from_str(text).ok()?),
        "uuid" => Value::Uuid(text.to_string()),
        "date" => Value::Date(text.to_string()),
        "time" | "timetz" => Value::Time(text.to_string()),
        "timestamp" | "timestamptz" => Value::Timestamp(text.to_string()),
        _ => return None,
    };
    Some(v)
}

/// Découpe un littéral de tableau à une dimension (`{a,"b c",NULL}`).
/// `None` pour un tableau imbriqué ou un littéral mal formé ; `NULL` non cité → `None`.
fn parse_array(text: &str) -> Option<Vec<Option<String>>> {
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    let mut items = Vec::new();
    if inner.trim().is_empty() {
        return Some(items);
    }
    let mut chars = inner.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let item = if chars.next_if_eq(&'"').is_some() {
            let mut s = String::new();
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => s.push(chars.next()?),
                    c => s.push(c),
                }
            }
            while chars.next_if(|c| c.is_whitespace()).is_some() {}
            Some(s)
        } else {
            let mut s = String::new();
            let mut escaped = false;
            while let Some(&c) = chars.peek() {
                match c {
                    ',' => break,
                    '{' | '}' | '"' => return None,
                    '\\' => {
                        chars.next();
                        s.push(chars.next()?);
                        escaped = true;
                        continue;
                    }
                    _ => s.push(c),
                }
                chars.next();
            }
            let s = s.trim_end().to_string();
            if s.is_empty() {
                return None;
            }
            (escaped || !s.eq_ignore_ascii_case("NULL")).then_some(s)
        };
        items.push(item);
        match chars.next() {
            None => return Some(items),
            Some(',') => {}
            Some(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio_postgres::types::Type;

    #[test]
    fn column_kind_by_type() {
        use ColumnKind::*;
        for (ty, kind) in [
            (Type::INT2, Number),
            (Type::INT8, Number),
            (Type::FLOAT8, Number),
            (Type::NUMERIC, Number),
            (Type::BOOL, Bool),
            (Type::DATE, Date),
            (Type::TIMESTAMP, Datetime),
            (Type::TIMESTAMPTZ, Datetime),
            (Type::TIME, Time),
            (Type::TIMETZ, Time),
            (Type::UUID, Uuid),
            (Type::JSONB, Json),
            (Type::TEXT, Text),
            (Type::VARCHAR, Text),
            (Type::BYTEA, Binary),
            (Type::TEXT_ARRAY, Array),
            (Type::INTERVAL, Other),
        ] {
            assert_eq!(column_kind(&ty), kind, "{ty}");
        }
    }

    #[test]
    fn enum_kind_and_values_through_domains() {
        let mood = Type::new(
            "mood".into(),
            90001,
            Kind::Enum(vec!["ok".into(), "ko".into()]),
            "public".into(),
        );
        let wrapped = Type::new(
            "d_mood".into(),
            90002,
            Kind::Domain(mood.clone()),
            "public".into(),
        );
        for ty in [&mood, &wrapped] {
            assert_eq!(column_kind(ty), ColumnKind::Enum);
            assert_eq!(enum_values(ty), ["ok", "ko"]);
        }
        let email = Type::new(
            "email".into(),
            90003,
            Kind::Domain(Type::TEXT),
            "public".into(),
        );
        assert_eq!(column_kind(&email), ColumnKind::Text);
        assert!(enum_values(&Type::TEXT).is_empty());
    }

    #[test]
    fn pg_scalars() {
        assert_eq!(
            pg_text_to_value(&Type::INT8, "9007199254740993"),
            Value::Int(9007199254740993)
        );
        assert_eq!(pg_text_to_value(&Type::BOOL, "f"), Value::Bool(false));
        assert_eq!(
            pg_text_to_value(&Type::FLOAT8, "NaN"),
            Value::Decimal("NaN".into())
        );
        assert_eq!(
            pg_text_to_value(&Type::NUMERIC, "1.50"),
            Value::Decimal("1.50".into())
        );
        assert_eq!(
            pg_text_to_value(&Type::JSONB, r#"{"a": 1}"#),
            Value::Json(json!({"a":1}))
        );
        assert_eq!(
            pg_text_to_value(&Type::INTERVAL, "1 day"),
            Value::Unknown {
                type_name: "interval".into(),
                text: "1 day".into()
            }
        );
    }

    struct Fake {
        closed: std::sync::atomic::AtomicBool,
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                closed: false.into(),
            }
        }
    }

    impl Reusable for Fake {
        fn is_closed(&self) -> bool {
            self.closed.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn key(db: &str, purpose: Purpose) -> (String, Purpose) {
        (db.to_string(), purpose)
    }

    #[tokio::test]
    async fn slow_open_does_not_block_other_clients() {
        let pool = Arc::new(Pool::<Fake>::default());
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let stuck = tokio::spawn({
            let pool = Arc::clone(&pool);
            async move {
                pool.get_or_open(key("a", Purpose::Browse), || async move {
                    started_tx.send(()).unwrap();
                    std::future::pending::<Result<Fake>>().await
                })
                .await
            }
        });
        started_rx.await.unwrap();
        // Autre base, et même base pour `count` : aucun n'attend l'ouverture bloquée.
        for k in [key("b", Purpose::Browse), key("a", Purpose::Count)] {
            let got = tokio::time::timeout(
                Duration::from_secs(1),
                pool.get_or_open(k, || async { Ok(Fake::new()) }),
            )
            .await;
            assert!(got.expect("ouverture bloquée par une autre").is_ok());
        }
        stuck.abort();
    }

    #[tokio::test]
    async fn closed_client_is_reopened_open_one_reused() {
        let pool = Pool::<Fake>::default();
        let first = pool
            .get_or_open(key("a", Purpose::Browse), || async { Ok(Fake::new()) })
            .await
            .unwrap();
        let again = pool
            .get_or_open(key("a", Purpose::Browse), || async {
                panic!("ne doit pas rouvrir un client ouvert")
            })
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        first
            .closed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let reopened = pool
            .get_or_open(key("a", Purpose::Browse), || async { Ok(Fake::new()) })
            .await
            .unwrap();
        assert!(!Arc::ptr_eq(&first, &reopened));
    }

    #[tokio::test]
    async fn silent_server_times_out_naming_host_and_port() {
        // Accepte la connexion TCP mais ne répond jamais au démarrage du protocole.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let _held: Vec<_> = listener.incoming().collect();
        });
        let cfg = ConnectionConfig {
            id: String::new(),
            name: String::new(),
            engine: crate::store::Engine::Postgres,
            host: Some("127.0.0.1".into()),
            port: Some(port),
            user: Some("u".into()),
            database: Some("d".into()),
            file: None,
            group_id: None,
            color: None,
            ssl: SslMode::Off,
            ssh: None,
        };
        let started = std::time::Instant::now();
        let err =
            PostgresDriver::connect_with_timeout(&cfg, None, None, Duration::from_millis(200))
                .await
                .err()
                .expect("la connexion doit expirer");
        assert!(started.elapsed() < Duration::from_secs(5));
        match err {
            CoreError::Connection(m) => assert!(m.contains(&format!("127.0.0.1:{port}")), "{m}"),
            e => panic!("erreur inattendue : {e:?}"),
        }
    }

    fn test_cfg() -> ConnectionConfig {
        ConnectionConfig {
            id: String::new(),
            name: String::new(),
            engine: crate::store::Engine::Postgres,
            host: Some("db.example.com".into()),
            port: Some(5432),
            user: Some("u".into()),
            database: Some("d".into()),
            file: None,
            group_id: None,
            color: None,
            ssl: SslMode::Off,
            ssh: None,
        }
    }

    #[test]
    fn pg_config_via_keeps_real_host() {
        let c = pg_config(&test_cfg(), None, Some("127.0.0.1:40000".parse().unwrap()));
        assert_eq!(
            c.get_hosts(),
            &[tokio_postgres::config::Host::Tcp("db.example.com".into())]
        );
        assert_eq!(
            c.get_hostaddrs(),
            &["127.0.0.1".parse::<std::net::IpAddr>().unwrap()]
        );
        assert_eq!(c.get_ports(), &[40000]);
    }

    #[test]
    fn pg_config_without_via_has_no_hostaddr() {
        let c = pg_config(&test_cfg(), None, None);
        assert!(c.get_hostaddrs().is_empty());
        assert_eq!(c.get_ports(), &[5432]);
    }

    #[test]
    fn tls_connector_builds_for_each_mode() {
        assert!(tls_connector(SslMode::Verify).is_ok());
        assert!(tls_connector(SslMode::NoVerify).is_ok());
    }

    #[test]
    fn bytea_preview_keeps_32_bytes() {
        assert_eq!(
            bytea_value(
                &format!("\\x{}", "ab".repeat(40)),
                Some(RESULT_PREVIEW_BYTES)
            ),
            Value::Bytes {
                len: 40,
                preview_hex: "ab".repeat(32)
            }
        );
        assert!(matches!(bytea_value("abc", None), Value::Unknown { .. }));
    }

    #[test]
    fn bytea_without_limit_keeps_everything() {
        assert_eq!(
            bytea_value(&format!("\\x{}", "ab".repeat(40)), None),
            Value::Bytes {
                len: 40,
                preview_hex: "ab".repeat(40)
            }
        );
    }

    #[test]
    fn pg_arrays() {
        assert_eq!(
            pg_text_to_value(&Type::TEXT_ARRAY, r#"{"x,y",NULL,"q\"uote"}"#),
            Value::Array(vec![
                Value::Text("x,y".into()),
                Value::Null,
                Value::Text("q\"uote".into())
            ])
        );
        assert!(matches!(
            pg_text_to_value(&Type::INT4_ARRAY, "{{1,2},{3,4}}"),
            Value::Unknown { .. }
        ));
    }
}
