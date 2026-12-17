use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::Mutex;
use tokio_postgres::types::{Kind, Type};
use tokio_postgres::{Client, NoTls};

use super::Driver;
use crate::error::{CoreError, Result};
use crate::model::{
    Column, DbObject, ObjectKind, Page, PageQuery, RowCount, SchemaObjects, TableRef, Value,
};
use crate::sql::{
    count_rows, qualified_table, select_page_projected, Dialect, Postgres, Projection,
};
use crate::store::ConnectionConfig;

const DEFAULT_PORT: u16 = 5432;
const DEFAULT_DATABASE: &str = "postgres";
const APPLICATION_NAME: &str = "Meridian";
/// Au-delà de ce nombre de lignes estimé, `count` renvoie l'estimation du moteur.
const ESTIMATE_THRESHOLD: f64 = 1_000_000.0;

pub struct PostgresDriver {
    /// Paramètres de connexion, sans la base (choisie à chaque client).
    config: tokio_postgres::Config,
    ssl: bool,
    initial_db: String,
    /// Un client par base, créé à la demande.
    clients: Mutex<HashMap<String, Arc<Client>>>,
}

impl PostgresDriver {
    pub async fn connect(
        cfg: &ConnectionConfig,
        password: Option<String>,
    ) -> Result<PostgresDriver> {
        let mut config = tokio_postgres::Config::new();
        config
            .host(cfg.host.as_deref().unwrap_or("localhost"))
            .port(cfg.port.unwrap_or(DEFAULT_PORT))
            .application_name(APPLICATION_NAME);
        if let Some(user) = &cfg.user {
            config.user(user);
        }
        if let Some(password) = password {
            config.password(password);
        }
        let initial_db = cfg
            .database
            .clone()
            .unwrap_or_else(|| DEFAULT_DATABASE.to_string());
        let driver = PostgresDriver {
            config,
            ssl: cfg.ssl,
            initial_db: initial_db.clone(),
            clients: Mutex::new(HashMap::new()),
        };
        driver.client(&initial_db).await?;
        Ok(driver)
    }

    /// Client de la base `db` ; recréé s'il a été fermé (serveur redémarré, session coupée…).
    async fn client(&self, db: &str) -> Result<Arc<Client>> {
        let mut clients = self.clients.lock().await;
        if let Some(c) = clients.get(db) {
            if !c.is_closed() {
                return Ok(Arc::clone(c));
            }
        }
        let client = Arc::new(self.open(db).await?);
        clients.insert(db.to_string(), Arc::clone(&client));
        Ok(client)
    }

    async fn client_for(&self, t: &TableRef) -> Result<Arc<Client>> {
        self.client(t.database.as_deref().unwrap_or(&self.initial_db))
            .await
    }

    async fn open(&self, db: &str) -> Result<Client> {
        let mut config = self.config.clone();
        config.dbname(db);
        let client = if self.ssl {
            let tls = native_tls::TlsConnector::new()
                .map_err(|e| CoreError::Connection(format!("TLS indisponible : {e}")))?;
            config.ssl_mode(tokio_postgres::config::SslMode::Require);
            let (client, conn) = config
                .connect(postgres_native_tls::MakeTlsConnector::new(tls))
                .await
                .map_err(connection_err)?;
            tokio::spawn(conn);
            client
        } else {
            let (client, conn) = config.connect(NoTls).await.map_err(connection_err)?;
            tokio::spawn(conn);
            client
        };
        client
            .batch_execute("SET DateStyle = 'ISO, YMD'; SET extra_float_digits = 3")
            .await
            .map_err(connection_err)?;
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

fn connection_err(e: tokio_postgres::Error) -> CoreError {
    CoreError::Connection(server_message(&e))
}

fn query_err(e: tokio_postgres::Error) -> CoreError {
    CoreError::Query(server_message(&e))
}

#[async_trait]
impl Driver for PostgresDriver {
    fn dialect(&self) -> &dyn Dialect {
        &Postgres
    }

    async fn databases(&self) -> Result<Vec<String>> {
        let client = self.client(&self.initial_db).await?;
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
        let client = self.client(database).await?;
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
                });
            }
        }
        Ok(out)
    }

    async fn page(&self, q: &PageQuery) -> Result<Page> {
        let client = self.client_for(&q.table).await?;
        let stmt = client
            .prepare(&format!(
                "SELECT * FROM {}",
                qualified_table(&Postgres, &q.table)
            ))
            .await
            .map_err(query_err)?;
        let types: Vec<Type> = stmt.columns().iter().map(|c| c.type_().clone()).collect();
        let columns: Vec<Column> = stmt
            .columns()
            .iter()
            .map(|c| Column {
                name: c.name().to_string(),
                type_name: type_name(c.type_()),
            })
            .collect();
        let projected: Vec<(String, Projection)> = columns
            .iter()
            .zip(&types)
            .map(|(c, t)| {
                let p = if is_bytea(t) {
                    Projection::BytesPreview
                } else {
                    Projection::Text
                };
                (c.name.clone(), p)
            })
            .collect();
        let built = select_page_projected(&Postgres, q, &projected);
        let rows = client.query(&built.sql, &[]).await.map_err(query_err)?;

        let limit = q.limit as usize;
        let mut out = Vec::with_capacity(rows.len().min(limit + 1));
        for row in &rows {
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
        let client = self.client_for(t).await?;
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
        let n: i64 = client
            .query_one(&count_rows(&Postgres, t).sql, &[])
            .await
            .map_err(query_err)?
            .get(0);
        Ok(RowCount {
            rows: u64::try_from(n).unwrap_or(0),
            estimated: false,
        })
    }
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
