//! Tests d'intégration MySQL et MariaDB : nécessitent `docker compose -f docker-compose.test.yml up -d --wait`.
//! Chaque scénario tourne sur les deux serveurs.
mod common;

use meridian_core::driver::mysql::MySqlDriver;
use meridian_core::driver::Driver;
use meridian_core::error::CoreError;
use meridian_core::model::{
    Assign, Change, ColumnKind, Filter, FilterOp, KeyPart, ObjectKind, PageQuery, QueryChannel,
    RowCount, Sort, TableRef, Value,
};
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
            // Les tables `edit_*` et `q_*` sont créées par les tests d'écriture.
            .filter(|o| !o.name.starts_with("edit_") && !o.name.starts_with("q_"))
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

fn filter(column: &str, op: FilterOp, value: &str) -> Filter {
    Filter {
        column: column.into(),
        op,
        value: value.into(),
        to: String::new(),
    }
}

fn set(column: &str, value: &str) -> Assign {
    Assign {
        column: column.into(),
        value: Some(value.into()),
    }
}

fn key_id(id: i64) -> Vec<KeyPart> {
    vec![KeyPart {
        column: "id".into(),
        value: Value::Int(id),
    }]
}

fn edit_table(name: &str) -> TableRef {
    TableRef {
        database: Some("meridian".into()),
        schema: None,
        name: name.into(),
    }
}

async fn ids_of(d: &MySqlDriver, t: TableRef, filters: Vec<Filter>) -> Vec<Value> {
    let mut q = by_id(t, 300);
    q.filters = filters;
    let page = d.page(&q).await.unwrap();
    let i = page.columns.iter().position(|c| c.name == "id").unwrap();
    page.rows.iter().map(|r| r[i].clone()).collect()
}

async fn column_values(d: &MySqlDriver, t: TableRef, name: &str) -> Vec<Value> {
    let page = d.page(&by_id(t, 300)).await.unwrap();
    let i = page.columns.iter().position(|c| c.name == name).unwrap();
    page.rows.iter().map(|r| r[i].clone()).collect()
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_filters() {
    for (server, cfg, pw) in servers() {
        let d = driver(&cfg, &pw).await;
        let one = vec![Value::Int(1)];
        for f in [
            filter("ubig", FilterOp::Eq, "18446744073709551615"),
            filter("e", FilterOp::Eq, "ok"),
            filter("s", FilterOp::Contains, "ÉMOJI"),
        ] {
            assert_eq!(
                ids_of(&d, tricky(), vec![f.clone()]).await,
                one,
                "{server} {f:?}"
            );
        }
        assert_eq!(
            ids_of(&d, tricky(), vec![filter("at", FilterOp::IsNull, "")]).await,
            vec![Value::Int(2)],
            "{server}"
        );
        assert_eq!(
            d.count(&tricky(), &[filter("at", FilterOp::IsNull, "")])
                .await
                .unwrap(),
            RowCount {
                rows: 1,
                estimated: false
            },
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_primary_key_and_editable() {
    for (server, cfg, pw) in servers() {
        let d = driver(&cfg, &pw).await;
        assert_eq!(d.primary_key(&tricky()).await.unwrap(), ["id"], "{server}");
        assert!(
            d.primary_key(&edit_table("v_tricky"))
                .await
                .unwrap()
                .is_empty(),
            "{server}"
        );
        let page = d.page(&by_id(tricky(), 300)).await.unwrap();
        let editable = |n: &str| page.columns.iter().find(|c| c.name == n).unwrap().editable;
        assert!(!editable("b"), "{server}");
        for n in ["j", "at", "e", "flag"] {
            assert!(editable(n), "{server} {n}");
        }
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn update_with_same_value_is_found() {
    for (server, cfg, pw) in servers() {
        common::mysql_batch(
            (cfg.clone(), pw.clone()),
            "DROP TABLE IF EXISTS edit_same; \
             CREATE TABLE edit_same (id INT PRIMARY KEY, n VARCHAR(10)); \
             INSERT INTO edit_same VALUES (1, 'a')",
        )
        .await;
        let d = driver(&cfg, &pw).await;
        d.apply(
            &edit_table("edit_same"),
            &[Change::Update {
                key: key_id(1),
                set: vec![set("n", "a")],
            }],
        )
        .await
        .unwrap_or_else(|e| panic!("{server}: {e:?}"));
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_apply_batch_and_rollback() {
    for (server, cfg, pw) in servers() {
        common::mysql_batch(
            (cfg.clone(), pw.clone()),
            "DROP TABLE IF EXISTS edit_batch; \
             CREATE TABLE edit_batch (id INT PRIMARY KEY, n VARCHAR(10)); \
             INSERT INTO edit_batch VALUES (1, 'a')",
        )
        .await;
        let d = driver(&cfg, &pw).await;
        let t = edit_table("edit_batch");
        d.apply(
            &t,
            &[
                Change::Insert {
                    values: vec![set("id", "2"), set("n", "b")],
                },
                Change::Delete { key: key_id(1) },
            ],
        )
        .await
        .unwrap();
        assert_eq!(
            column_values(&d, t.clone(), "id").await,
            [Value::Int(2)],
            "{server}"
        );
        let err = d
            .apply(
                &t,
                &[
                    Change::Update {
                        key: key_id(2),
                        set: vec![set("n", "c")],
                    },
                    Change::Delete { key: key_id(99) },
                ],
            )
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::Query(_)), "{server}: {err:?}");
        assert_eq!(
            column_values(&d, t, "n").await,
            [Value::Text("b".into())],
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn invalid_value_rolls_back_whole_batch() {
    // Sans mode strict, MySQL réécrirait 'abc' en 0 et validerait le lot.
    for (server, cfg, pw) in servers() {
        common::mysql_batch(
            (cfg.clone(), pw.clone()),
            "DROP TABLE IF EXISTS edit_bad; \
             CREATE TABLE edit_bad (id INT PRIMARY KEY, k INT); \
             INSERT INTO edit_bad VALUES (1, 1), (2, 2)",
        )
        .await;
        let d = driver(&cfg, &pw).await;
        let t = edit_table("edit_bad");
        let err = d
            .apply(
                &t,
                &[
                    Change::Update {
                        key: key_id(1),
                        set: vec![set("k", "5")],
                    },
                    Change::Update {
                        key: key_id(2),
                        set: vec![set("k", "abc")],
                    },
                ],
            )
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::Query(_)), "{server}: {err:?}");
        assert_eq!(
            column_values(&d, t, "k").await,
            [Value::Int(1), Value::Int(2)],
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_insert_default_values() {
    for (server, cfg, pw) in servers() {
        common::mysql_batch(
            (cfg.clone(), pw.clone()),
            "DROP TABLE IF EXISTS edit_def; \
             CREATE TABLE edit_def (id INT AUTO_INCREMENT PRIMARY KEY, n VARCHAR(5) DEFAULT 'x')",
        )
        .await;
        let d = driver(&cfg, &pw).await;
        let t = edit_table("edit_def");
        d.apply(&t, &[Change::Insert { values: vec![] }])
            .await
            .unwrap();
        assert_eq!(
            column_values(&d, t.clone(), "id").await,
            [Value::Int(1)],
            "{server}"
        );
        assert_eq!(
            column_values(&d, t, "n").await,
            [Value::Text("x".into())],
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_column_kinds_enum_values_and_between() {
    use ColumnKind::*;
    for (server, cfg, pw) in servers() {
        let d = driver(&cfg, &pw).await;
        let page = d.page(&by_id(tricky(), 300)).await.unwrap();
        let col = |n: &str| page.columns.iter().find(|c| c.name == n).unwrap();
        // MariaDB : JSON est un alias de LONGTEXT.
        let json = if server == "mysql" { Json } else { Text };
        for (name, kind) in [
            ("id", Number),
            ("ubig", Number),
            ("dec_", Number),
            ("j", json),
            ("b", Binary),
            ("at", Datetime),
            ("t", Time),
            ("d", Date),
            ("e", Enum),
            ("s", Text),
            ("flag", Bool),
            ("order", Text),
        ] {
            assert_eq!(col(name).kind, kind, "{server} {name}");
        }
        assert_eq!(col("e").enum_values, ["ok", "ko"], "{server}");

        let between = |column: &str, from: &str, to: &str| Filter {
            to: to.into(),
            ..filter(column, FilterOp::Between, from)
        };
        for f in [
            between("d", "2026-01-01", "2026-01-31"),
            between("at", "2026-01-02 00:00:00", "2026-01-02 23:59:59"),
            between("dec_", "1", "1e30"),
            filter("flag", FilterOp::Eq, "1"),
        ] {
            assert_eq!(
                ids_of(&d, tricky(), vec![f.clone()]).await,
                [Value::Int(1)],
                "{server} {f:?}"
            );
        }
        assert_eq!(
            d.count(&tricky(), &[between("d", "2027-01-01", "2027-12-31")])
                .await
                .unwrap()
                .rows,
            0,
            "{server}"
        );

        common::mysql_batch(
            (cfg.clone(), pw.clone()),
            "DROP TABLE IF EXISTS edit_enum; \
             CREATE TABLE edit_enum (id INT PRIMARY KEY, q ENUM('it''s','a,b','z'))",
        )
        .await;
        let page = d.page(&by_id(edit_table("edit_enum"), 10)).await.unwrap();
        assert_eq!(
            page.columns[1].enum_values,
            ["it's", "a,b", "z"],
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn enum_values_cached_until_objects_refresh() {
    for (server, cfg, pw) in servers() {
        common::mysql_batch(
            (cfg.clone(), pw.clone()),
            "DROP TABLE IF EXISTS edit_enum_cache; \
             CREATE TABLE edit_enum_cache (id INT PRIMARY KEY, q ENUM('a','b'))",
        )
        .await;
        let d = driver(&cfg, &pw).await;
        let t = edit_table("edit_enum_cache");
        let values = |p: meridian_core::model::Page| p.columns[1].enum_values.clone();
        assert_eq!(
            values(d.page(&by_id(t.clone(), 10)).await.unwrap()),
            ["a", "b"],
            "{server}"
        );
        common::mysql_batch(
            (cfg.clone(), pw.clone()),
            "ALTER TABLE edit_enum_cache MODIFY q ENUM('a','b','c')",
        )
        .await;
        // Lu une seule fois par table : la page suivante garde les valeurs connues.
        assert_eq!(
            values(d.page(&by_id(t.clone(), 10)).await.unwrap()),
            ["a", "b"],
            "{server}"
        );
        // Rafraîchir les objets (barre latérale) vide le cache.
        d.objects("meridian").await.unwrap();
        assert_eq!(
            values(d.page(&by_id(t, 10)).await.unwrap()),
            ["a", "b", "c"],
            "{server}"
        );
    }
}

fn ch(id: &str) -> QueryChannel {
    QueryChannel {
        id: id.into(),
        database: None,
    }
}

async fn first_cell(d: &MySqlDriver, channel: &QueryChannel, sql: &str) -> Value {
    d.run(channel, sql, 1000).await.unwrap().rows[0][0].clone()
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_run_returns_typed_rows() {
    for (server, cfg, pw) in servers() {
        let r = driver(&cfg, &pw)
            .await
            .run(
                &ch("q"),
                "SELECT 1 AS a, 'x' AS b, NULL AS c, CAST('2026-01-02' AS DATE) AS d",
                1000,
            )
            .await
            .unwrap();
        assert_eq!(
            r.rows[0],
            vec![
                Value::Int(1),
                Value::Text("x".into()),
                Value::Null,
                Value::Date("2026-01-02".into())
            ],
            "{server}"
        );
        assert_eq!(r.columns[0].name, "a", "{server}");
        assert_eq!(r.columns[3].kind, ColumnKind::Date, "{server}");
        assert!(r.columns.iter().all(|c| !c.editable), "{server}");
        assert_eq!((r.total_rows, r.affected), (1, None), "{server}");
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_result_is_capped_and_counted() {
    for (server, cfg, pw) in servers() {
        let d = driver(&cfg, &pw).await;
        let depth = if server == "mysql" {
            "SET SESSION cte_max_recursion_depth = 300000"
        } else {
            "SET SESSION max_recursive_iterations = 300000"
        };
        d.run(&ch("q"), depth, 1000).await.unwrap();
        let r = d
            .run(
                &ch("q"),
                "WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < 200000) \
                 SELECT n FROM s",
                1000,
            )
            .await
            .unwrap();
        assert_eq!((r.rows.len(), r.total_rows), (1000, 200_000), "{server}");
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_statement_without_rows_reports_affected() {
    for (server, cfg, pw) in servers() {
        let d = driver(&cfg, &pw).await;
        d.run(&ch("q"), "DROP TABLE IF EXISTS q_aff", 1000)
            .await
            .unwrap();
        d.run(&ch("q"), "CREATE TABLE q_aff (n INT)", 1000)
            .await
            .unwrap();
        let r = d
            .run(&ch("q"), "INSERT INTO q_aff VALUES (1), (2)", 1000)
            .await
            .unwrap();
        assert_eq!((r.columns.len(), r.affected), (0, Some(2)), "{server}");
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_channel_keeps_transaction_state() {
    for (server, cfg, pw) in servers() {
        common::mysql_batch(
            (cfg.clone(), pw.clone()),
            "DROP TABLE IF EXISTS q_tx; CREATE TABLE q_tx (id INT PRIMARY KEY)",
        )
        .await;
        let d = driver(&cfg, &pw).await;
        d.run(&ch("q"), "START TRANSACTION", 1000).await.unwrap();
        d.run(&ch("q"), "INSERT INTO q_tx VALUES (1)", 1000)
            .await
            .unwrap();
        let page = d.page(&by_id(edit_table("q_tx"), 10)).await.unwrap();
        assert!(
            page.rows.is_empty(),
            "{server} : la navigation ne voit pas la transaction"
        );
        let count = "SELECT COUNT(*) FROM q_tx";
        assert_eq!(
            first_cell(&d, &ch("q"), count).await,
            Value::Int(1),
            "{server}"
        );
        d.run(&ch("q"), "ROLLBACK", 1000).await.unwrap();
        assert_eq!(
            first_cell(&d, &ch("autre"), count).await,
            Value::Int(0),
            "{server}"
        );
        assert_eq!(
            first_cell(&d, &ch("q"), count).await,
            Value::Int(0),
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_channel_uses_its_database_once() {
    for (server, cfg, pw) in servers() {
        let d = driver(&cfg, &pw).await;
        let mut c = ch("q");
        c.database = Some("meridian".into());
        let db = "SELECT DATABASE()";
        assert_eq!(
            first_cell(&d, &c, db).await,
            Value::Text("meridian".into()),
            "{server}"
        );
        // `information_schema` : lisible par tout utilisateur (pas de droit sur `mysql`).
        d.run(&c, "USE information_schema", 1000).await.unwrap();
        // Pas de `USE` forcé à nouveau : le choix fait dans le canal reste.
        assert_eq!(
            first_cell(&d, &c, db).await,
            Value::Text("information_schema".into()),
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_cancel_interrupts_and_channel_survives() {
    for (_, cfg, pw) in servers() {
        common::cancel_scenario(
            std::sync::Arc::new(driver(&cfg, &pw).await),
            "SELECT SLEEP(30)",
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_cancel_without_running_statement_is_noop() {
    for (server, cfg, pw) in servers() {
        let d = driver(&cfg, &pw).await;
        d.cancel("absent").await.unwrap();
        d.run(&ch("q"), "SELECT 1", 1000).await.unwrap();
        d.cancel("q").await.unwrap();
        // Un `SLEEP` qui renvoie 0 n'a pas été interrompu.
        assert_eq!(
            first_cell(&d, &ch("q"), "SELECT SLEEP(0.3)").await,
            Value::Int(0),
            "{server}"
        );
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_close_channel_interrupts_running_statement() {
    for (server, cfg, pw) in servers() {
        let d = std::sync::Arc::new(driver(&cfg, &pw).await);
        let running = tokio::spawn({
            let d = std::sync::Arc::clone(&d);
            async move { d.run(&ch("q"), "SELECT SLEEP(30)", 1000).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        d.close_channel("q").await;
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(5), running)
            .await
            .expect("run doit s'arrêter après close_channel")
            .unwrap();
        assert!(
            matches!(outcome, Err(CoreError::Cancelled)),
            "{server} : {outcome:?}"
        );
        // Un canal fermé est rouvert au prochain run.
        assert_eq!(
            first_cell(&d, &ch("q"), "SELECT 1").await,
            Value::Int(1),
            "{server}"
        );
        d.close_channel("absent").await;
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn mysql_dropped_channel_connection_is_reopened() {
    for (server, cfg, pw) in servers() {
        let d = driver(&cfg, &pw).await;
        let id = first_cell(&d, &ch("q"), "SELECT CONNECTION_ID()").await;
        let Value::Int(id) = id else {
            panic!("{server} : identifiant inattendu {id:?}")
        };
        // Simule un `wait_timeout` : le serveur coupe la connexion du canal.
        d.run(&ch("autre"), &format!("KILL {id}"), 1000)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(
            first_cell(&d, &ch("q"), "SELECT 1").await,
            Value::Int(1),
            "{server}"
        );
    }
}
