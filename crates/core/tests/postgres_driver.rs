//! Tests d'intégration PostgreSQL : nécessitent `docker compose -f docker-compose.test.yml up -d --wait`.
mod common;

use std::time::Duration;

use meridian_core::driver::postgres::PostgresDriver;
use meridian_core::driver::Driver;
use meridian_core::error::CoreError;
use meridian_core::model::{ObjectKind, PageQuery, RowCount, Sort, TableRef, Value};
use meridian_core::store::SslMode;
use serde_json::json;
use tokio::sync::RwLock;

/// Le test de reconnexion coupe toutes les connexions « Meridian » : il prend le
/// verrou en écriture, les autres tests en lecture, pour ne pas se gêner.
static BACKENDS: RwLock<()> = RwLock::const_new(());

async fn driver() -> PostgresDriver {
    let (cfg, password) = common::pg_config();
    PostgresDriver::connect(&cfg, password, None).await.unwrap()
}

fn table(schema: &str, name: &str) -> TableRef {
    TableRef {
        database: None,
        schema: Some(schema.into()),
        name: name.into(),
    }
}

fn by_id(t: TableRef) -> PageQuery {
    PageQuery {
        table: t,
        sort: vec![Sort {
            column: "id".into(),
            descending: false,
        }],
        offset: 0,
        limit: 300,
        filters: vec![],
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn objects_lists_user_schemas_only() {
    let _g = BACKENDS.read().await;
    let objs = driver().await.objects("meridian").await.unwrap();
    let schemas: Vec<_> = objs.iter().map(|s| s.schema.clone().unwrap()).collect();
    assert_eq!(schemas, ["billing", "public"]);
    let public: Vec<_> = objs[1]
        .objects
        .iter()
        .map(|o| (o.name.as_str(), o.kind))
        .collect();
    assert_eq!(
        public,
        [
            ("big", ObjectKind::Table),
            ("parted", ObjectKind::Table),
            ("tricky", ObjectKind::Table),
            ("mv", ObjectKind::View),
            ("v_tricky", ObjectKind::View),
        ]
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn page_maps_tricky_values() {
    let _g = BACKENDS.read().await;
    let page = driver()
        .await
        .page(&by_id(table("public", "tricky")))
        .await
        .unwrap();
    assert_eq!(page.columns[3].type_name, "text[]");
    let names: Vec<_> = page.columns.iter().map(|c| c.name.as_str()).collect();
    let row = &page.rows[0];
    let cell = |name: &str| &row[names.iter().position(|n| *n == name).unwrap()];

    assert_eq!(cell("id"), &Value::Int(1));
    assert_eq!(cell("j"), &Value::Json(json!({"a":1,"é":"🚀"})));
    assert_eq!(
        cell("u"),
        &Value::Uuid("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11".into())
    );
    assert_eq!(
        cell("tags"),
        &Value::Array(vec![
            Value::Text("x,y".into()),
            Value::Null,
            Value::Text("q\"uote".into())
        ])
    );
    assert_eq!(
        cell("big"),
        &Value::Decimal("123456789012345678901234567890.1234567890".into())
    );
    assert!(
        matches!(cell("at"), Value::Timestamp(t) if t.starts_with("2026-01-02")),
        "{:?}",
        cell("at")
    );
    assert_eq!(
        cell("b"),
        &Value::Bytes {
            len: 2,
            preview_hex: "00ff".into()
        }
    );
    assert_eq!(cell("m"), &Value::Text("ok".into()));
    assert!(
        matches!(cell("iv"), Value::Unknown { type_name, .. } if type_name == "interval"),
        "{:?}",
        cell("iv")
    );
    assert_eq!(cell("e"), &Value::Text("a@b.fr".into()));
    assert_eq!(cell("f"), &Value::Decimal("NaN".into()));
    assert_eq!(cell("order"), &Value::Text("r".into()));
}

#[tokio::test]
#[ignore = "docker"]
async fn huge_bytea_only_previewed() {
    let _g = BACKENDS.read().await;
    let page = driver()
        .await
        .page(&by_id(table("public", "tricky")))
        .await
        .unwrap();
    let b = page.columns.iter().position(|c| c.name == "b").unwrap();
    assert_eq!(
        page.rows[1][b],
        Value::Bytes {
            len: 5_000_000,
            preview_hex: "ab".repeat(32)
        }
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn count_estimates_big_tables() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let big = d.count(&table("public", "big"), &[]).await.unwrap();
    assert!(big.estimated, "{big:?}");
    assert!(big.rows > 900_000, "{big:?}");
    assert_eq!(
        d.count(&table("public", "tricky"), &[]).await.unwrap(),
        RowCount {
            rows: 2,
            estimated: false
        }
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn databases_and_second_database() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let dbs = d.databases().await.unwrap();
    assert!(dbs.iter().any(|n| n == "meridian"), "{dbs:?}");
    assert!(dbs.iter().any(|n| n == "meridian_other"), "{dbs:?}");
    assert!(!dbs.iter().any(|n| n == "template0"), "{dbs:?}");
    d.objects("meridian_other").await.unwrap();
}

#[tokio::test]
#[ignore = "docker"]
async fn page_reconnects_after_backend_terminated() {
    let _g = BACKENDS.write().await;
    let d1 = driver().await;
    let q = by_id(table("public", "tricky"));
    d1.page(&q).await.unwrap();

    // Connexion « d2 » qui coupe les sessions Meridian sauf la sienne.
    let (cfg, password) = common::pg_config();
    let mut pg = tokio_postgres::Config::new();
    pg.host(cfg.host.as_deref().unwrap())
        .port(cfg.port.unwrap())
        .user(cfg.user.as_deref().unwrap())
        .password(password.unwrap_or_default())
        .dbname(cfg.database.as_deref().unwrap())
        .application_name("Meridian");
    let (d2, conn) = pg.connect(tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(conn);
    let killed = d2
        .query(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE application_name = 'Meridian' AND pid <> pg_backend_pid()",
            &[],
        )
        .await
        .unwrap();
    assert!(!killed.is_empty());

    tokio::time::sleep(Duration::from_millis(300)).await;
    d1.page(&q).await.unwrap();
}

#[tokio::test]
#[ignore = "docker"]
async fn wrong_password_is_connection_error() {
    let _g = BACKENDS.read().await;
    let (cfg, _) = common::pg_config();
    match PostgresDriver::connect(&cfg, Some("faux".into()), None).await {
        Err(CoreError::Connection(m)) => assert!(!m.is_empty()),
        Err(e) => panic!("erreur inattendue : {e:?}"),
        Ok(_) => panic!("la connexion aurait dû échouer"),
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn verify_rejects_self_signed_with_hint() {
    let _g = BACKENDS.read().await;
    let (mut cfg, pw) = common::pg_config();
    cfg.ssl = SslMode::Verify;
    match PostgresDriver::connect(&cfg, pw, None).await {
        Err(CoreError::Connection(m)) => assert!(m.contains("auto-signé"), "{m}"),
        Err(e) => panic!("erreur inattendue : {e:?}"),
        Ok(_) => panic!("la connexion aurait dû échouer"),
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn no_verify_accepts_self_signed() {
    let _g = BACKENDS.read().await;
    let (mut cfg, pw) = common::pg_config();
    cfg.ssl = SslMode::NoVerify;
    let d = PostgresDriver::connect(&cfg, pw, None).await.unwrap();
    let mut q = by_id(table("public", "tricky"));
    q.limit = 1;
    assert_eq!(d.page(&q).await.unwrap().rows.len(), 1);
}

#[tokio::test]
#[ignore = "docker"]
async fn via_connects_to_local_address() {
    let _g = BACKENDS.read().await;
    let (mut cfg, pw) = common::pg_config();
    let via = std::net::SocketAddr::new(
        cfg.host.as_deref().unwrap().parse().unwrap(),
        cfg.port.unwrap(),
    );
    cfg.host = Some("db.invalid".into());
    PostgresDriver::connect(&cfg, pw, Some(via)).await.unwrap();
}
