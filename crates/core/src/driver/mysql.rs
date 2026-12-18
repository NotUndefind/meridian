mod value;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use mysql_async::prelude::Queryable;
use mysql_async::{
    Conn, OptsBuilder, Params, Pool, PoolConstraints, PoolOpts, Row, SslOpts, TxOpts,
};
use tokio::sync::Semaphore;

pub use value::mysql_to_value;

use super::{row_gone_error, Driver, SELF_SIGNED_HINT};
use crate::error::{CoreError, Result};
use crate::model::{
    Change, Column, ColumnKind, DbObject, Filter, ObjectKind, Page, PageQuery, QueryChannel,
    QueryResult, RowCount, SchemaObjects, TableRef, Value,
};
use crate::sql::{
    build_change, count_rows, qualified_table, select_page_projected, Dialect, MySql, Projection,
};
use crate::store::{ConnectionConfig, SslMode};

const DEFAULT_PORT: u16 = 3306;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Connexions du pool.
const POOL_MAX: usize = 4;
/// Comptages simultanés au plus : un `COUNT(*)` peut durer, il reste toujours
/// `POOL_MAX - COUNT_SLOTS` connexions pour afficher les pages.
const COUNT_SLOTS: usize = 2;
/// Inactivité avant les sondes TCP : une connexion morte est détectée au lieu de bloquer.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(30);
const _: () = assert!(
    COUNT_SLOTS < POOL_MAX,
    "les comptages doivent laisser des connexions"
);
const SYSTEM_DATABASES: [&str; 4] = ["information_schema", "performance_schema", "mysql", "sys"];
/// Mode strict pour la session seulement (jamais au niveau global) : une valeur invalide
/// échoue et annule le lot au lieu d'être réécrite sans bruit (`'abc'` → 0 dans un INT).
const STRICT_SQL_MODE: &str =
    "SET SESSION sql_mode = CONCAT_WS(',', @@SESSION.sql_mode, 'STRICT_ALL_TABLES')";

/// Driver MySQL / MariaDB. Chaque appel prend sa propre connexion dans le pool :
/// un `count` lent ne bloque pas l'affichage des pages (les comptages sont limités à `COUNT_SLOTS`).
pub struct MySqlDriver {
    pool: Pool,
    count_slots: Semaphore,
    /// `hôte:port`, cité dans les erreurs de connexion.
    address: String,
    /// Certificat vérifié : une erreur TLS suggère « SSL sans vérification ».
    verify_tls: bool,
    connect_timeout: Duration,
    /// Valeurs des colonnes enum par table (base, nom), lues une fois dans
    /// `information_schema` ; vidé à chaque `objects` (rafraîchissement de la barre latérale).
    enum_cache: Mutex<HashMap<(Option<String>, String), EnumColumns>>,
}

/// Colonnes enum d'une table et leurs valeurs.
type EnumColumns = Vec<(String, Vec<String>)>;

impl MySqlDriver {
    pub async fn connect(
        cfg: &ConnectionConfig,
        password: Option<String>,
        via: Option<SocketAddr>,
    ) -> Result<MySqlDriver> {
        Self::connect_with_timeout(cfg, password, via, CONNECT_TIMEOUT).await
    }

    async fn connect_with_timeout(
        cfg: &ConnectionConfig,
        password: Option<String>,
        via: Option<SocketAddr>,
        connect_timeout: Duration,
    ) -> Result<MySqlDriver> {
        let host = cfg.host.as_deref().unwrap_or("localhost");
        let port = cfg.port.unwrap_or(DEFAULT_PORT);
        let driver = MySqlDriver {
            pool: Pool::new(pool_opts(cfg, password, via)),
            count_slots: Semaphore::new(COUNT_SLOTS),
            address: match via {
                Some(_) => format!("{host}:{port} (via SSH)"),
                None => format!("{host}:{port}"),
            },
            verify_tls: cfg.ssl == SslMode::Verify,
            connect_timeout,
            enum_cache: Mutex::default(),
        };
        // Valide les paramètres tout de suite ; le pool gère ensuite les reconnexions.
        drop(driver.conn().await?);
        Ok(driver)
    }

    /// Renseigne `enum_values` des colonnes `Enum` (cache par table). Échec non
    /// bloquant et non mis en cache : le filtre retombe alors sur un champ texte.
    async fn fill_enum_values(&self, conn: &mut Conn, t: &TableRef, columns: &mut [Column]) {
        let key = (t.database.clone(), t.name.clone());
        let cache = || {
            self.enum_cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let cached = cache().get(&key).cloned();
        let found = match cached {
            Some(found) => found,
            None => match read_enum_columns(conn, t).await {
                Some(found) => {
                    cache().insert(key, found.clone());
                    found
                }
                None => return,
            },
        };
        for (name, values) in found {
            if let Some(c) = columns
                .iter_mut()
                .find(|c| c.kind == ColumnKind::Enum && c.name == name)
            {
                c.enum_values = values;
            }
        }
    }

    /// Connexion du pool ; son ouverture est bornée par `connect_timeout`.
    async fn conn(&self) -> Result<Conn> {
        tokio::time::timeout(self.connect_timeout, self.pool.get_conn())
            .await
            .map_err(|_| {
                CoreError::Connection(format!(
                    "Délai de connexion dépassé ({} s) pour {}",
                    self.connect_timeout.as_secs_f32(),
                    self.address
                ))
            })?
            .map_err(|e| connection_err(&self.address, self.verify_tls, e))
    }
}

/// Options du pool pour `cfg`.
fn pool_opts(
    cfg: &ConnectionConfig,
    password: Option<String>,
    via: Option<SocketAddr>,
) -> OptsBuilder {
    let constraints = PoolConstraints::new(1, POOL_MAX).expect("1 ≤ POOL_MAX");
    let host = cfg.host.as_deref().unwrap_or("localhost");
    let (connect_host, connect_port) = match via {
        Some(via) => (via.ip().to_string(), via.port()),
        None => (host.to_string(), cfg.port.unwrap_or(DEFAULT_PORT)),
    };
    OptsBuilder::default()
        .ip_or_hostname(connect_host)
        .tcp_port(connect_port)
        .user(cfg.user.clone())
        .pass(password)
        .db_name(cfg.database.clone())
        .prefer_socket(false)
        // Une valeur réécrite à l'identique compte comme ligne trouvée (sinon 0 ligne affectée).
        .client_found_rows(true)
        .ssl_opts(ssl_opts(cfg.ssl, host, via.is_some()))
        // `setup` (et non `init`) : rejoué aussi après la réinitialisation d'une connexion rendue au pool.
        .setup(vec!["SET NAMES utf8mb4", STRICT_SQL_MODE])
        .tcp_keepalive(Some(KEEPALIVE_IDLE))
        .pool_opts(PoolOpts::default().with_constraints(constraints))
}

/// Options TLS. `Verify` contrôle certificat et nom d'hôte ; à travers un
/// tunnel (`via`), le nom attendu reste le vrai hôte `tls_host`, pas `127.0.0.1`.
fn ssl_opts(mode: SslMode, tls_host: &str, via: bool) -> Option<SslOpts> {
    match mode {
        SslMode::Off => None,
        SslMode::Verify => {
            let opts = SslOpts::default();
            Some(if via {
                opts.with_danger_tls_hostname_override(Some(tls_host.to_string()))
            } else {
                opts
            })
        }
        SslMode::NoVerify => Some(
            SslOpts::default()
                .with_danger_accept_invalid_certs(true)
                .with_danger_skip_domain_validation(true),
        ),
    }
}

/// Erreur du serveur telle quelle ; erreur réseau préfixée par `hôte:port`.
/// Avec `verify_tls`, une erreur TLS suggère « SSL sans vérification ».
fn connection_err(address: &str, verify_tls: bool, e: mysql_async::Error) -> CoreError {
    match e {
        mysql_async::Error::Server(s) => CoreError::Connection(s.message),
        mysql_async::Error::Io(mysql_async::IoError::Tls(_)) if verify_tls => {
            CoreError::Connection(format!("{address} : {e} {SELF_SIGNED_HINT}"))
        }
        e => CoreError::Connection(format!("{address} : {e}")),
    }
}

/// Paramètres positionnels : jamais d'interpolation dans le SQL.
fn to_params(params: &[Option<String>]) -> Params {
    if params.is_empty() {
        return Params::Empty;
    }
    Params::Positional(
        params
            .iter()
            .map(|p| match p {
                Some(s) => mysql_async::Value::Bytes(s.clone().into_bytes()),
                None => mysql_async::Value::NULL,
            })
            .collect(),
    )
}

fn query_err(e: mysql_async::Error) -> CoreError {
    match e {
        mysql_async::Error::Server(s) => CoreError::Query(s.message),
        e => CoreError::Query(e.to_string()),
    }
}

#[async_trait]
impl Driver for MySqlDriver {
    fn dialect(&self) -> &dyn Dialect {
        &MySql
    }

    async fn databases(&self) -> Result<Vec<String>> {
        let mut conn = self.conn().await?;
        let mut dbs: Vec<String> = conn.query("SHOW DATABASES").await.map_err(query_err)?;
        dbs.retain(|db| !SYSTEM_DATABASES.contains(&db.as_str()));
        dbs.sort();
        Ok(dbs)
    }

    async fn objects(&self, database: &str) -> Result<Vec<SchemaObjects>> {
        self.enum_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        let mut conn = self.conn().await?;
        let rows: Vec<(String, String)> = conn
            .exec(
                "SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = ? AND TABLE_TYPE IN ('BASE TABLE', 'VIEW')",
                (database,),
            )
            .await
            .map_err(query_err)?;
        let mut objects: Vec<DbObject> = rows
            .into_iter()
            .map(|(name, ty)| DbObject {
                name,
                kind: if ty == "VIEW" {
                    ObjectKind::View
                } else {
                    ObjectKind::Table
                },
            })
            .collect();
        objects.sort_by(|a, b| {
            (a.kind == ObjectKind::View, &a.name).cmp(&(b.kind == ObjectKind::View, &b.name))
        });
        Ok(vec![SchemaObjects {
            schema: None,
            objects,
        }])
    }

    async fn page(&self, q: &PageQuery) -> Result<Page> {
        let mut conn = self.conn().await?;
        let stmt = conn
            .prep(format!(
                "SELECT * FROM {}",
                qualified_table(&MySql, &q.table)
            ))
            .await
            .map_err(query_err)?;
        let table_columns = stmt.columns();
        let binary: Vec<bool> = table_columns.iter().map(value::is_binary).collect();
        let mut columns: Vec<Column> = table_columns
            .iter()
            .map(|c| Column {
                name: c.name_str().into_owned(),
                type_name: value::type_name(c),
                editable: !value::is_binary(c) && value::type_name(c) != "vector",
                kind: value::column_kind(c),
                enum_values: vec![],
            })
            .collect();
        if columns.iter().any(|c| c.kind == ColumnKind::Enum) {
            self.fill_enum_values(&mut conn, &q.table, &mut columns)
                .await;
        }
        let projected: Vec<(String, Projection)> = columns
            .iter()
            .zip(&binary)
            .map(|(c, &bin)| {
                let p = if bin {
                    Projection::BytesPreview
                } else {
                    Projection::Plain
                };
                (c.name.clone(), p)
            })
            .collect();
        let built = select_page_projected(&MySql, q, &projected);
        let rows: Vec<Row> = conn
            .exec_iter(built.sql.as_str(), to_params(&built.params))
            .await
            .map_err(query_err)?
            .collect_and_drop()
            .await
            .map_err(query_err)?;

        let limit = q.limit as usize;
        let mut out = Vec::with_capacity(rows.len().min(limit + 1));
        for row in rows {
            let result_columns = row.columns();
            let mut it = result_columns.iter().zip(row.unwrap());
            let mut cells = Vec::with_capacity(binary.len());
            for &bin in &binary {
                let cell = if bin {
                    // `_m{i}_len` puis `_m{i}` (aperçu hexadécimal).
                    let len = it.next().map(|(_, v)| v);
                    let hex = it.next().map(|(_, v)| v);
                    preview_cell(len, hex)
                } else {
                    it.next().map_or(Value::Null, |(c, v)| mysql_to_value(c, v))
                };
                cells.push(cell);
            }
            out.push(cells);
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
        let mut conn = self.conn().await?;
        conn.exec(
            "SELECT COLUMN_NAME FROM information_schema.KEY_COLUMN_USAGE \
             WHERE CONSTRAINT_NAME = 'PRIMARY' \
               AND TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ? \
             ORDER BY ORDINAL_POSITION",
            (t.database.as_deref(), t.name.as_str()),
        )
        .await
        .map_err(query_err)
    }

    async fn apply(&self, t: &TableRef, changes: &[Change]) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let built = changes
            .iter()
            .map(|c| build_change(&MySql, t, c))
            .collect::<Result<Vec<_>>>()?;
        let mut conn = self.conn().await?;
        let mut tx = conn
            .start_transaction(TxOpts::default())
            .await
            .map_err(query_err)?;
        let outcome = async {
            for (i, (change, b)) in changes.iter().zip(&built).enumerate() {
                tx.exec_drop(b.sql.as_str(), to_params(&b.params))
                    .await
                    .map_err(query_err)?;
                if !matches!(change, Change::Insert { .. }) && tx.affected_rows() != 1 {
                    return Err(row_gone_error(i));
                }
            }
            Ok(())
        }
        .await;
        match outcome {
            Ok(()) => tx.commit().await.map_err(query_err),
            Err(e) => {
                // Échec du rollback ignoré : l'erreur d'origine est plus utile.
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn run(&self, _ch: &QueryChannel, _sql: &str, _max_rows: u32) -> Result<QueryResult> {
        Err(CoreError::Unsupported(
            "Exécution SQL pas encore disponible pour ce moteur.".into(),
        ))
    }

    async fn cancel(&self, _channel_id: &str) -> Result<()> {
        Err(CoreError::Unsupported(
            "Exécution SQL pas encore disponible pour ce moteur.".into(),
        ))
    }

    async fn close_channel(&self, _channel_id: &str) {}

    async fn count(&self, t: &TableRef, filters: &[Filter]) -> Result<RowCount> {
        // Pris avant la connexion : un comptage en attente n'occupe pas le pool.
        let _slot = self
            .count_slots
            .acquire()
            .await
            .expect("le sémaphore n'est jamais fermé");
        let built = count_rows(&MySql, t, filters);
        let mut conn = self.conn().await?;
        let n: Option<u64> = conn
            .exec_first(built.sql.as_str(), to_params(&built.params))
            .await
            .map_err(query_err)?;
        Ok(RowCount {
            rows: n.unwrap_or(0),
            estimated: false,
        })
    }
}

/// Colonnes enum de `t` d'après `information_schema` ; `None` si la lecture échoue.
async fn read_enum_columns(conn: &mut Conn, t: &TableRef) -> Option<EnumColumns> {
    let found: Vec<(String, String)> = conn
        .exec(
            "SELECT COLUMN_NAME, COLUMN_TYPE FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ? \
             AND DATA_TYPE = 'enum'",
            (t.database.as_deref(), t.name.as_str()),
        )
        .await
        .ok()?;
    Some(
        found
            .into_iter()
            .map(|(name, ty)| (name, value::parse_enum_values(&ty)))
            .collect(),
    )
}

/// Cellule binaire à partir de sa taille (`OCTET_LENGTH`) et de son aperçu hexadécimal.
fn preview_cell(len: Option<mysql_async::Value>, hex: Option<mysql_async::Value>) -> Value {
    use mysql_async::Value as My;
    let len = match len {
        Some(My::Int(n)) => usize::try_from(n).unwrap_or(0),
        Some(My::UInt(n)) => usize::try_from(n).unwrap_or(usize::MAX),
        Some(My::Bytes(b)) => String::from_utf8_lossy(&b).parse().unwrap_or(0),
        _ => return Value::Null,
    };
    let preview_hex = match hex {
        Some(My::Bytes(b)) => String::from_utf8_lossy(&b).into_owned(),
        _ => String::new(),
    };
    Value::Bytes { len, preview_hex }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn silent_server_times_out_naming_host_and_port() {
        // Accepte la connexion TCP mais n'envoie jamais le message d'accueil.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let _held: Vec<_> = listener.incoming().collect();
        });
        let cfg = ConnectionConfig {
            id: String::new(),
            name: String::new(),
            engine: crate::store::Engine::MySql,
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
        let err = MySqlDriver::connect_with_timeout(&cfg, None, None, Duration::from_millis(200))
            .await
            .err()
            .expect("la connexion doit expirer");
        assert!(started.elapsed() < Duration::from_secs(5));
        match err {
            CoreError::Connection(m) => assert!(m.contains(&format!("127.0.0.1:{port}")), "{m}"),
            e => panic!("erreur inattendue : {e:?}"),
        }
    }

    /// Serveurs Docker de test (`docker-compose.test.yml`), surchargeables comme dans `tests/common`.
    fn docker_servers() -> Vec<(ConnectionConfig, Option<String>)> {
        [
            (
                "MERIDIAN_TEST_MYSQL",
                "mysql://meridian:meridian@127.0.0.1:53306/meridian",
            ),
            (
                "MERIDIAN_TEST_MARIADB",
                "mysql://meridian:meridian@127.0.0.1:53307/meridian",
            ),
        ]
        .into_iter()
        .map(|(var, default)| {
            let url = std::env::var(var).unwrap_or_else(|_| default.to_string());
            let parsed = crate::url::parse_connection_url(&url).unwrap();
            (parsed.connection, parsed.password)
        })
        .collect()
    }

    #[tokio::test]
    #[ignore = "docker"]
    async fn charset_survives_connection_reset() {
        // Le pool réinitialise chaque connexion rendue (COM_RESET_CONNECTION) :
        // `SET NAMES utf8mb4` doit être rejoué ensuite.
        for (cfg, pw) in docker_servers() {
            let d = MySqlDriver::connect(&cfg, pw, None).await.unwrap();
            let mut conn = d.conn().await.unwrap();
            let q = "SELECT @@character_set_client, @@collation_connection";
            let before: Option<(String, String)> = conn.query_first(q).await.unwrap();
            assert_eq!(before.as_ref().unwrap().0, "utf8mb4");
            conn.query_drop("SET NAMES latin1").await.unwrap();
            conn.reset().await.unwrap();
            let after: Option<(String, String)> = conn.query_first(q).await.unwrap();
            assert_eq!(after, before, "{:?}", cfg.port);
        }
    }

    #[tokio::test]
    #[ignore = "docker"]
    async fn strict_sql_mode_survives_connection_reset() {
        // Mode strict forcé par session (jamais au niveau global) : une valeur invalide
        // doit échouer au lieu d'être réécrite (`'abc'` → 0). Rejoué après COM_RESET_CONNECTION.
        for (cfg, pw) in docker_servers() {
            let d = MySqlDriver::connect(&cfg, pw, None).await.unwrap();
            let mut conn = d.conn().await.unwrap();
            let q = "SELECT @@SESSION.sql_mode";
            let mode: Option<String> = conn.query_first(q).await.unwrap();
            assert!(
                mode.as_deref().unwrap().contains("STRICT_ALL_TABLES"),
                "{:?}: {mode:?}",
                cfg.port
            );
            conn.query_drop("SET SESSION sql_mode = ''").await.unwrap();
            conn.reset().await.unwrap();
            let after: Option<String> = conn.query_first(q).await.unwrap();
            assert!(
                after.as_deref().unwrap().contains("STRICT_ALL_TABLES"),
                "{:?}: {after:?}",
                cfg.port
            );
        }
    }

    #[test]
    fn pool_opts_replay_charset_after_reset_and_keep_alive() {
        let cfg = ConnectionConfig {
            id: String::new(),
            name: String::new(),
            engine: crate::store::Engine::MySql,
            host: Some("h".into()),
            port: None,
            user: None,
            database: None,
            file: None,
            group_id: None,
            color: None,
            ssl: SslMode::Off,
            ssh: None,
        };
        let opts = mysql_async::Opts::from(pool_opts(&cfg, None, None));
        // `setup` est rejoué après COM_RESET_CONNECTION, `init` non.
        assert_eq!(
            opts.setup(),
            ["SET NAMES utf8mb4".to_string(), STRICT_SQL_MODE.to_string()]
        );
        assert_eq!(opts.tcp_keepalive(), Some(KEEPALIVE_IDLE));
        assert_eq!(opts.pool_opts().constraints().max(), POOL_MAX);
    }

    #[test]
    fn preview_cell_reads_length_and_hex() {
        use mysql_async::Value as My;
        assert_eq!(
            preview_cell(Some(My::Int(2)), Some(My::Bytes(b"00ff".to_vec()))),
            Value::Bytes {
                len: 2,
                preview_hex: "00ff".into()
            }
        );
        assert_eq!(preview_cell(Some(My::NULL), Some(My::NULL)), Value::Null);
    }

    #[test]
    fn ssl_opts_by_mode() {
        assert!(ssl_opts(SslMode::Off, "h", false).is_none());
        let v = ssl_opts(SslMode::Verify, "h", false).unwrap();
        assert!(
            !v.accept_invalid_certs()
                && !v.skip_domain_validation()
                && v.tls_hostname_override().is_none()
        );
        let n = ssl_opts(SslMode::NoVerify, "h", false).unwrap();
        assert!(n.accept_invalid_certs() && n.skip_domain_validation());
    }

    #[test]
    fn ssl_opts_verify_via_overrides_hostname() {
        assert_eq!(
            ssl_opts(SslMode::Verify, "db.example.com", true)
                .unwrap()
                .tls_hostname_override(),
            Some("db.example.com")
        );
    }
}
