mod value;

use std::time::Duration;

use async_trait::async_trait;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, OptsBuilder, Pool, PoolConstraints, PoolOpts, Row, SslOpts};

pub use value::mysql_to_value;

use super::Driver;
use crate::error::{CoreError, Result};
use crate::model::{
    Column, DbObject, ObjectKind, Page, PageQuery, RowCount, SchemaObjects, TableRef, Value,
};
use crate::sql::{count_rows, qualified_table, select_page_projected, Dialect, MySql, Projection};
use crate::store::ConnectionConfig;

const DEFAULT_PORT: u16 = 3306;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const SYSTEM_DATABASES: [&str; 4] = ["information_schema", "performance_schema", "mysql", "sys"];

/// Driver MySQL / MariaDB. Chaque appel prend sa propre connexion dans le pool :
/// un `count` lent ne bloque pas l'affichage des pages.
pub struct MySqlDriver {
    pool: Pool,
    /// `hôte:port`, cité dans les erreurs de connexion.
    address: String,
    connect_timeout: Duration,
}

impl MySqlDriver {
    pub async fn connect(cfg: &ConnectionConfig, password: Option<String>) -> Result<MySqlDriver> {
        Self::connect_with_timeout(cfg, password, CONNECT_TIMEOUT).await
    }

    async fn connect_with_timeout(
        cfg: &ConnectionConfig,
        password: Option<String>,
        connect_timeout: Duration,
    ) -> Result<MySqlDriver> {
        let host = cfg.host.as_deref().unwrap_or("localhost");
        let port = cfg.port.unwrap_or(DEFAULT_PORT);
        let constraints = PoolConstraints::new(1, 4).expect("1 ≤ 4");
        let opts = OptsBuilder::default()
            .ip_or_hostname(host)
            .tcp_port(port)
            .user(cfg.user.clone())
            .pass(password)
            .db_name(cfg.database.clone())
            .prefer_socket(false)
            // Vérification du certificat et du nom d'hôte (réglages par défaut).
            .ssl_opts(cfg.ssl.then(SslOpts::default))
            .init(vec!["SET NAMES utf8mb4"])
            .pool_opts(PoolOpts::default().with_constraints(constraints));
        let driver = MySqlDriver {
            pool: Pool::new(opts),
            address: format!("{host}:{port}"),
            connect_timeout,
        };
        // Valide les paramètres tout de suite ; le pool gère ensuite les reconnexions.
        drop(driver.conn().await?);
        Ok(driver)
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
            .map_err(|e| connection_err(&self.address, e))
    }
}

/// Erreur du serveur telle quelle ; erreur réseau préfixée par `hôte:port`.
fn connection_err(address: &str, e: mysql_async::Error) -> CoreError {
    match e {
        mysql_async::Error::Server(s) => CoreError::Connection(s.message),
        e => CoreError::Connection(format!("{address} : {e}")),
    }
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
        let columns: Vec<Column> = table_columns
            .iter()
            .map(|c| Column {
                name: c.name_str().into_owned(),
                type_name: value::type_name(c),
            })
            .collect();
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
            .exec_iter(built.sql, ())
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

    async fn count(&self, t: &TableRef) -> Result<RowCount> {
        let mut conn = self.conn().await?;
        let n: Option<u64> = conn
            .query_first(count_rows(&MySql, t).sql)
            .await
            .map_err(query_err)?;
        Ok(RowCount {
            rows: n.unwrap_or(0),
            estimated: false,
        })
    }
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
            ssl: false,
        };
        let started = std::time::Instant::now();
        let err = MySqlDriver::connect_with_timeout(&cfg, None, Duration::from_millis(200))
            .await
            .err()
            .expect("la connexion doit expirer");
        assert!(started.elapsed() < Duration::from_secs(5));
        match err {
            CoreError::Connection(m) => assert!(m.contains(&format!("127.0.0.1:{port}")), "{m}"),
            e => panic!("erreur inattendue : {e:?}"),
        }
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
}
