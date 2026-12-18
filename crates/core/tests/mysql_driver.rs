//! Tests d'intégration MySQL et MariaDB : nécessitent `docker compose -f docker-compose.test.yml up -d --wait`.
//! Chaque scénario tourne sur les deux serveurs.
mod common;

use meridian_core::driver::mysql::MySqlDriver;
use meridian_core::driver::Driver;
use meridian_core::error::CoreError;
use meridian_core::model::{ObjectKind, PageQuery, RowCount, Sort, TableRef, Value};
use meridian_core::store::{ConnectionConfig, SslMode};
use serde_json::json;

type Server = (&'static str, ConnectionConfig, Option<String>);

fn servers() -> Vec<Server> {
    let (my, my_pw) = common::mysql_config();
    let (maria, maria_pw) = common::mariadb_config();
    vec![("mysql", my, my_pw), ("mariadb", maria, maria_pw)]
}

async fn driver(cfg: &ConnectionConfig, password: &Option<String>) -> MySqlDriver {
    MySqlDriver::connect(cfg, password.clone(), None)
        .await
        .unwrap()
}

fn tricky() -> TableRef {
    TableRef {
        database: Some("meridian".into()),
        schema: None,
        name: "tricky".into(),
    }
}

fn by_id(t: TableRef, limit: u32) -> PageQuery {
    PageQuery {
        table: t,
        sort: vec![Sort {
            column: "id".into(),
            descending: false,
        }],
        offset: 0,
        limit,
        filters: vec![],
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn objects_lists_tables_then_views() {
    for (server, cfg, pw) in servers() {
        let objs = driver(&cfg, &pw).await.objects("meridian").await.unwrap();
        assert_eq!(objs.len(), 1, "{server}");
        assert_eq!(objs[0].schema, None, "{server}");
        let list: Vec<_> = objs[0]
            .objects
            .iter()
            .map(|o| (o.name.as_str(), o.kind))
            .collect();
        assert_eq!(
            list,
            [
                ("tricky", ObjectKind::Table),
                ("v_tricky", ObjectKind::View)
            ],
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn page_maps_tricky_values() {
    for (server, cfg, pw) in servers() {
        let page = driver(&cfg, &pw)
            .await
            .page(&by_id(tricky(), 300))
            .await
            .unwrap();
        let names: Vec<_> = page.columns.iter().map(|c| c.name.as_str()).collect();
        let row = &page.rows[0];
        let cell = |name: &str| &row[names.iter().position(|n| *n == name).unwrap()];

        assert_eq!(cell("id"), &Value::Int(1), "{server}");
        assert_eq!(
            cell("ubig"),
            &Value::Decimal("18446744073709551615".into()),
            "{server}"
        );
        assert_eq!(
            cell("dec_"),
            &Value::Decimal("12345678901234567890.1234567890".into()),
            "{server}"
        );
        let j = if server == "mysql" {
            Value::Json(json!({"a":1}))
        } else {
            Value::Text(r#"{"a":1}"#.into())
        };
        assert_eq!(cell("j"), &j, "{server}");
        assert_eq!(
            cell("b"),
            &Value::Bytes {
                len: 2,
                preview_hex: "00ff".into()
            },
            "{server}"
        );
        assert_eq!(
            cell("at"),
            &Value::Timestamp("2026-01-02 03:04:05.123456".into()),
            "{server}"
        );
        assert_eq!(cell("t"), &Value::Time("-838:59:59".into()), "{server}");
        assert_eq!(cell("d"), &Value::Date("2026-01-02".into()), "{server}");
        assert_eq!(cell("e"), &Value::Text("ok".into()), "{server}");
        assert_eq!(cell("s"), &Value::Text("émoji 🚀".into()), "{server}");
        assert_eq!(cell("flag"), &Value::Int(1), "{server}");
        assert_eq!(cell("order"), &Value::Text("r".into()), "{server}");
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn huge_blob_only_previewed() {
    for (server, cfg, pw) in servers() {
        let page = driver(&cfg, &pw)
            .await
            .page(&by_id(tricky(), 300))
            .await
            .unwrap();
        let b = page.columns.iter().position(|c| c.name == "b").unwrap();
        assert_eq!(
            page.rows[1][b],
            Value::Bytes {
                len: 5_000_000,
                preview_hex: "ab".repeat(32)
            },
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn databases_hide_system_schemas() {
    for (server, cfg, pw) in servers() {
        let dbs = driver(&cfg, &pw).await.databases().await.unwrap();
        assert!(dbs.iter().any(|n| n == "meridian"), "{server} {dbs:?}");
        assert!(
            dbs.iter().any(|n| n == "meridian_other"),
            "{server} {dbs:?}"
        );
        for hidden in ["information_schema", "performance_schema", "mysql", "sys"] {
            assert!(!dbs.iter().any(|n| n == hidden), "{server} {dbs:?}");
        }
        let mut sorted = dbs.clone();
        sorted.sort();
        assert_eq!(dbs, sorted, "{server}");
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn page_reports_has_more_and_count() {
    for (server, cfg, pw) in servers() {
        let d = driver(&cfg, &pw).await;
        let page = d.page(&by_id(tricky(), 1)).await.unwrap();
        assert_eq!(page.rows.len(), 1, "{server}");
        assert!(page.has_more, "{server}");
        assert_eq!(
            d.count(&tricky(), &[]).await.unwrap(),
            RowCount {
                rows: 2,
                estimated: false
            },
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn wrong_password_is_connection_error() {
    for (server, cfg, _) in servers() {
        match MySqlDriver::connect(&cfg, Some("faux".into()), None).await {
            Err(CoreError::Connection(m)) => assert!(!m.is_empty(), "{server}"),
            Err(e) => panic!("{server} : erreur inattendue : {e:?}"),
            Ok(_) => panic!("{server} : la connexion aurait dû échouer"),
        }
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn slow_counts_leave_connections_for_pages() {
    use mysql_async::prelude::Queryable;
    for (server, cfg, pw) in servers() {
        // Une table libre pour la page, et un verrou qui bloque les comptages sur `tricky`.
        let url = format!(
            "mysql://meridian:{}@{}:{}/meridian",
            pw.clone().unwrap_or_default(),
            cfg.host.clone().unwrap(),
            cfg.port.unwrap()
        );
        let mut admin = mysql_async::Conn::from_url(url).await.unwrap();
        admin
            .query_drop("CREATE TABLE IF NOT EXISTS meridian_other.free (id INT PRIMARY KEY)")
            .await
            .unwrap();
        admin.query_drop("LOCK TABLES tricky WRITE").await.unwrap();

        let d = std::sync::Arc::new(driver(&cfg, &pw).await);
        let counts: Vec<_> = (0..4)
            .map(|_| {
                let d = d.clone();
                tokio::spawn(async move { d.count(&tricky(), &[]).await })
            })
            .collect();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        let free = TableRef {
            database: Some("meridian_other".into()),
            schema: None,
            name: "free".into(),
        };
        let page =
            tokio::time::timeout(std::time::Duration::from_secs(5), d.page(&by_id(free, 10)))
                .await
                .unwrap_or_else(|_| panic!("{server} : la page attend une connexion"));
        admin.query_drop("UNLOCK TABLES").await.unwrap();
        page.unwrap_or_else(|e| panic!("{server} : {e:?}"));
        for c in counts {
            assert_eq!(c.await.unwrap().unwrap().rows, 2, "{server}");
        }
        admin.disconnect().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn verify_rejects_self_signed_with_hint() {
    for (server, mut cfg, pw) in servers() {
        cfg.ssl = SslMode::Verify;
        match MySqlDriver::connect(&cfg, pw, None).await {
            Err(CoreError::Connection(m)) => assert!(m.contains("auto-signé"), "{server} : {m}"),
            Err(e) => panic!("{server} : erreur inattendue : {e:?}"),
            Ok(_) => panic!("{server} : la connexion aurait dû échouer"),
        }
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn no_verify_accepts_self_signed() {
    for (server, mut cfg, pw) in servers() {
        cfg.ssl = SslMode::NoVerify;
        let d = MySqlDriver::connect(&cfg, pw, None).await.unwrap();
        let page = d.page(&by_id(tricky(), 1)).await.unwrap();
        assert_eq!(page.rows.len(), 1, "{server}");
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn via_connects_to_local_address() {
    for (server, mut cfg, pw) in servers() {
        let via = std::net::SocketAddr::new(
            cfg.host.as_deref().unwrap().parse().unwrap(),
            cfg.port.unwrap(),
        );
        cfg.host = Some("db.invalid".into());
        MySqlDriver::connect(&cfg, pw, Some(via))
            .await
            .unwrap_or_else(|e| panic!("{server} : {e:?}"));
    }
}
