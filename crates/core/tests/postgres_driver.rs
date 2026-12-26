//! Tests d'intégration PostgreSQL : nécessitent `docker compose -f docker-compose.test.yml up -d --wait`.
mod common;

use std::time::Duration;

use meridian_core::driver::postgres::PostgresDriver;
use meridian_core::driver::Driver;
use meridian_core::error::CoreError;
use meridian_core::model::{
    Assign, Change, ColumnKind, ConstraintKind, ExportSource, Filter, FilterOp, KeyPart,
    ObjectKind, PageQuery, QueryChannel, RowCount, Sort, TableRef, Value,
};
use meridian_core::store::SslMode;
use serde_json::json;
use tokio::sync::RwLock;

/// Le test de reconnexion coupe toutes les connexions « Meridian » : il prend le
/// verrou en écriture, les autres tests en lecture, pour ne pas se gêner.
static BACKENDS: RwLock<()> = RwLock::const_new(());

/// Les tests de structure recréent les mêmes tables `s6_*` : un seul à la fois.
static S6: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
    let schemas: Vec<_> = schemas.iter().filter(|s| *s != "s6_copy").collect();
    assert_eq!(schemas, ["billing", "public"]);
    // Les tables `edit_*`, `q_*` et `s6_*` sont créées par les autres tests.
    let public: Vec<_> = objs[1]
        .objects
        .iter()
        .filter(|o| {
            o.kind != ObjectKind::Function
                && !o.name.starts_with("edit_")
                && !o.name.starts_with("q_")
                && !o.name.starts_with("s6_")
        })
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

fn key(column: &str, value: Value) -> Vec<KeyPart> {
    vec![KeyPart {
        column: column.into(),
        value,
    }]
}

/// Valeurs de la colonne `name` d'une page.
fn column_of(page: &meridian_core::model::Page, name: &str) -> Vec<Value> {
    let i = page.columns.iter().position(|c| c.name == name).unwrap();
    page.rows.iter().map(|r| r[i].clone()).collect()
}

async fn filtered_ids(d: &PostgresDriver, filters: Vec<Filter>) -> Vec<Value> {
    let mut q = by_id(table("public", "tricky"));
    q.filters = filters;
    column_of(&d.page(&q).await.unwrap(), "id")
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_filters_cast_on_server() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let one = vec![Value::Int(1)];
    assert_eq!(
        filtered_ids(&d, vec![filter("at", FilterOp::Ge, "2026-01-01")]).await,
        one
    );
    assert_eq!(
        filtered_ids(&d, vec![filter("m", FilterOp::Eq, "ok")]).await,
        one
    );
    assert_eq!(
        filtered_ids(&d, vec![filter("j", FilterOp::Contains, "🚀")]).await,
        one
    );
    assert_eq!(
        filtered_ids(&d, vec![filter("e", FilterOp::Eq, "a@b.fr")]).await,
        one
    );
    assert_eq!(
        d.count(
            &table("public", "tricky"),
            &[filter("id", FilterOp::Eq, "2")]
        )
        .await
        .unwrap(),
        RowCount {
            rows: 1,
            estimated: false
        }
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_filtered_count_is_exact_on_big_table() {
    let _g = BACKENDS.read().await;
    assert_eq!(
        driver()
            .await
            .count(&table("public", "big"), &[filter("id", FilterOp::Le, "10")])
            .await
            .unwrap(),
        RowCount {
            rows: 10,
            estimated: false
        }
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_primary_key_and_editable() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    assert_eq!(
        d.primary_key(&table("public", "tricky")).await.unwrap(),
        ["id"]
    );
    assert!(d
        .primary_key(&table("public", "v_tricky"))
        .await
        .unwrap()
        .is_empty());
    assert!(d
        .primary_key(&table("billing", "invoices"))
        .await
        .unwrap()
        .is_empty());
    let page = d.page(&by_id(table("public", "tricky"))).await.unwrap();
    let editable = |name: &str| {
        page.columns
            .iter()
            .find(|c| c.name == name)
            .unwrap()
            .editable
    };
    for name in ["id", "j", "u", "big", "at", "m", "e", "f", "order"] {
        assert!(editable(name), "{name} devrait être modifiable");
    }
    for name in ["tags", "nums", "b", "iv"] {
        assert!(!editable(name), "{name} ne devrait pas être modifiable");
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_primary_key_composite_in_index_order() {
    let _g = BACKENDS.read().await;
    common::pg_batch(
        "DROP TABLE IF EXISTS edit_composite; \
         CREATE TABLE edit_composite (a int, b int, c int, PRIMARY KEY (c, a))",
    )
    .await;
    assert_eq!(
        driver()
            .await
            .primary_key(&table("public", "edit_composite"))
            .await
            .unwrap(),
        ["c", "a"]
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_apply_casts_text_values() {
    let _g = BACKENDS.read().await;
    common::pg_batch(
        "DROP TABLE IF EXISTS edit_cast; \
         CREATE TABLE edit_cast (id int8 PRIMARY KEY, j jsonb, u uuid, at timestamptz, \
         flag bool, m mood DEFAULT 'ok')",
    )
    .await;
    let d = driver().await;
    let t = table("public", "edit_cast");
    d.apply(
        &t,
        &[Change::Insert {
            values: vec![
                set("id", "1"),
                set("j", "{\"a\":1}"),
                set("u", "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"),
                set("at", "2026-01-02 03:04:05+00"),
                set("flag", "1"),
            ],
        }],
    )
    .await
    .unwrap();
    let page = d.page(&by_id(t)).await.unwrap();
    assert_eq!(column_of(&page, "j"), [Value::Json(json!({"a":1}))]);
    assert_eq!(column_of(&page, "flag"), [Value::Bool(true)]);
    assert_eq!(column_of(&page, "m"), [Value::Text("ok".into())]);
    assert_eq!(
        column_of(&page, "u"),
        [Value::Uuid("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11".into())]
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn update_by_big_int_key() {
    let _g = BACKENDS.read().await;
    common::pg_batch(
        "DROP TABLE IF EXISTS edit_big; \
         CREATE TABLE edit_big (id int8 PRIMARY KEY, n text); \
         INSERT INTO edit_big VALUES (9007199254740993, 'a'), (9007199254740992, 'b')",
    )
    .await;
    let d = driver().await;
    let t = table("public", "edit_big");
    d.apply(
        &t,
        &[Change::Update {
            key: key("id", Value::Int(9007199254740993)),
            set: vec![set("n", "x")],
        }],
    )
    .await
    .unwrap();
    let page = d.page(&by_id(t)).await.unwrap();
    assert_eq!(
        column_of(&page, "id"),
        [Value::Int(9007199254740992), Value::Int(9007199254740993)]
    );
    assert_eq!(
        column_of(&page, "n"),
        [Value::Text("b".into()), Value::Text("x".into())]
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn invalid_value_rolls_back_whole_batch() {
    let _g = BACKENDS.read().await;
    common::pg_batch(
        "DROP TABLE IF EXISTS edit_bad; \
         CREATE TABLE edit_bad (id int PRIMARY KEY, k int); \
         INSERT INTO edit_bad VALUES (1, 1), (2, 2)",
    )
    .await;
    let d = driver().await;
    let t = table("public", "edit_bad");
    let err = d
        .apply(
            &t,
            &[
                Change::Update {
                    key: key("id", Value::Int(1)),
                    set: vec![set("k", "5")],
                },
                Change::Update {
                    key: key("id", Value::Int(2)),
                    set: vec![set("k", "abc")],
                },
            ],
        )
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Query(_)), "{err:?}");
    let page = d.page(&by_id(t.clone())).await.unwrap();
    assert_eq!(column_of(&page, "k"), [Value::Int(1), Value::Int(2)]);
    // La connexion d'écriture reste utilisable après le rollback.
    d.apply(
        &t,
        &[Change::Update {
            key: key("id", Value::Int(1)),
            set: vec![set("k", "7")],
        }],
    )
    .await
    .unwrap();
    let page = d.page(&by_id(t)).await.unwrap();
    assert_eq!(column_of(&page, "k"), [Value::Int(7), Value::Int(2)]);
}

#[tokio::test]
#[ignore = "docker"]
async fn cancelled_apply_leaves_nothing_for_the_next_commit() {
    let _g = BACKENDS.read().await;
    // Un déclencheur ralentit la mise à jour de k = 99 : l'appel est abandonné en pleine transaction.
    common::pg_batch(
        "DROP TABLE IF EXISTS edit_cancel; \
         CREATE TABLE edit_cancel (id int PRIMARY KEY, k int); \
         INSERT INTO edit_cancel VALUES (1, 1), (2, 2); \
         CREATE OR REPLACE FUNCTION edit_cancel_slow() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN IF NEW.k = 99 THEN PERFORM pg_sleep(1); END IF; RETURN NEW; END $$; \
         CREATE TRIGGER edit_cancel_slow BEFORE UPDATE ON edit_cancel \
         FOR EACH ROW EXECUTE FUNCTION edit_cancel_slow()",
    )
    .await;
    let d = driver().await;
    let t = table("public", "edit_cancel");
    let cancelled = tokio::time::timeout(
        Duration::from_millis(300),
        d.apply(
            &t,
            &[
                Change::Insert {
                    values: vec![set("id", "3"), set("k", "3")],
                },
                Change::Update {
                    key: key("id", Value::Int(1)),
                    set: vec![set("k", "99")],
                },
            ],
        ),
    )
    .await;
    assert!(cancelled.is_err(), "l'appel doit être abandonné");
    // Le lot suivant ne doit valider que ses propres changements.
    d.apply(
        &t,
        &[Change::Update {
            key: key("id", Value::Int(2)),
            set: vec![set("k", "5")],
        }],
    )
    .await
    .unwrap();
    let page = d.page(&by_id(t)).await.unwrap();
    assert_eq!(column_of(&page, "id"), [Value::Int(1), Value::Int(2)]);
    assert_eq!(column_of(&page, "k"), [Value::Int(1), Value::Int(5)]);
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_apply_rolls_back_when_row_is_gone() {
    let _g = BACKENDS.read().await;
    common::pg_batch(
        "DROP TABLE IF EXISTS edit_gone; \
         CREATE TABLE edit_gone (id int PRIMARY KEY, n text); \
         INSERT INTO edit_gone VALUES (1, 'a')",
    )
    .await;
    let d = driver().await;
    let t = table("public", "edit_gone");
    let err = d
        .apply(
            &t,
            &[
                Change::Update {
                    key: key("id", Value::Int(1)),
                    set: vec![set("n", "z")],
                },
                Change::Delete {
                    key: key("id", Value::Int(99)),
                },
            ],
        )
        .await
        .unwrap_err();
    match err {
        CoreError::Query(m) => assert!(m.contains("n'existe plus"), "{m}"),
        e => panic!("erreur inattendue : {e:?}"),
    }
    let page = d.page(&by_id(t)).await.unwrap();
    assert_eq!(column_of(&page, "n"), [Value::Text("a".into())]);
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_column_kinds_and_enum_values() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let page = d.page(&by_id(table("public", "tricky"))).await.unwrap();
    let col = |n: &str| page.columns.iter().find(|c| c.name == n).unwrap();
    use ColumnKind::*;
    for (name, kind) in [
        ("id", Number),
        ("j", Json),
        ("u", Uuid),
        ("tags", Array),
        ("nums", Array),
        ("big", Number),
        ("at", Datetime),
        ("b", Binary),
        ("m", Enum),
        ("iv", Other),
        ("e", Text),
        ("f", Number),
        ("order", Text),
    ] {
        assert_eq!(col(name).kind, kind, "{name}");
    }
    assert_eq!(col("m").enum_values, ["ok", "ko"]);
    assert!(col("e").enum_values.is_empty());

    common::pg_batch(
        "DROP TABLE IF EXISTS edit_kinds; DROP DOMAIN IF EXISTS d_mood; \
         CREATE DOMAIN d_mood AS mood; \
         CREATE TABLE edit_kinds (id int PRIMARY KEY, d date, ok bool, t time, dm d_mood); \
         INSERT INTO edit_kinds VALUES (1, '2026-01-01', true, '10:00', 'ko'), \
           (2, '2026-02-01', false, '11:00', 'ok'), (3, '2026-03-01', NULL, NULL, NULL)",
    )
    .await;
    let t = table("public", "edit_kinds");
    let page = d.page(&by_id(t.clone())).await.unwrap();
    let kinds: Vec<_> = page.columns.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [Number, Date, Bool, Time, Enum]);
    assert_eq!(page.columns[4].enum_values, ["ok", "ko"]);

    let between = Filter {
        to: "2026-02-15".into(),
        ..filter("d", FilterOp::Between, "2026-01-01")
    };
    let mut q = by_id(t.clone());
    q.filters = vec![between.clone()];
    assert_eq!(
        column_of(&d.page(&q).await.unwrap(), "id"),
        [Value::Int(1), Value::Int(2)]
    );
    assert_eq!(d.count(&t, &[between]).await.unwrap().rows, 2);
    let at = Filter {
        to: "2026-01-02 03:04:05".into(),
        ..filter("at", FilterOp::Between, "2026-01-02 03:04:05")
    };
    assert_eq!(filtered_ids(&d, vec![at]).await, [Value::Int(1)]);
    q.filters = vec![filter("ok", FilterOp::Eq, "0")];
    assert_eq!(column_of(&d.page(&q).await.unwrap(), "id"), [Value::Int(2)]);
}

fn ch(id: &str) -> QueryChannel {
    QueryChannel {
        id: id.into(),
        database: None,
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_run_returns_typed_rows() {
    let _g = BACKENDS.read().await;
    let r = driver()
        .await
        .run(
            &ch("q"),
            "SELECT 1::int8 AS a, 'x'::text AS b, NULL::int AS c, '{\"k\":1}'::jsonb AS d",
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
            Value::Json(json!({"k":1}))
        ]
    );
    assert_eq!(r.columns[0].type_name, "int8");
    assert_eq!(r.columns[3].kind, ColumnKind::Json);
    assert!(r.columns.iter().all(|c| !c.editable));
    assert_eq!((r.total_rows, r.affected), (1, None));
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_result_is_capped_and_counted() {
    let _g = BACKENDS.read().await;
    let r = driver()
        .await
        .run(&ch("q"), "SELECT g FROM generate_series(1, 300000) g", 1000)
        .await
        .unwrap();
    assert_eq!((r.rows.len(), r.total_rows), (1000, 300_000));
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_bytea_in_result() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let r = d
        .run(&ch("q"), "SELECT '\\x0102ff'::bytea", 1000)
        .await
        .unwrap();
    assert_eq!(
        r.rows[0][0],
        Value::Bytes {
            len: 3,
            preview_hex: "0102ff".into()
        }
    );
    // Aperçu limité aux 32 premiers octets ; `len` compte tout.
    let r = d
        .run(&ch("q"), "SELECT decode(repeat('ab', 40), 'hex')", 1000)
        .await
        .unwrap();
    assert_eq!(
        r.rows[0][0],
        Value::Bytes {
            len: 40,
            preview_hex: "ab".repeat(32)
        }
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_statement_without_rows_reports_affected() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    d.run(&ch("q"), "DROP TABLE IF EXISTS q_aff", 1000)
        .await
        .unwrap();
    d.run(&ch("q"), "CREATE TABLE q_aff(n int)", 1000)
        .await
        .unwrap();
    let r = d
        .run(&ch("q"), "INSERT INTO q_aff VALUES (1),(2)", 1000)
        .await
        .unwrap();
    assert_eq!((r.columns.len(), r.affected), (0, Some(2)));
}

async fn count_on(d: &PostgresDriver, channel: &str, sql: &str) -> Value {
    d.run(&ch(channel), sql, 1000).await.unwrap().rows[0][0].clone()
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_channel_keeps_transaction_state() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    common::pg_batch("DROP TABLE IF EXISTS q_tx; CREATE TABLE q_tx(id int PRIMARY KEY)").await;
    d.run(&ch("q"), "BEGIN", 1000).await.unwrap();
    d.run(&ch("q"), "INSERT INTO q_tx VALUES (1)", 1000)
        .await
        .unwrap();
    let page = d.page(&by_id(table("public", "q_tx"))).await.unwrap();
    assert!(
        page.rows.is_empty(),
        "la navigation ne voit pas la transaction"
    );
    let count = "SELECT count(*) FROM q_tx";
    assert_eq!(count_on(&d, "q", count).await, Value::Int(1));
    assert_eq!(count_on(&d, "autre", count).await, Value::Int(0));
    d.run(&ch("q"), "ROLLBACK", 1000).await.unwrap();
    assert_eq!(count_on(&d, "autre", count).await, Value::Int(0));
    assert_eq!(count_on(&d, "q", count).await, Value::Int(0));
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_cancel_interrupts_and_channel_survives() {
    let _g = BACKENDS.read().await;
    common::pg_cancel_scenario(std::sync::Arc::new(driver().await)).await;
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_cancel_over_ssl_interrupts_and_channel_survives() {
    let _g = BACKENDS.read().await;
    let (mut cfg, pw) = common::pg_config();
    cfg.ssl = SslMode::NoVerify;
    let d = PostgresDriver::connect(&cfg, pw, None).await.unwrap();
    common::pg_cancel_scenario(std::sync::Arc::new(d)).await;
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_cancel_without_running_statement_is_noop() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    d.cancel("absent").await.unwrap();
    d.run(&ch("q"), "SELECT 1", 1000).await.unwrap();
    d.cancel("q").await.unwrap();
    let r = d.run(&ch("q"), "SELECT 2", 1000).await.unwrap();
    assert_eq!(r.rows[0][0], Value::Int(2));
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_close_channel_interrupts_running_statement() {
    let _g = BACKENDS.read().await;
    let d = std::sync::Arc::new(driver().await);
    let running = tokio::spawn({
        let d = std::sync::Arc::clone(&d);
        async move { d.run(&ch("q"), "SELECT pg_sleep(30)", 1000).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    d.close_channel("q").await;
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("run doit s'arrêter après close_channel")
        .unwrap();
    assert!(matches!(outcome, Err(CoreError::Cancelled)), "{outcome:?}");
    // Un canal fermé est rouvert au prochain run.
    let r = d.run(&ch("q"), "SELECT 1", 1000).await.unwrap();
    assert_eq!(r.rows[0][0], Value::Int(1));
    d.close_channel("absent").await;
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_channel_uses_its_database() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let mut c = ch("q");
    c.database = Some("postgres".into());
    let r = d.run(&c, "SELECT current_database()", 1000).await.unwrap();
    assert_eq!(r.rows[0][0], Value::Text("postgres".into()));
    // Même canal, autre base : la connexion est rouverte.
    let r = d
        .run(&ch("q"), "SELECT current_database()", 1000)
        .await
        .unwrap();
    assert_eq!(r.rows[0][0], Value::Text("meridian".into()));
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_unpreparable_statement_still_runs() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let r = d.run(&ch("q"), "SHOW server_version", 1000).await.unwrap();
    assert_eq!(r.rows.len(), 1);
    assert_eq!(r.columns[0].name, "server_version");
    d.run(&ch("q"), "VACUUM", 1000).await.unwrap();
    // Plusieurs commandes : `prepare` échoue, le dernier jeu de lignes est gardé.
    let r = d
        .run(&ch("q"), "SELECT 1 AS a; SELECT 'x' AS b", 1000)
        .await
        .unwrap();
    assert_eq!(r.columns.len(), 1);
    assert_eq!(r.columns[0].name, "b");
    assert_eq!(
        r.rows,
        [[Value::Unknown {
            type_name: "unknown".into(),
            text: "x".into()
        }]]
    );
    match d.run(&ch("q"), "SELEC 1", 1000).await {
        Err(CoreError::Query(m)) => assert!(m.contains("syntax"), "{m}"),
        other => panic!("attendu Query, obtenu {other:?}"),
    }
}

const S6_SETUP: &str = "DROP TABLE IF EXISTS s6_child, s6_parent CASCADE; \
CREATE TABLE s6_parent (id serial PRIMARY KEY, code text UNIQUE); \
CREATE TABLE s6_child (a int, b int, total int GENERATED ALWAYS AS (a + b) STORED, pid int, \
  CONSTRAINT s6_child_pk PRIMARY KEY (a, b), CONSTRAINT s6_pos CHECK (a >= 0), \
  CONSTRAINT s6_fk FOREIGN KEY (pid) REFERENCES s6_parent(id) ON DELETE SET NULL); \
CREATE UNIQUE INDEX s6_child_pid_partial ON s6_child(pid) WHERE pid IS NOT NULL;";

#[tokio::test]
#[ignore = "docker"]
async fn pg_structure_columns_types_and_defaults() {
    let _g = BACKENDS.read().await;
    let _s = S6.lock().await;
    common::pg_batch(S6_SETUP).await;
    let d = driver().await;
    let st = d.structure(&table("public", "tricky")).await.unwrap();
    let ty = |n: &str| {
        st.columns
            .iter()
            .find(|c| c.name == n)
            .unwrap()
            .type_name
            .clone()
    };
    assert_eq!(ty("big"), "numeric(40,10)");
    assert_eq!(ty("tags"), "text[]");
    assert_eq!(ty("m"), "mood");
    assert_eq!(ty("e"), "email");
    let id = &st.columns[0];
    assert!(id.primary_key && !id.nullable);

    let parent = d.structure(&table("public", "s6_parent")).await.unwrap();
    assert!(parent.columns[0]
        .default
        .as_deref()
        .unwrap()
        .contains("nextval("));
    let child = d.structure(&table("public", "s6_child")).await.unwrap();
    let total = child.columns.iter().find(|c| c.name == "total").unwrap();
    assert!(total.generated.as_deref().unwrap().contains("a + b"));
    assert!(total.default.is_none());
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_structure_indexes_partial_unique() {
    let _g = BACKENDS.read().await;
    let _s = S6.lock().await;
    common::pg_batch(S6_SETUP).await;
    let st = driver()
        .await
        .structure(&table("public", "s6_child"))
        .await
        .unwrap();
    let partial = st
        .indexes
        .iter()
        .find(|i| i.name == "s6_child_pid_partial")
        .unwrap();
    assert!(partial.unique && !partial.primary);
    assert_eq!(partial.columns, ["pid"]);
    assert!(partial
        .predicate
        .as_deref()
        .unwrap()
        .contains("pid IS NOT NULL"));
    let pk = st.indexes.iter().find(|i| i.name == "s6_child_pk").unwrap();
    assert!(pk.primary && pk.unique);
    assert_eq!(pk.columns, ["a", "b"]);
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_structure_foreign_key_composite_and_actions() {
    let _g = BACKENDS.read().await;
    let _s = S6.lock().await;
    common::pg_batch(S6_SETUP).await;
    let st = driver()
        .await
        .structure(&table("public", "s6_child"))
        .await
        .unwrap();
    assert_eq!(st.foreign_keys.len(), 1);
    let fk = &st.foreign_keys[0];
    assert_eq!(fk.name, "s6_fk");
    assert_eq!(fk.columns, ["pid"]);
    assert_eq!(fk.ref_table.schema.as_deref(), Some("public"));
    assert_eq!(fk.ref_table.name, "s6_parent");
    assert_eq!(fk.ref_columns, ["id"]);
    assert_eq!(fk.on_delete, "SET NULL");
    assert_eq!(fk.on_update, "NO ACTION");
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_structure_constraints() {
    let _g = BACKENDS.read().await;
    let _s = S6.lock().await;
    common::pg_batch(S6_SETUP).await;
    let st = driver()
        .await
        .structure(&table("public", "s6_child"))
        .await
        .unwrap();
    let pos = st.constraints.iter().find(|c| c.name == "s6_pos").unwrap();
    assert_eq!(pos.kind, ConstraintKind::Check);
    assert_eq!(pos.definition, "CHECK ((a >= 0))");
    let pk = st
        .constraints
        .iter()
        .find(|c| c.name == "s6_child_pk")
        .unwrap();
    assert_eq!(pk.kind, ConstraintKind::PrimaryKey);
    assert!(st.constraints.iter().all(|c| c.name != "s6_fk"));
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_structure_ddl_recreates_table() {
    let _g = BACKENDS.read().await;
    let _s = S6.lock().await;
    common::pg_batch(S6_SETUP).await;
    let st = driver()
        .await
        .structure(&table("public", "s6_child"))
        .await
        .unwrap();
    assert!(st.ddl.starts_with("CREATE TABLE \"public\".\"s6_child\""));
    // Le DDL contient la clé étrangère (la table parente n'existe pas dans la copie) :
    // on retire sa ligne, et on déplace les noms qualifiés vers le schéma de copie.
    let ddl: String = st
        .ddl
        .lines()
        .filter(|l| !l.contains("FOREIGN KEY"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("\"public\".", "\"s6_copy\".")
        .replace("public.", "s6_copy.");
    // La virgule finale de la ligne précédant la clé étrangère est à retirer.
    let ddl = ddl.replace(",\n)", "\n)");
    common::pg_batch(&format!(
        "DROP SCHEMA IF EXISTS s6_copy CASCADE; CREATE SCHEMA s6_copy; {ddl}"
    ))
    .await;
    common::pg_batch("DROP SCHEMA s6_copy CASCADE").await;
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_structure_view_matview_partitioned() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let v = d.structure(&table("public", "v_tricky")).await.unwrap();
    assert!(v.ddl.starts_with("CREATE VIEW"), "{}", v.ddl);
    assert_eq!(v.columns[0].name, "id");
    let mv = d.structure(&table("public", "mv")).await.unwrap();
    assert!(mv.ddl.starts_with("CREATE MATERIALIZED VIEW"), "{}", mv.ddl);
    let p = d.structure(&table("public", "parted")).await.unwrap();
    assert!(p.ddl.contains("PARTITION BY RANGE (id)"), "{}", p.ddl);
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_structure_other_schema() {
    let _g = BACKENDS.read().await;
    let st = driver()
        .await
        .structure(&table("billing", "invoices"))
        .await
        .unwrap();
    assert_eq!(st.columns.len(), 1);
    assert_eq!(st.columns[0].name, "id");
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_structure_unknown_table_is_not_found() {
    let _g = BACKENDS.read().await;
    let err = driver()
        .await
        .structure(&table("public", "s6_nope"))
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::NotFound(_)), "{err:?}");
}

fn fns(objs: &[meridian_core::model::SchemaObjects]) -> Vec<(String, Option<String>)> {
    let public = objs
        .iter()
        .find(|s| s.schema.as_deref() == Some("public"))
        .unwrap();
    let mut v: Vec<_> = public
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Function && !o.name.starts_with("edit_"))
        .map(|o| (o.name.clone(), o.detail.clone()))
        .collect();
    v.sort();
    v
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_objects_list_functions_with_overloads() {
    let _g = BACKENDS.read().await;
    let objs = driver().await.objects("meridian").await.unwrap();
    assert_eq!(
        fns(&objs),
        [
            ("add_one".to_string(), Some("i integer".to_string())),
            ("add_one".to_string(), Some("t text".to_string())),
            ("touch".to_string(), Some(String::new())),
        ]
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_function_ddl_picks_the_overload() {
    let _g = BACKENDS.read().await;
    let ddl = driver()
        .await
        .function_ddl(&table("public", "add_one"), Some("t text"))
        .await
        .unwrap();
    assert!(
        ddl.contains("CREATE OR REPLACE FUNCTION public.add_one(t text)"),
        "{ddl}"
    );
    assert!(ddl.contains("RETURNS text"), "{ddl}");
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_function_ddl_procedure() {
    let _g = BACKENDS.read().await;
    let ddl = driver()
        .await
        .function_ddl(&table("public", "touch"), Some(""))
        .await
        .unwrap();
    assert!(
        ddl.contains("CREATE OR REPLACE PROCEDURE public.touch()"),
        "{ddl}"
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_function_ddl_unknown_is_error() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    for detail in ["x date", "((("] {
        let err = d
            .function_ddl(&table("public", "add_one"), Some(detail))
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::NotFound(_)), "{detail}: {err:?}");
    }
}

fn export_channel(id: &str) -> QueryChannel {
    QueryChannel {
        id: id.into(),
        database: None,
    }
}

fn export_table(t: TableRef, sort: Vec<Sort>, filters: Vec<Filter>) -> ExportSource {
    ExportSource::Table {
        table: t,
        sort,
        filters,
    }
}

fn export_query(sql: &str) -> ExportSource {
    ExportSource::Query {
        database: None,
        sql: sql.into(),
    }
}

fn sort_by(column: &str, descending: bool) -> Vec<Sort> {
    vec![Sort {
        column: column.into(),
        descending,
    }]
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_export_big_table_streams() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let src = export_table(table("public", "big"), vec![], vec![]);
    // Délai large : un build de debug convertit 1,2 M lignes bien plus lentement.
    let (rows, max_batch, sent) = tokio::time::timeout(
        Duration::from_secs(600),
        common::count_export(&d, &export_channel("e-big"), &src),
    )
    .await
    .expect("export trop lent");
    assert_eq!(rows, 1_200_000);
    assert_eq!(sent, 1_200_000);
    assert_eq!(max_batch, 500);
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_export_values_match_page() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let page = d.page(&by_id(table("public", "tricky"))).await.unwrap();
    let src = export_table(table("public", "tricky"), sort_by("id", false), vec![]);
    let (columns, rows, _) = common::collect(&d, &export_channel("e-values"), &src).await;
    assert_eq!(columns, page.columns);
    assert_eq!(rows.len(), page.rows.len());
    for (i, (got, want)) in rows[0].iter().zip(&page.rows[0]).enumerate() {
        if !matches!(want, Value::Bytes { .. }) {
            assert_eq!(got, want, "colonne {}", columns[i].name);
        }
    }
    let cell = |name: &str| &rows[0][columns.iter().position(|c| c.name == name).unwrap()];
    assert_eq!(cell("f"), &Value::Decimal("NaN".into()));
    assert!(matches!(cell("iv"), Value::Unknown { type_name, .. } if type_name == "interval"));
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_export_bytea_complete() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let src = export_table(
        table("public", "tricky"),
        vec![],
        vec![filter("id", FilterOp::Eq, "2")],
    );
    let (columns, rows, _) = common::collect(&d, &export_channel("e-bytea"), &src).await;
    let b = columns.iter().position(|c| c.name == "b").unwrap();
    match &rows[0][b] {
        Value::Bytes { len, preview_hex } => {
            assert_eq!(*len, 5_000_000);
            assert_eq!(preview_hex.len(), 10_000_000);
            assert!(preview_hex.starts_with("abab"));
        }
        v => panic!("attendu Bytes, obtenu {v:?}"),
    }
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_export_query_source_full_bytea() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let ch = export_channel("e-query");
    let (columns, rows, _) =
        common::collect(&d, &ch, &export_query("SELECT b FROM tricky WHERE id = 1")).await;
    assert_eq!(columns[0].name, "b");
    assert_eq!(
        rows,
        [vec![Value::Bytes {
            len: 2,
            preview_hex: "00ff".into()
        }]]
    );
    // Au-delà des 32 octets de l'aperçu des résultats SQL : valeur entière.
    let (_, rows, _) =
        common::collect(&d, &ch, &export_query("SELECT b FROM tricky WHERE id = 2")).await;
    assert!(
        matches!(&rows[0][0], Value::Bytes { len: 5_000_000, preview_hex } if preview_hex.len() == 10_000_000)
    );
    let err = d
        .export(
            &ch,
            &export_query("SET search_path = public"),
            tokio::sync::mpsc::channel(8).0,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&err, CoreError::Query(m) if m.contains("rien à exporter")),
        "{err:?}"
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_export_query_refuses_writes() {
    // L'export relance l'instruction : un DELETE … RETURNING effacerait une seconde fois.
    let _g = BACKENDS.read().await;
    let _s = S6.lock().await;
    common::pg_batch(
        "DROP TABLE IF EXISTS s6_ro; CREATE TABLE s6_ro (id int); \
         INSERT INTO s6_ro SELECT generate_series(1, 10)",
    )
    .await;
    let d = driver().await;
    let ch = export_channel("e-ro");
    for sql in [
        "DELETE FROM s6_ro WHERE id <= 5 RETURNING id",
        "WITH gone AS (DELETE FROM s6_ro RETURNING id) SELECT * FROM gone",
        "INSERT INTO s6_ro VALUES (99) RETURNING id",
    ] {
        // Récepteur gardé : `Columns` part avant l'exécution.
        let (tx, _rx) = tokio::sync::mpsc::channel(8);
        let err = d.export(&ch, &export_query(sql), tx).await.unwrap_err();
        assert!(
            matches!(&err, CoreError::Query(m) if m.contains("seules les lectures")),
            "{sql} : {err:?}"
        );
    }
    // Rien n'a changé, et le canal sert encore (transaction refermée).
    let (_, rows, _) = common::collect(
        &d,
        &ch,
        &export_query("SELECT count(*)::int, max(id) FROM s6_ro"),
    )
    .await;
    assert_eq!(rows, [vec![Value::Int(10), Value::Int(10)]]);
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_export_dates_edge_values() {
    let _g = BACKENDS.read().await;
    let _s = S6.lock().await;
    common::pg_batch(
        "DROP TABLE IF EXISTS s6_dates; \
         CREATE TABLE s6_dates (d date, ts timestamp, tz timestamptz, t time); \
         INSERT INTO s6_dates VALUES ('infinity', 'infinity', '-infinity', '24:00:00'), \
           ('0001-01-01 BC', '0001-01-01 00:00:00 BC', NULL, '00:00:00')",
    )
    .await;
    let d = driver().await;
    let mut q = by_id(table("public", "s6_dates"));
    q.sort = sort_by("t", false);
    let page = d.page(&q).await.unwrap();
    let src = export_table(table("public", "s6_dates"), sort_by("t", false), vec![]);
    let (columns, rows, _) = common::collect(&d, &export_channel("e-dates"), &src).await;
    assert_eq!(columns, page.columns);
    assert_eq!(rows, page.rows);
    assert_eq!(rows.len(), 2);
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_export_filters_and_sort() {
    let _g = BACKENDS.read().await;
    let d = driver().await;
    let src = export_table(
        table("public", "tricky"),
        vec![],
        vec![filter("id", FilterOp::Eq, "1")],
    );
    let (_, rows, _) = common::collect(&d, &export_channel("e-filter"), &src).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0], Value::Int(1));
    let src = export_table(
        table("public", "big"),
        sort_by("id", true),
        vec![filter("id", FilterOp::Le, "3")],
    );
    let (_, rows, _) = common::collect(&d, &export_channel("e-sort"), &src).await;
    assert_eq!(
        rows,
        [
            vec![Value::Int(3)],
            vec![Value::Int(2)],
            vec![Value::Int(1)]
        ]
    );
}

#[tokio::test]
#[ignore = "docker"]
async fn pg_export_cancel() {
    let _g = BACKENDS.read().await;
    let d = std::sync::Arc::new(driver().await);
    let big = || export_table(table("public", "big"), vec![], vec![]);
    let one = export_query("SELECT 1");
    for drop_receiver in [false, true] {
        let (outcome, received, elapsed) = common::stop_export_after_first_batch(
            std::sync::Arc::clone(&d),
            "e-cancel",
            None,
            big(),
            drop_receiver,
        )
        .await;
        assert!(matches!(outcome, Err(CoreError::Cancelled)), "{outcome:?}");
        assert!(received < 1_200_000, "{received}");
        assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");
        // Le même canal sert encore, un nouveau aussi.
        let (_, rows, _) = common::collect(&*d, &export_channel("e-cancel"), &one).await;
        assert_eq!(rows, [vec![Value::Int(1)]], "{drop_receiver}");
        let (_, rows, _) = common::collect(&*d, &export_channel("e-cancel-next"), &one).await;
        assert_eq!(rows, [vec![Value::Int(1)]], "{drop_receiver}");
    }
}
