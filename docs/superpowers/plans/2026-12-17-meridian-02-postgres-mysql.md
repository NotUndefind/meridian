# Meridian — Étape 2 : PostgreSQL, MySQL/MariaDB, Trousseau, URL

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ouvrir, parcourir et paginer des bases PostgreSQL, MySQL et MariaDB comme on le fait déjà pour SQLite, avec mots de passe dans le Trousseau, import/copie d'URL, test de connexion et édition des connexions existantes.

**Architecture:** Deux nouveaux drivers natifs derrière le `trait Driver` existant (`tokio-postgres`, `mysql_async`). Pour PG et MySQL, la page est lue en deux temps : une préparation donne les colonnes et leurs types, puis un SELECT « projeté » ramène chaque colonne sous une forme sûre (texte en PG, aperçu tronqué pour les binaires). Les secrets passent par un `trait SecretStore` (Trousseau en prod, mémoire en test). Les tests d'intégration tournent contre `docker compose` et sont `#[ignore]` par défaut.

**Tech Stack:** existant + `tokio-postgres` 0.7, `postgres-native-tls` 0.5, `native-tls` 0.2, `mysql_async` (dernière version, TLS `native-tls`), `keyring` 3 (feature `apple-native`), `url` 2, `percent-encoding` 2. Docker : `postgres:16`, `mysql:8.4`, `mariadb:11`.

**Spec:** `docs/superpowers/specs/2026-12-17-meridian-design.md`

## État de départ (fin de l'étape 1)

- `Driver` : `dialect`, `databases`, `objects`, `page`, `count(&TableRef) -> Result<u64>` (`crates/core/src/driver/mod.rs`).
- `connect(cfg, password)` renvoie `Unsupported` pour PG/MySQL (`driver/connect.rs`).
- `AppState::load(dir)` ; `connect` passe `None` comme mot de passe (`apps/desktop/src-tauri/src/state.rs`).
- UI : la feuille de connexion n'active que SQLite ; l'accueil ne permet ni de modifier ni de supprimer une connexion ; le workspace prend la première base de `listDatabases` et la sidebar ignore les schémas.

## Global Constraints

- Libellés de l'interface en français.
- Aucun mot de passe sur disque : Trousseau macOS, service `com.julesbourin.meridian`, compte `"<connection_id>/db"` (l'étape 3 ajoutera `"<connection_id>/ssh"`).
- Un type de colonne inconnu ne fait **jamais** échouer une requête : il devient `Value::Unknown { type_name, text }`.
- Les grands entiers et décimaux restent en chaîne (`Value::Int` déjà sérialisé en chaîne ; `Decimal(String)`).
- Une table n'est jamais chargée entièrement : pages de 300 lignes, plafond 1000 côté commande (déjà en place).
- Ports par défaut : PostgreSQL `5432`, MySQL/MariaDB `3306`. Base PG par défaut si non renseignée : `postgres`.
- Délai de connexion : **10 s**, puis `CoreError::Connection` avec l'hôte et le port dans le message.
- TLS : `ssl = true` → TLS obligatoire **avec** vérification du certificat (magasin système macOS) ; `ssl = false` → pas de TLS.
- Tests Docker : `#[ignore = "docker"]`, URL lues dans `MERIDIAN_TEST_PG`, `MERIDIAN_TEST_MYSQL`, `MERIDIAN_TEST_MARIADB` avec pour défauts les ports du compose (`55432`, `53306`, `53307`, user/mot de passe/base `meridian`).
- Commits sans ligne `Co-Authored-By`, sans mention d'IA (règle de l'utilisateur).

## Rulings (choix faits par ce plan)

- **Fonctions** non listées dans la sidebar à cette étape : leur clic (DDL) arrive à l'étape 6.
- **MySQL `TINYINT(1)`** → `Int` (MySQL n'a pas de vrai booléen). **MariaDB `JSON`** (alias de `LONGTEXT`) → `Text`.
- **Comptage** : PG renvoie une estimation (`pg_class.reltuples`) si elle dépasse 1 000 000 lignes, sinon `COUNT(*)` exact. MySQL et SQLite : toujours exact.
- **« Copier l'URL »** sans mot de passe, et une entrée séparée « Copier l'URL avec le mot de passe ».
- **Flottants non finis** (PG `NaN`, `Infinity`) → `Decimal("NaN")` etc. : `serde_json` transformerait `f64::NAN` en `null`.

## Review Focus

1. **Hôte injoignable ou serveur muet** → erreur lisible en 10 s, jamais de gel. Test : Task 6 `connect_times_out_on_silent_server`.
2. **Connexion coupée en cours de session** (redémarrage du serveur, `pg_terminate_backend`) → la requête suivante se reconnecte. Test : Task 4 `page_reconnects_after_backend_terminated`.
3. **Caractères spéciaux dans user/mot de passe/base** (`@ : / % #`, espaces, emoji) → URL aller-retour exact et secret identique. Test : Task 1 `roundtrip_special_characters`, Task 2 `memory_store_keeps_unicode`.
4. **Cellule binaire énorme** (`bytea`/`BLOB` de plusieurs Mo) → seuls la longueur et 32 octets transitent. Test : Task 4 `huge_bytea_only_previewed`, Task 5 `huge_blob_only_previewed`.
5. **Mauvais mot de passe / base inexistante** → `CoreError::Connection` avec le message du serveur, pas de panique. Test : Task 4 `wrong_password_is_connection_error`, Task 5 `wrong_password_is_connection_error`.

---

### Task 1: URL de connexion

**Files:**
- Create: `crates/core/src/url.rs`
- Modify: `crates/core/src/lib.rs`, `crates/core/src/error.rs`, `Cargo.toml`, `crates/core/Cargo.toml`
- Test: module `tests` de `url.rs` et de `error.rs`

**Interfaces:**
- Consumes: `ConnectionConfig`, `Engine` (`store.rs`).
- Produces:
  ```rust
  // error.rs : nouvelle variante
  CoreError::Invalid(String)            // code() == "invalid"
  // url.rs
  pub struct ParsedUrl { pub connection: ConnectionConfig, pub password: Option<String> } // Serialize
  pub fn parse_connection_url(s: &str) -> Result<ParsedUrl>;
  pub fn connection_url(cfg: &ConnectionConfig, password: Option<&str>) -> Result<String>;
  ```

Règles :
- Schémas : `postgres`/`postgresql` → Postgres ; `mysql`/`mariadb` → MySql ; `sqlite` → Sqlite. Autre → `Unsupported("Type d'URL non pris en charge : <schéma>")`. Chaîne illisible → `Invalid`.
- `user`, `password`, base (chemin sans `/` initial, vide → `None`) décodés (percent-decoding). Hôte IPv6 `[::1]` → `"::1"`. Port absent → `None`.
- SSL vrai si `sslmode` ∈ {`require`, `verify-ca`, `verify-full`} ou `ssl-mode`/`sslmode` ∈ {`REQUIRED`, `VERIFY_CA`, `VERIFY_IDENTITY`} (casse ignorée) ou `ssl` ∈ {`true`, `1`}. Autres paramètres ignorés.
- SQLite : `sqlite:///chemin/absolu.db` → `file` ; chemin relatif → `Invalid("Le chemin SQLite doit être absolu")`.
- `connection.id` vide ; `name` = base, sinon hôte (réseau) ; nom du fichier (SQLite).
- `connection_url` : inverse ; encode user/mot de passe/base (tout sauf `A-Za-z0-9-._~`) ; IPv6 entre crochets ; port omis si `None` ; `ssl` → `?sslmode=require` (PG) ou `?ssl-mode=REQUIRED` (MySQL). SQLite sans fichier ou réseau sans hôte → `Invalid`.

- [ ] **Step 1: Écrire les tests qui échouent**

```rust
#[test] fn parses_postgres_url() {
    let p = parse_connection_url("postgresql://bob:s3cret@db.example.com:6543/shop?sslmode=require").unwrap();
    assert_eq!(p.connection.engine, Engine::Postgres);
    assert_eq!(p.connection.host.as_deref(), Some("db.example.com"));
    assert_eq!(p.connection.port, Some(6543));
    assert_eq!(p.connection.user.as_deref(), Some("bob"));
    assert_eq!(p.connection.database.as_deref(), Some("shop"));
    assert!(p.connection.ssl);
    assert_eq!(p.password.as_deref(), Some("s3cret"));
    assert_eq!(p.connection.name, "shop");
}
#[test] fn parses_mysql_without_port_or_db() {
    let p = parse_connection_url("mariadb://root@127.0.0.1").unwrap();
    assert_eq!(p.connection.engine, Engine::MySql);
    assert_eq!((p.connection.port, p.connection.database.clone(), p.password.clone()), (None, None, None));
    assert_eq!(p.connection.name, "127.0.0.1");
}
#[test] fn parses_ipv6_host() {
    assert_eq!(parse_connection_url("postgres://u@[::1]:5432/d").unwrap().connection.host.as_deref(), Some("::1"));
}
#[test] fn parses_sqlite_absolute_path_with_spaces() {
    let p = parse_connection_url("sqlite:///Users/me/Mes%20bases/app.db").unwrap();
    assert_eq!(p.connection.file, Some(PathBuf::from("/Users/me/Mes bases/app.db")));
    assert_eq!(p.connection.name, "app.db");
}
#[test] fn rejects_unknown_scheme_and_relative_sqlite() {
    assert!(matches!(parse_connection_url("http://x"), Err(CoreError::Unsupported(_))));
    assert!(matches!(parse_connection_url("sqlite:app.db"), Err(CoreError::Invalid(_))));
    assert!(matches!(parse_connection_url("pas une url"), Err(CoreError::Invalid(_))));
}
#[test] fn roundtrip_special_characters() {
    let mut c = parse_connection_url("postgres://h").unwrap().connection;
    c.user = Some("jé@n:x".into()); c.database = Some("ma base/1".into()); c.port = Some(5433);
    let url = connection_url(&c, Some("p@ss:w/rd%#🚀")).unwrap();
    let back = parse_connection_url(&url).unwrap();
    assert_eq!(back.connection.user, c.user);
    assert_eq!(back.connection.database, c.database);
    assert_eq!(back.password.as_deref(), Some("p@ss:w/rd%#🚀"));
}
#[test] fn url_without_password_and_ssl_param() {
    let mut c = parse_connection_url("mysql://u@h:3307/d").unwrap().connection; c.ssl = true;
    assert_eq!(connection_url(&c, None).unwrap(), "mysql://u@h:3307/d?ssl-mode=REQUIRED");
}
```
Dans `error.rs` : `assert_eq!(CoreError::Invalid("x".into()).code(), "invalid");`

- [ ] **Step 2: Vérifier l'échec** — `cargo test -p meridian-core url::` · Expected: compilation KO.
- [ ] **Step 3: Implémenter** `url.rs` avec `url::Url` pour le découpage et `percent-encoding` pour le décodage/encodage ; ajouter `url` et `percent-encoding` aux dépendances de workspace.
- [ ] **Step 4: Vérifier** — `cargo test -p meridian-core` · Expected: tout PASS.
- [ ] **Step 5: Commit** — `git add -A crates/core Cargo.toml Cargo.lock && git commit -m "feat(core): parse and build connection URLs"`

---

### Task 2: Stockage des secrets

**Files:**
- Create: `crates/core/src/secrets.rs`
- Modify: `crates/core/src/lib.rs`, `Cargo.toml`, `crates/core/Cargo.toml`
- Test: module `tests` de `secrets.rs`

**Interfaces:**
- Produces:
  ```rust
  pub const KEYCHAIN_SERVICE: &str = "com.julesbourin.meridian";
  pub fn db_password_key(connection_id: &str) -> String;          // "<id>/db"
  pub trait SecretStore: Send + Sync {
      fn get(&self, key: &str) -> Result<Option<String>>;         // absent → Ok(None)
      fn set(&self, key: &str, secret: &str) -> Result<()>;
      fn delete(&self, key: &str) -> Result<()>;                  // absent → Ok(())
  }
  pub struct MemorySecrets;   // Default ; Mutex<HashMap<String, String>>
  pub struct KeychainSecrets; // keyring::Entry::new(KEYCHAIN_SERVICE, key)
  ```
  Erreurs du Trousseau → `CoreError::Io("Trousseau : <détail>")`. `keyring::Error::NoEntry` → `Ok(None)` / `Ok(())`.

- [ ] **Step 1: Écrire les tests qui échouent**

```rust
#[test] fn key_format() { assert_eq!(db_password_key("abc"), "abc/db"); }
#[test] fn memory_store_set_get_delete() {
    let s = MemorySecrets::default();
    assert_eq!(s.get("k").unwrap(), None);
    s.set("k", "v").unwrap(); assert_eq!(s.get("k").unwrap().as_deref(), Some("v"));
    s.delete("k").unwrap(); s.delete("k").unwrap();
    assert_eq!(s.get("k").unwrap(), None);
}
#[test] fn memory_store_keeps_unicode() {
    let s = MemorySecrets::default(); s.set("k", "pâss 🚀 \"'").unwrap();
    assert_eq!(s.get("k").unwrap().as_deref(), Some("pâss 🚀 \"'"));
}
#[test] #[ignore = "keychain"] fn keychain_roundtrip() {
    // même scénario que memory_store_set_get_delete sur KeychainSecrets, clé "meridian-test/db"
}
```

- [ ] **Step 2: Vérifier l'échec** — `cargo test -p meridian-core secrets::` · Expected: compilation KO.
- [ ] **Step 3: Implémenter** ; `keyring = { version = "3", features = ["apple-native"] }` en dépendance de workspace.
- [ ] **Step 4: Vérifier** — `cargo test -p meridian-core secrets::` PASS (3) ; puis une fois à la main : `cargo test -p meridian-core secrets:: -- --ignored` (accepter l'invite du Trousseau) PASS.
- [ ] **Step 5: Commit** — `git commit -m "feat(core): add secret store with keychain backend"` (après `git add`).

---

### Task 3: Comptage éventuellement estimé

**Files:**
- Modify: `crates/core/src/model.rs`, `crates/core/src/driver/mod.rs`, `crates/core/src/driver/sqlite.rs`, `crates/core/tests/sqlite_driver.rs`, `apps/desktop/src-tauri/src/state.rs`, `apps/desktop/ui/js/grid-model.js`, `apps/desktop/ui/js/format.js`, `apps/desktop/ui/js/views/workspace.js`, `apps/desktop/ui/tests/grid-model.test.js`, `apps/desktop/ui/tests/format.test.js`

**Interfaces:**
- Produces:
  ```rust
  pub struct RowCount { pub rows: u64, pub estimated: bool }   // model.rs, mêmes dérivés que les autres types
  // Driver::count(&self, t: &TableRef) -> Result<RowCount>
  // AppState::count_rows(...) -> Result<RowCount, CommandError>
  ```
  ```js
  // createGridModel : fetchCount() → Promise<{ rows, estimated }>
  // model.total → number | null ; model.totalEstimated → boolean
  // gridStatus(model) : total estimé préfixé par « ~ » (ex. « 300 / ~1 204 000 lignes »)
  ```
  SQLite renvoie toujours `estimated: false`.

- [ ] **Step 1: Adapter les tests puis en écrire un nouveau** — `count_counts` attend `RowCount { rows: 301, estimated: false }` ; `connect_and_browse_sqlite` attend `.rows == 5` ; les faux `fetchCount` JS renvoient `{ rows: n, estimated: false }`. Nouveaux tests JS :

```js
test('un total estimé est signalé', async () => {
  const m = createGridModel({ fetchPage: fakePages(10), fetchCount: async () => ({ rows: 2_000_000, estimated: true }) });
  await m.ensureRange(0, 5); await tick();
  assert.equal(m.total, 2_000_000); assert.equal(m.totalEstimated, true);
});
test('gridStatus préfixe un total estimé', () => {
  // modèle factice : rowCount 300, total 1204000, totalEstimated true → texte contient '~1 204 000'
});
```

- [ ] **Step 2: Vérifier l'échec** — `cargo test --workspace` (compilation KO) et `cd apps/desktop && npm test` (FAIL).
- [ ] **Step 3: Implémenter** dans tous les fichiers listés (`workspace.js` passe le résultat de `api.countRows` tel quel).
- [ ] **Step 4: Vérifier** — `cargo test --workspace` PASS ; `npm test` PASS.
- [ ] **Step 5: Commit** — `git commit -am "feat: let row counts be estimated"`

---

### Task 4: Infrastructure Docker et driver PostgreSQL

**Files:**
- Create: `docker-compose.test.yml`, `crates/core/tests/fixtures/postgres.sql`, `crates/core/tests/common/mod.rs`, `crates/core/src/driver/postgres.rs`, `crates/core/tests/postgres_driver.rs`
- Modify: `crates/core/src/driver/mod.rs`, `crates/core/src/sql/dialect.rs`, `crates/core/src/sql/build.rs`, `Cargo.toml`, `crates/core/Cargo.toml`, `CONTRIBUTING.md` (section « Tests d'intégration »)
- Test: modules `tests` de `postgres.rs` et `build.rs` (sans Docker) ; `tests/postgres_driver.rs` (Docker, `#[ignore]`)

**Interfaces:**
- Consumes: `Driver`, `RowCount` (Task 3), `parse_connection_url` (Task 1, dans `tests/common`).
- Produces:
  ```rust
  // sql/dialect.rs : méthodes ajoutées au trait Dialect, avec ces implémentations
  fn text_cast(&self, expr: &str) -> String;              // PG "{e}::text" ; MySQL et SQLite : expr inchangée
  fn byte_length(&self, expr: &str) -> String;            // PG "octet_length({e})" ; MySQL "OCTET_LENGTH({e})" ; SQLite "length(CAST({e} AS BLOB))"
  fn hex_prefix(&self, expr: &str, n: u32) -> String;     // PG "encode(substring({e} from 1 for {n}), 'hex')" ; MySQL "LOWER(HEX(LEFT({e}, {n})))" ; SQLite "lower(hex(substr(CAST({e} AS BLOB), 1, {n})))"
  // sql/build.rs
  pub enum Projection { Plain, Text, BytesPreview }
  pub fn select_page_projected(d: &dyn Dialect, q: &PageQuery, columns: &[(String, Projection)]) -> Built;
  // driver/postgres.rs
  pub struct PostgresDriver;
  impl PostgresDriver { pub async fn connect(cfg: &ConnectionConfig, password: Option<String>) -> Result<PostgresDriver> }
  pub fn pg_text_to_value(ty: &tokio_postgres::types::Type, text: &str) -> Value;  // pub pour les tests unitaires
  // tests/common/mod.rs
  pub fn pg_config() -> (ConnectionConfig, Option<String>);       // + mysql_config(), mariadb_config()
  ```

`select_page_projected` : la table reçoit l'alias `"_t"` ; chaque colonne `i` devient `Plain` → `"_t"."c" AS "_m{i}"`, `Text` → `text_cast` du même, `BytesPreview` → deux colonnes `byte_length(...) AS "_m{i}_len", hex_prefix(..., 32) AS "_m{i}"` ; `ORDER BY "_t"."c"` (qualifié, donc jamais confondu avec un alias) ; `LIMIT limit+1 OFFSET offset` comme `select_page`.

Comportement PG :
- Connexion : `tokio_postgres::Config` (hôte, port 5432 par défaut, user, mot de passe, base `cfg.database` ou `postgres`, `application_name = "Meridian"`), TLS `postgres-native-tls` si `ssl`, sinon `NoTls`. La tâche de connexion est lancée avec `tokio::spawn`. Après connexion : `SET DateStyle = 'ISO, YMD'; SET extra_float_digits = 3`. Échec (auth, base absente, refus) → `Connection(<message serveur>)`.
- Un `Client` par base, créé à la demande (`Mutex<HashMap<String, Client>>`), clé = `TableRef.database` ou base initiale. Un client dont `is_closed()` est vrai est jeté et recréé avant usage.
- `databases` : `pg_database` avec `datallowconn AND NOT datistemplate`, triées.
- `objects(db)` : un `SchemaObjects` par schéma utilisateur (exclus : `pg_catalog`, `information_schema`, `pg_toast%`, `pg_temp_%`), triés par nom ; tables = `relkind` `r`/`p` hors partitions filles (`NOT relispartition`), vues = `v`/`m` ; tables puis vues, triées.
- `page` : `prepare("SELECT * FROM <table>")` donne colonnes et types ; projection `BytesPreview` pour `bytea`, `Text` pour tout le reste ; exécution ; chaque cellule texte passe par `pg_text_to_value`. `type_name` = nom du type, `"<élément>[]"` pour un tableau.
- `count` : `reltuples` de la table ; ≥ 1 000 000 → `RowCount { estimated: true }`, sinon `COUNT(*)` exact.
- Erreur SQL → `Query(<message serveur>)`.

`pg_text_to_value(ty, text)` (domaine → type de base ; NULL géré avant l'appel) :

| Type | Value |
|---|---|
| `bool` | `Bool(text == "t")` |
| `int2`, `int4`, `int8`, `oid` | `Int` |
| `float4`, `float8` | `Float` si fini, sinon `Decimal(text)` |
| `numeric` | `Decimal` |
| `json`, `jsonb` | `Json` si le texte se parse, sinon `Unknown` |
| `uuid` | `Uuid` |
| `date` / `time`, `timetz` / `timestamp`, `timestamptz` | `Date` / `Time` / `Timestamp` (texte tel quel) |
| `text`, `varchar`, `bpchar`, `name`, `citext`, enum | `Text` |
| tableau à une dimension d'un type ci-dessus | `Array` (littéral `{…}` : guillemets, `\` d'échappement, `NULL` non cité → `Null`) |
| tout le reste (interval, inet, composite, tableau imbriqué…) | `Unknown { type_name, text }` |

Une conversion qui échoue (entier illisible…) donne `Unknown`, jamais une erreur. `bytea` ne passe pas par cette fonction : la projection donne `"_m{i}_len"` et `"_m{i}"` → `Bytes { len, preview_hex }`.

- [ ] **Step 1: Écrire `docker-compose.test.yml` et les fixtures** — trois services avec healthcheck (`pg_isready`, `mysqladmin ping`, `healthcheck.sh --connect --innodb_initialized`), ports `55432:5432`, `53306:3306`, `53307:3306`, user/mot de passe/base `meridian` ; `postgres.sql` monté dans `/docker-entrypoint-initdb.d`. Fixture PG :

```sql
CREATE TYPE mood AS ENUM ('ok', 'ko');
CREATE DOMAIN email AS text;
CREATE TABLE tricky (id int PRIMARY KEY, j jsonb, u uuid, tags text[], nums int[], big numeric(40,10),
  at timestamptz, b bytea, m mood, iv interval, e email, f float8, "order" text);
INSERT INTO tricky VALUES
 (1, '{"a":1,"é":"🚀"}', 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '{"x,y",NULL,"q\"uote"}', '{1,2}',
  123456789012345678901234567890.1234567890, '2026-01-02 03:04:05+00', '\x00ff', 'ok', '1 day', 'a@b.fr', 'NaN', 'r');
INSERT INTO tricky (id, b) VALUES (2, decode(repeat('ab', 5000000), 'hex'));
CREATE SCHEMA billing; CREATE TABLE billing.invoices (id int);
CREATE VIEW v_tricky AS SELECT id FROM tricky; CREATE MATERIALIZED VIEW mv AS SELECT 1 AS x;
CREATE TABLE parted (id int) PARTITION BY RANGE (id); CREATE TABLE parted_1 PARTITION OF parted FOR VALUES FROM (0) TO (10);
CREATE TABLE big AS SELECT g AS id FROM generate_series(1, 1200000) g; ANALYZE big;
CREATE DATABASE meridian_other;
```

- [ ] **Step 2: Écrire les tests qui échouent**

Sans Docker (`build.rs`, `postgres.rs`) :
```rust
#[test] fn projected_select_qualifies_order_by() {
    let q = PageQuery { table: TableRef { database: None, schema: Some("public".into()), name: "t".into() },
        sort: vec![Sort { column: "id".into(), descending: true }], offset: 0, limit: 300 };
    let b = select_page_projected(&Postgres, &q, &[("id".into(), Projection::Text), ("b".into(), Projection::BytesPreview)]);
    assert_eq!(b.sql, concat!(r#"SELECT "_t"."id"::text AS "_m0", octet_length("_t"."b") AS "_m1_len", "#,
        r#"encode(substring("_t"."b" from 1 for 32), 'hex') AS "_m1" FROM "public"."t" AS "_t" "#,
        r#"ORDER BY "_t"."id" DESC LIMIT 301 OFFSET 0"#));
}
#[test] fn pg_scalars() {
    assert_eq!(pg_text_to_value(&Type::INT8, "9007199254740993"), Value::Int(9007199254740993));
    assert_eq!(pg_text_to_value(&Type::BOOL, "f"), Value::Bool(false));
    assert_eq!(pg_text_to_value(&Type::FLOAT8, "NaN"), Value::Decimal("NaN".into()));
    assert_eq!(pg_text_to_value(&Type::NUMERIC, "1.50"), Value::Decimal("1.50".into()));
    assert_eq!(pg_text_to_value(&Type::JSONB, r#"{"a": 1}"#), Value::Json(json!({"a":1})));
    assert_eq!(pg_text_to_value(&Type::INTERVAL, "1 day"), Value::Unknown { type_name: "interval".into(), text: "1 day".into() });
}
#[test] fn pg_arrays() {
    assert_eq!(pg_text_to_value(&Type::TEXT_ARRAY, r#"{"x,y",NULL,"q\"uote"}"#),
        Value::Array(vec![Value::Text("x,y".into()), Value::Null, Value::Text("q\"uote".into())]));
    assert!(matches!(pg_text_to_value(&Type::INT4_ARRAY, "{{1,2},{3,4}}"), Value::Unknown { .. }));
}
```

Avec Docker (`tests/postgres_driver.rs`, tous `#[ignore = "docker"]`) :
```rust
#[tokio::test] #[ignore = "docker"] async fn objects_lists_user_schemas_only() {
    // schémas : ["billing", "public"] ; public = big, parted, tricky (tables) puis mv, v_tricky (vues) ; pas de parted_1
}
#[tokio::test] #[ignore = "docker"] async fn page_maps_tricky_values() {
    // ligne 1 de tricky (tri par id) : j → Json({"a":1,"é":"🚀"}), u → Uuid, tags → Array[Text("x,y"), Null, Text("q\"uote")],
    // big → Decimal("123456789012345678901234567890.1234567890"), at → Timestamp commençant par "2026-01-02",
    // b → Bytes{len:2, preview_hex:"00ff"}, m → Text("ok"), iv → Unknown{type_name:"interval",..}, e → Text("a@b.fr"),
    // f → Decimal("NaN"), "order" → Text("r") ; columns[3].type_name == "text[]"
}
#[tokio::test] #[ignore = "docker"] async fn huge_bytea_only_previewed() {
    // ligne 2 : b == Bytes { len: 5_000_000, preview_hex: "ab".repeat(32) }
}
#[tokio::test] #[ignore = "docker"] async fn count_estimates_big_tables() {
    // count(big).estimated == true et rows > 900_000 ; count(tricky) == RowCount { rows: 2, estimated: false }
}
#[tokio::test] #[ignore = "docker"] async fn databases_and_second_database() {
    // databases() contient "meridian" et "meridian_other", pas "template0" ; objects("meridian_other") renvoie Ok
}
#[tokio::test] #[ignore = "docker"] async fn page_reconnects_after_backend_terminated() {
    // d1 = driver, d1.page ok ; d2 exécute pg_terminate_backend sur les pid application_name='Meridian' sauf le sien ;
    // sleep 300 ms ; d1.page(...) est Ok
}
#[tokio::test] #[ignore = "docker"] async fn wrong_password_is_connection_error() {
    // mot de passe "faux" → Err(CoreError::Connection(m)) et m non vide
}
```

- [ ] **Step 3: Vérifier l'échec** — `cargo test -p meridian-core` (compilation KO).
- [ ] **Step 4: Implémenter** la projection, les méthodes de dialecte, `postgres.rs`, `tests/common`. Dans `CONTRIBUTING.md`, documenter : `docker compose -f docker-compose.test.yml up -d --wait && cargo test -p meridian-core --test postgres_driver -- --ignored` puis `docker compose -f docker-compose.test.yml down -v`.
- [ ] **Step 5: Vérifier** — `cargo test --workspace` PASS ; puis la commande Docker ci-dessus · Expected: les 7 tests PG PASS.
- [ ] **Step 6: Commit** — `git commit -m "feat(core): add PostgreSQL driver and docker test setup"` (après `git add` des nouveaux fichiers).

---

### Task 5: Driver MySQL / MariaDB

**Files:**
- Create: `crates/core/src/driver/mysql.rs`, `crates/core/tests/fixtures/mysql.sql`, `crates/core/tests/mysql_driver.rs`
- Modify: `crates/core/src/driver/mod.rs`, `docker-compose.test.yml` (monter `mysql.sql` dans les deux services MySQL/MariaDB), `crates/core/Cargo.toml`, `Cargo.toml`, `CONTRIBUTING.md` (ajouter `--test mysql_driver` à la commande)
- Test: module `tests` de `mysql.rs` (sans Docker) ; `tests/mysql_driver.rs` (Docker, chaque scénario lancé sur MySQL **et** MariaDB)

**Interfaces:**
- Consumes: `select_page_projected`, `Projection`, `RowCount`, `tests/common::{mysql_config, mariadb_config}`.
- Produces:
  ```rust
  pub struct MySqlDriver;
  impl MySqlDriver { pub async fn connect(cfg: &ConnectionConfig, password: Option<String>) -> Result<MySqlDriver> }
  pub fn mysql_to_value(col: &mysql_async::Column, v: mysql_async::Value) -> Value;  // pub pour les tests
  ```

Comportement :
- `mysql_async::Pool` (min 1, max 4) : hôte, port 3306 par défaut, user, mot de passe, base optionnelle, `SslOpts::default()` si `ssl`, `prefer_socket(false)`, init `SET NAMES utf8mb4`. Un premier `get_conn()` valide la connexion (erreur → `Connection(<message serveur>)`). Le pool gère les reconnexions.
- `databases` : `SHOW DATABASES` sans `information_schema`, `performance_schema`, `mysql`, `sys`, triées.
- `objects(db)` : un seul `SchemaObjects { schema: None }` depuis `information_schema.TABLES` (`TABLE_SCHEMA = ?`, `BASE TABLE` puis `VIEW`, triés par nom). Les `TableRef` ont `database: Some(db)`, `schema: None`.
- `page` : `conn.prep("SELECT * FROM <table>")` donne les colonnes ; `BytesPreview` pour les types binaires (BLOB/VARBINARY/BINARY de charset 63, BIT, GEOMETRY), `Plain` sinon ; `exec_iter` (protocole binaire).
- `count` : `COUNT(*)`, `estimated: false`.

`mysql_to_value` (selon `column_type()`, flag `UNSIGNED`, charset) :

| Colonne | Value |
|---|---|
| entiers signés, YEAR | `Int` |
| `BIGINT UNSIGNED` > `i64::MAX` | `Decimal` |
| DECIMAL / NEWDECIMAL | `Decimal` |
| FLOAT / DOUBLE | `Float` |
| DATE / DATETIME, TIMESTAMP / TIME | `Date("YYYY-MM-DD")` / `Timestamp("YYYY-MM-DD HH:MM:SS[.ffffff]")` / `Time("[-]HH:MM:SS[.ffffff]")` |
| JSON | `Json` si le texte se parse, sinon `Text` |
| chaînes de charset ≠ 63, ENUM, SET | `Text` ; non-UTF-8 → `Unknown` (texte lossy) |
| colonne `BytesPreview` | `Bytes { len, preview_hex }` (depuis `_m{i}_len` et `_m{i}`) |
| autre | `Unknown { type_name, text }` |

- [ ] **Step 1: Écrire la fixture**

```sql
CREATE TABLE tricky (id INT PRIMARY KEY, ubig BIGINT UNSIGNED, dec_ DECIMAL(30,10), j JSON, b BLOB, at DATETIME(6),
  t TIME, d DATE, e ENUM('ok','ko'), s VARCHAR(50) CHARACTER SET utf8mb4, flag TINYINT(1), `order` TEXT);
INSERT INTO tricky VALUES (1, 18446744073709551615, 12345678901234567890.1234567890, '{"a":1}', x'00ff',
  '2026-01-02 03:04:05.123456', '-838:59:59', '2026-01-02', 'ok', 'émoji 🚀', 1, 'r');
INSERT INTO tricky (id, b) VALUES (2, REPEAT(x'ab', 5000000));
CREATE VIEW v_tricky AS SELECT id FROM tricky;
CREATE DATABASE meridian_other;
```
(Prévoir `max_allowed_packet` suffisant via `command:` dans le compose pour l'insertion de 5 Mo.)

- [ ] **Step 2: Écrire les tests qui échouent**

Sans Docker : `mysql_to_value` construit avec des `Column` de test (`Column::new(ColumnType::…)` + flags/charset) :
```rust
#[test] fn unsigned_bigint_overflow_is_decimal() { /* UInt(u64::MAX) sur LONGLONG UNSIGNED → Decimal("18446744073709551615") */ }
#[test] fn datetime_and_negative_time() {
    // Value::Date(2026,1,2,3,4,5,123456) sur DATETIME → Timestamp("2026-01-02 03:04:05.123456")
    // Value::Time(true, 34, 22, 59, 59, 0) sur TIME → Time("-838:59:59")
}
#[test] fn text_vs_unknown() { /* Bytes("émoji 🚀") charset 45 → Text ; Bytes([0xff,0xfe]) charset 45 → Unknown */ }
```
Avec Docker (chaque test boucle sur `[mysql_config(), mariadb_config()]`) :
```rust
#[tokio::test] #[ignore = "docker"] async fn objects_lists_tables_then_views() { /* tricky (table) puis v_tricky (vue) */ }
#[tokio::test] #[ignore = "docker"] async fn page_maps_tricky_values() {
    // ubig → Decimal("18446744073709551615"), dec_ → Decimal("12345678901234567890.1234567890"),
    // j → Json({"a":1}) sur MySQL, Text sur MariaDB ; b → Bytes{len:2, preview_hex:"00ff"} ;
    // at → Timestamp("2026-01-02 03:04:05.123456") ; t → Time("-838:59:59") ; d → Date("2026-01-02") ;
    // e → Text("ok") ; s → Text("émoji 🚀") ; flag → Int(1) ; `order` → Text("r")
}
#[tokio::test] #[ignore = "docker"] async fn huge_blob_only_previewed() { /* ligne 2 : Bytes { len: 5_000_000, preview_hex: "ab".repeat(32) } */ }
#[tokio::test] #[ignore = "docker"] async fn databases_hide_system_schemas() { /* contient meridian, meridian_other ; pas mysql/sys */ }
#[tokio::test] #[ignore = "docker"] async fn page_reports_has_more_and_count() { /* limit 1 → 1 ligne, has_more ; count == RowCount{rows:2, estimated:false} */ }
#[tokio::test] #[ignore = "docker"] async fn wrong_password_is_connection_error() {}
```

- [ ] **Step 3: Vérifier l'échec** — `cargo test -p meridian-core` (compilation KO).
- [ ] **Step 4: Implémenter** `mysql.rs`.
- [ ] **Step 5: Vérifier** — `cargo test --workspace` PASS ; `docker compose -f docker-compose.test.yml up -d --wait && cargo test -p meridian-core --test postgres_driver --test mysql_driver -- --ignored` · Expected: tests PG et MySQL/MariaDB PASS.
- [ ] **Step 6: Commit** — `git commit -m "feat(core): add MySQL and MariaDB driver"`

---

### Task 6: Connexion, secrets et commandes

**Files:**
- Modify: `crates/core/src/driver/connect.rs`, `crates/core/tests/session.rs`, `apps/desktop/src-tauri/src/state.rs`, `apps/desktop/src-tauri/src/commands.rs`, `apps/desktop/src-tauri/src/lib.rs`
- Test: `crates/core/tests/session.rs`, module `tests` de `state.rs`

**Interfaces:**
- Consumes: `PostgresDriver::connect`, `MySqlDriver::connect`, `SecretStore`, `db_password_key`, `KeychainSecrets`, `parse_connection_url`, `connection_url`, `ParsedUrl`.
- Produces:
  ```rust
  // connect.rs
  pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
  pub async fn connect(cfg: &ConnectionConfig, password: Option<String>) -> Result<Arc<dyn Driver>>; // = connect_with_timeout(.., CONNECT_TIMEOUT)
  pub async fn connect_with_timeout(cfg: &ConnectionConfig, password: Option<String>, timeout: Duration) -> Result<Arc<dyn Driver>>;
      // dépassement → Connection("Délai de connexion dépassé (10 s) vers <hôte>:<port>") ; hôte absent (réseau) → Invalid
  // state.rs
  impl AppState {
      pub fn new(dir: PathBuf, secrets: Arc<dyn SecretStore>) -> Self;
      pub fn load(dir: PathBuf) -> Self;   // = new(dir, Arc::new(KeychainSecrets))
      pub fn save_connection(&self, c: ConnectionConfig, password: Option<String>) -> Result<ConnectionConfig, CommandError>;
      pub fn delete_connection(&self, id: &str) -> Result<(), CommandError>;            // supprime aussi le secret
      pub async fn connect(&self, connection_id: &str) -> Result<String, CommandError>; // lit le secret
      pub async fn test_connection(&self, c: ConnectionConfig, password: Option<String>) -> Result<(), CommandError>;
      pub fn parse_connection_url(&self, url: &str) -> Result<ParsedUrl, CommandError>;
      pub fn connection_url(&self, id: &str, with_password: bool) -> Result<String, CommandError>;
  }
  ```
  `save_connection` : `password` `None` → secret inchangé ; `Some("")` → secret supprimé ; `Some(p)` → secret écrit. SQLite : le secret est toujours supprimé. Ordre : id attribué (uuid v4 si vide) → secret écrit → store enregistré ; si le store échoue pour une connexion **nouvelle**, le secret écrit est supprimé.
  `test_connection` : `password` `None` et `c.id` connu → mot de passe enregistré ; ouvre puis lâche le driver, aucune session créée.
  Commandes Tauri du même nom : `save_connection(connection, password)`, `test_connection(connection, password)`, `parse_connection_url(url)`, `connection_url(id, withPassword)`.

- [ ] **Step 1: Écrire les tests qui échouent**

```rust
// tests/session.rs
#[tokio::test] async fn connect_times_out_on_silent_server() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { let _held = l.accept().await; tokio::time::sleep(Duration::from_secs(60)).await; });
    let start = Instant::now();
    let r = connect_with_timeout(&pg_cfg_at("127.0.0.1", port), None, Duration::from_millis(300)).await;
    assert!(matches!(r, Err(CoreError::Connection(m)) if m.contains("127.0.0.1")));
    assert!(start.elapsed() < Duration::from_secs(3));
}
#[tokio::test] async fn network_engine_without_host_is_invalid() { /* engine MySql, host None → Invalid */ }
// remplacer postgres_is_unsupported_for_now par ce test, qui vérifie qu'un port fermé échoue vite en Connection :
#[tokio::test] async fn closed_port_is_connection_error() {}

// state.rs (AppState::new avec MemorySecrets)
#[tokio::test] async fn password_goes_to_secret_store_not_disk() {
    let (st, secrets, dir) = state_with_memory();
    let c = st.save_connection(pg_cfg(), Some("s3cret".into())).unwrap();
    assert_eq!(secrets.get(&db_password_key(&c.id)).unwrap().as_deref(), Some("s3cret"));
    assert!(!std::fs::read_to_string(dir.path().join("connections.json")).unwrap().contains("s3cret"));
}
#[test] fn save_without_password_keeps_secret_and_empty_deletes_it() {}
#[test] fn delete_connection_deletes_secret() {}
#[test] fn sqlite_never_stores_a_password() {}
#[test] fn connection_url_with_and_without_password() {
    // with_password=false → pas de mot de passe dans l'URL ; true → URL reparsée donne le mot de passe stocké
}
#[test] fn parse_url_error_is_readable() { /* "http://x" → code "unsupported" */ }
#[tokio::test] async fn test_connection_opens_no_session() { /* SQLite valide → Ok ; fichier absent → code "connection" */ }
```

- [ ] **Step 2: Vérifier l'échec** — `cargo test --workspace` (compilation KO).
- [ ] **Step 3: Implémenter** ; adapter les tests existants de `state.rs` à `AppState::new`.
- [ ] **Step 4: Vérifier** — `cargo test --workspace` PASS ; avec Docker : `cargo test -p meridian-core --test postgres_driver --test mysql_driver -- --ignored` PASS.
- [ ] **Step 5: Commit** — `git commit -am "feat(desktop): connect to PostgreSQL and MySQL with keychain passwords"`

---

### Task 7: Feuille de connexion et gestion des connexions

**Files:**
- Create: `apps/desktop/ui/js/connection-form.js`, `apps/desktop/ui/tests/connection-form.test.js`, `apps/desktop/ui/js/views/menu.js` (petit menu contextuel)
- Modify: `apps/desktop/ui/js/api.js`, `apps/desktop/ui/js/views/connection-sheet.js`, `apps/desktop/ui/js/views/home.js`, `apps/desktop/ui/js/main.js`, `apps/desktop/ui/styles/app.css`

**Interfaces:**
- Consumes: commandes de la Task 6.
- Produces:
  ```js
  // api.js : ajouts / changements
  saveConnection(connection, password)   // password : null = inchangé, '' = supprimer
  testConnection(connection, password), parseConnectionUrl(url), connectionUrl(id, withPassword)
  // connection-form.js (pur, testé)
  export const DEFAULT_PORTS = { postgres: 5432, mysql: 3306 };
  export function emptyForm(engine = 'postgres')      // champs texte vides, password '', passwordTouched false
  export function formFromConnection(cfg)             // port en chaîne ('' si null)
  export function validateForm(form)                  // → { champ: message } ; vide = valide
  export function connectionFromForm(form)            // → { connection, password }
  export function formFromParsedUrl(form, parsed)     // garde id, group_id, color du formulaire
  ```
  Règles : SQLite exige `file` ; PG/MySQL exigent `host` ; `port` vide ou entier 1–65535 (« Port invalide ») ; nom vide → nom dérivé (base, sinon hôte ; nom du fichier en SQLite). `password` vaut `null` tant que `passwordTouched` est faux, sinon la saisie (`''` compris). Champs inutiles au moteur choisi mis à `null` (`file` en réseau ; `host`, `port`, `user`, `database`, `ssl=false` en SQLite).

Vue :
- Feuille : moteurs PostgreSQL / MySQL / SQLite tous actifs (plus de pastille « bientôt ») ; en réseau : hôte, port (placeholder = port par défaut), utilisateur, mot de passe (`type=password`, placeholder « Inchangé » en modification), base, case « SSL » ; en SQLite : fichier. Champ « Importer une URL » en tête : coller puis « Remplir » appelle `parseConnectionUrl` et remplit le formulaire. Bouton « Tester » → toast « Connexion réussie » ou message d'erreur. Titre « Nouvelle connexion » ou « Modifier la connexion ».
- Accueil : bouton « Importer une URL » à côté de « Nouvelle connexion » (ouvre la feuille, champ URL focalisé). Clic droit ou bouton « … » sur une connexion → menu : « Modifier », « Copier l'URL », « Copier l'URL avec le mot de passe », « Supprimer ». Copie via `navigator.clipboard.writeText`, toast « URL copiée ». « Supprimer » demande confirmation dans une feuille (pas de `confirm()` natif). Le sous-titre d'une connexion réseau affiche `user@hôte:port/base`. Le texte de l'état vide ne parle plus seulement de SQLite.

- [ ] **Step 1: Écrire les tests qui échouent**

```js
test('validation par moteur', () => {
  assert.deepEqual(Object.keys(validateForm({ ...emptyForm('postgres') })), ['host']);
  assert.equal(validateForm({ ...emptyForm('mysql'), host: 'h', port: '70000' }).port, 'Port invalide');
  assert.deepEqual(Object.keys(validateForm({ ...emptyForm('sqlite') })), ['file']);
});
test('mot de passe non touché → null, effacé → chaîne vide', () => {
  const f = formFromConnection({ id: '1', name: 'a', engine: 'postgres', host: 'h', port: 5432 });
  assert.equal(connectionFromForm(f).password, null);
  assert.equal(connectionFromForm({ ...f, password: '', passwordTouched: true }).password, '');
});
test('port et nom dérivés', () => {
  const { connection } = connectionFromForm({ ...emptyForm('postgres'), host: 'db', database: 'shop', port: '' });
  assert.equal(connection.port, null); assert.equal(connection.name, 'shop');
});
test('passer en SQLite vide les champs réseau', () => { /* host/port/user/database null, ssl false */ });
test("l'URL importée garde groupe et couleur", () => { /* formFromParsedUrl conserve group_id et color */ });
```

- [ ] **Step 2: Vérifier l'échec** — `cd apps/desktop && npm test` · Expected: FAIL (module absent).
- [ ] **Step 3: Implémenter** le modèle, puis `api.js`, la feuille, le menu et l'accueil.
- [ ] **Step 4: Vérifier** — `npm test` PASS ; `docker compose -f docker-compose.test.yml up -d --wait` puis `npx tauri dev` : importer `postgres://meridian:meridian@127.0.0.1:55432/meridian`, « Tester » → succès, enregistrer, relancer l'app, rouvrir sans ressaisir le mot de passe ; « Copier l'URL » ne contient pas le mot de passe ; modifier puis supprimer la connexion.
- [ ] **Step 5: Commit** — `git commit -m "feat(ui): edit network connections, import and copy URLs"`

---

### Task 8: Choix de la base et schémas dans la sidebar

**Files:**
- Create: `apps/desktop/ui/js/sidebar-model.js`, `apps/desktop/ui/tests/sidebar-model.test.js`
- Modify: `apps/desktop/ui/js/views/sidebar.js`, `apps/desktop/ui/js/views/workspace.js`, `apps/desktop/ui/styles/app.css`

**Interfaces:**
- Consumes: `api.listDatabases`, `api.listObjects`.
- Produces:
  ```js
  export function pickDatabase(databases, preferred)   // preferred s'il est dans la liste, sinon le premier, sinon null
  export function groupObjects(objects, query)
    // objects : [{ schema, name, kind, key }] ; query déjà replié (foldText)
    // → [{ heading, items }] : un seul schéma distinct → sections « Tables », « Vues » ;
    //   plusieurs schémas → une section par schéma (heading = nom du schéma, tri fr), tables puis vues triées par nom ;
    //   sections vides omises
  ```
  Vue : si `listDatabases` renvoie plus d'une base, un `<select>` « Base » sous le nom de la connexion ; valeur initiale `pickDatabase(databases, connection.database)` ; changer de base recharge les objets sans fermer les onglets ouverts (leurs clés contiennent déjà la base). En vue multi-schéma, l'icône indique table ou vue.

- [ ] **Step 1: Écrire les tests qui échouent**

```js
test('pickDatabase', () => {
  assert.equal(pickDatabase(['a', 'shop'], 'shop'), 'shop');
  assert.equal(pickDatabase(['a', 'b'], 'absent'), 'a');
  assert.equal(pickDatabase([], null), null);
});
test('un seul schéma → sections par type', () => {
  const r = groupObjects([{ schema: 'main', name: 'v', kind: 'view' }, { schema: 'main', name: 't', kind: 'table' }], '');
  assert.deepEqual(r.map((s) => s.heading), ['Tables', 'Vues']);
});
test('plusieurs schémas → sections par schéma, tables avant vues', () => {
  const r = groupObjects([{ schema: 'public', name: 'v', kind: 'view' }, { schema: 'public', name: 'b', kind: 'table' },
                          { schema: 'billing', name: 'i', kind: 'table' }], '');
  assert.deepEqual(r.map((s) => s.heading), ['billing', 'public']);
  assert.deepEqual(r[1].items.map((o) => o.name), ['b', 'v']);
});
test('la recherche filtre et omet les sections vides', () => { /* query 'inv' → seule la section billing */ });
```

- [ ] **Step 2: Vérifier l'échec** — `npm test` · Expected: FAIL.
- [ ] **Step 3: Implémenter** le modèle puis brancher `sidebar.js` et `workspace.js`.
- [ ] **Step 4: Vérifier** — `npm test` PASS ; `npx tauri dev` sur la connexion PG de test : sélecteur avec `meridian` et `meridian_other`, sections `billing` / `public`, table `big` affichée avec « ~ » dans la barre d'état, `tricky` lisible (JSON, tableau, `Bytes`) ; même parcours sur MySQL (`53306`) et MariaDB (`53307`).
- [ ] **Step 5: Commit** — `git commit -m "feat(ui): pick database and group objects by schema"`

---

## Vérification de fin d'étape

```bash
cargo test --workspace && (cd apps/desktop && npm test) \
  && docker compose -f docker-compose.test.yml up -d --wait \
  && cargo test -p meridian-core --test postgres_driver --test mysql_driver -- --ignored \
  && (cd apps/desktop && npx tauri dev)
```
Attendu : tous les tests verts, Docker compris ; dans l'app, ouvrir une base PG, MySQL et MariaDB, changer de base, trier, défiler, relancer sans ressaisir de mot de passe.
