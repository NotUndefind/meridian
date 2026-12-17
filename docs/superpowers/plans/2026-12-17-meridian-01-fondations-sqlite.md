# Meridian — Étape 1 : fondations + SQLite de bout en bout

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Une app Tauri lançable qui liste des connexions SQLite, en ouvre une, affiche ses tables dans la sidebar et leurs données dans une grille paginée et triable, au style de constellation.

**Architecture:** Workspace Cargo calqué sur constellation : `crates/core` (logique pure, aucune dépendance Tauri) et `apps/desktop/src-tauri` (commandes fines). Le core expose un `trait Driver` ; cette étape n'implémente que SQLite. L'UI est en JS vanilla (modules ES, sans bundler), servie depuis `apps/desktop/ui`.

**Tech Stack:** Rust 1.95, Tauri 2 (+ `tauri-plugin-dialog`), `rusqlite` (feature `bundled`), `tokio`, `async-trait`, `serde`, `thiserror`, `uuid`, `dirs` ; Node 22 (`node --test`), `@tauri-apps/cli` 2.

**Spec:** `docs/superpowers/specs/2026-12-17-meridian-design.md`

## Feuille de route du MVP

| Étape | Contenu | Résultat utilisable |
|---|---|---|
| **1 (ce plan)** | Workspace, modèle, `Driver`, SQLite, store des connexions, coquille Tauri, accueil, sidebar, onglets, grille paginée + tri | Visualiseur SQLite en lecture |
| 2 | Drivers PostgreSQL et MySQL/MariaDB, Trousseau, import/copie d'URL, tests Docker | Lecture sur les 3 moteurs |
| 3 | Tunnel SSH (`russh`, `known_hosts`, confirmation d'empreinte) | Bases distantes |
| 4 | Filtres, édition en brouillon + ⌘S, ajout/dup/suppr, copie TSV/CSV/JSON/SQL, inspecteur | Correction de données |
| 5 | Éditeur SQL (CodeMirror 6), découpe de script, exécution, annulation, multi-résultats | Requêtes |
| 6 | Vue structure, DDL des fonctions, export en flux, réglages/thème, icône, build `.dmg` | MVP complet |

Chaque étape aura son propre plan, écrit au moment de la démarrer.

## Global Constraints

- macOS 11+ ; `identifier` Tauri : `com.julesbourin.meridian` ; `productName` : `Meridian`.
- Données : `~/Library/Application Support/com.julesbourin.meridian/` (`connections.json`, sans secrets).
- CSP stricte reprise de constellation : `default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self'`. Aucune ressource externe.
- Libellés de l'interface en français.
- Une table n'est **jamais** chargée entièrement : pages de **300** lignes.
- Un type de colonne inconnu ne fait **jamais** échouer une requête : il devient `Value::Unknown`.
- Les entiers sont sérialisés en **chaîne** côté JSON (pas de perte au-delà de 2^53).
- Style : `tokens.css` de constellation copié tel quel, accent bleu de Prusse `#003153`.
- Commits sans ligne `Co-Authored-By` (règle de l'utilisateur).

## Review Focus

1. **Noms piégés** (`order`, `my "table"`, espaces, accents) → requêtes correctement échappées. Test : Task 2 `quote_ident_escapes_embedded_quotes` et `select_page_reserved_word_table`.
2. **Fichier SQLite absent, verrouillé ou qui n'est pas une base** → erreur lisible, pas de crash, pas de fichier créé. Test : Task 3 `open_missing_file_fails_without_creating`, `open_non_database_file_fails`.
3. **Grands entiers, BLOB, NULL vs chaîne vide, emoji** → valeurs exactes. Test : Task 3 `page_maps_tricky_values`.
4. **`connections.json` corrompu** → l'app démarre avec une liste vide et garde le fichier en `.bak`. Test : Task 4 `load_corrupted_file_keeps_backup`.
5. **Grosse table** → l'ouverture n'attend pas le `COUNT(*)` (comptage séparé, asynchrone). Test : Task 8 `grid_renders_before_count_resolves`.

---

### Task 1: Workspace et modèle de données

**Files:**
- Create: `Cargo.toml`, `.gitignore`, `crates/core/Cargo.toml`, `crates/core/src/lib.rs`, `crates/core/src/model.rs`, `crates/core/src/error.rs`
- Test: `crates/core/src/model.rs` (module `tests`)

**Interfaces:**
- Produces (dans `meridian_core::model`) :
  ```rust
  #[serde(tag = "t", content = "v")]
  pub enum Value { Null, Bool(bool), Int(i64) /* sérialisé en chaîne */, Float(f64), Decimal(String),
      Text(String), Json(serde_json::Value), Bytes { len: usize, preview_hex: String },
      Date(String), Time(String), Timestamp(String), Uuid(String), Array(Vec<Value>),
      Unknown { type_name: String, text: String } }
  pub struct TableRef { pub database: Option<String>, pub schema: Option<String>, pub name: String }
  pub enum ObjectKind { Table, View, Function }            // serde: "table" | "view" | "function"
  pub struct DbObject { pub name: String, pub kind: ObjectKind }
  pub struct SchemaObjects { pub schema: Option<String>, pub objects: Vec<DbObject> }
  pub struct Column { pub name: String, pub type_name: String }
  pub struct Sort { pub column: String, pub descending: bool }
  pub struct PageQuery { pub table: TableRef, pub sort: Vec<Sort>, pub offset: u64, pub limit: u32 }
  pub struct Page { pub columns: Vec<Column>, pub rows: Vec<Vec<Value>>, pub offset: u64, pub has_more: bool }
  ```
  Tous `Serialize + Deserialize + Debug + Clone + PartialEq` (sauf `Float` : `PartialEq` dérivé suffit), champs en `snake_case`.
- Produces (dans `meridian_core::error`) :
  ```rust
  pub enum CoreError { Connection(String), Query(String), NotFound(String), Unsupported(String), Io(String), Corrupt(String) }
  impl CoreError { pub fn code(&self) -> &'static str }   // "connection" | "query" | "not_found" | "unsupported" | "io" | "corrupt"
  pub type Result<T> = std::result::Result<T, CoreError>;
  ```

- [ ] **Step 1: Créer le workspace** — `Cargo.toml` racine identique à constellation (resolver 2, `[workspace.package] version = "0.1.0"`, edition 2021, license MIT, `[profile.release]` lto/codegen-units 1/strip), membres `crates/core` et `apps/desktop/src-tauri` (ce dernier ajouté en Task 6 ; ne lister que `crates/core` pour l'instant). Dépendances de workspace : `serde`, `serde_json`, `thiserror = "2"`, `tokio` (features de constellation + `fs`), `tempfile`, `async-trait`, `uuid` (`v4`, `serde`), `dirs`, `rusqlite` (`bundled`), `meridian-core = { path = "crates/core" }`. `.gitignore` : `target/`, `node_modules/`, `.DS_Store`.

- [ ] **Step 2: Écrire les tests qui échouent**

```rust
#[test] fn int_serializes_as_string() {
    assert_eq!(serde_json::to_value(Value::Int(9007199254740993)).unwrap(),
               json!({"t":"Int","v":"9007199254740993"}));
}
#[test] fn int_roundtrips() {
    let v: Value = serde_json::from_value(json!({"t":"Int","v":"-42"})).unwrap();
    assert_eq!(v, Value::Int(-42));
}
#[test] fn null_and_empty_text_differ() {
    assert_eq!(serde_json::to_value(Value::Null).unwrap(), json!({"t":"Null"}));
    assert_eq!(serde_json::to_value(Value::Text(String::new())).unwrap(), json!({"t":"Text","v":""}));
}
#[test] fn object_kind_is_lowercase() {
    assert_eq!(serde_json::to_value(ObjectKind::View).unwrap(), json!("view"));
}
#[test] fn error_codes() {
    assert_eq!(CoreError::NotFound("x".into()).code(), "not_found");
}
```

- [ ] **Step 3: Vérifier l'échec** — Run: `cargo test -p meridian-core` · Expected: erreurs de compilation (types absents).

- [ ] **Step 4: Implémenter** `model.rs` et `error.rs`. `Value::Int` : module `serde(with = ...)` qui écrit/lit l'`i64` en chaîne. `CoreError` via `thiserror`, message = la chaîne portée.

- [ ] **Step 5: Vérifier** — Run: `cargo test -p meridian-core` · Expected: 5 tests PASS.

- [ ] **Step 6: Commit** — `git add Cargo.toml .gitignore crates/core && git commit -m "feat(core): add workspace and data model"`

---

### Task 2: Dialectes et construction du SELECT paginé

**Files:**
- Create: `crates/core/src/sql/mod.rs`, `crates/core/src/sql/dialect.rs`, `crates/core/src/sql/build.rs`
- Test: modules `tests` des deux fichiers

**Interfaces:**
- Consumes: `PageQuery`, `TableRef`, `Sort`, `Value` (Task 1).
- Produces:
  ```rust
  pub trait Dialect: Send + Sync {
      fn quote_ident(&self, ident: &str) -> String;
      fn placeholder(&self, index: usize) -> String;     // index commence à 1
  }
  pub struct Sqlite; pub struct Postgres; pub struct MySql;   // impl Dialect
  pub struct Built { pub sql: String, pub params: Vec<Value> }
  pub fn qualified_table(d: &dyn Dialect, t: &TableRef) -> String;
  pub fn select_page(d: &dyn Dialect, q: &PageQuery) -> Built;   // demande limit + 1 lignes
  pub fn count_rows(d: &dyn Dialect, t: &TableRef) -> Built;
  ```
  Règles : SQLite et Postgres quotent en `"…"` (guillemet doublé), MySQL en `` `…` `` (backtick doublé). Placeholders : `?` (SQLite, MySQL), `$n` (Postgres). Qualification : `schema.name` si `schema` présent ; pour MySQL, `database` sert de qualificatif si `schema` est absent. `LIMIT`/`OFFSET` passés en littéraux entiers (ce sont des `u32`/`u64`, pas d'injection possible).

- [ ] **Step 1: Écrire les tests qui échouent**

```rust
#[test] fn quote_ident_escapes_embedded_quotes() {
    assert_eq!(Sqlite.quote_ident(r#"my "table""#), r#""my ""table""""#);
    assert_eq!(MySql.quote_ident("a`b"), "`a``b`");
}
#[test] fn placeholders() { assert_eq!(Postgres.placeholder(2), "$2"); assert_eq!(MySql.placeholder(2), "?"); }
#[test] fn select_page_reserved_word_table() {
    let q = PageQuery { table: TableRef { database: None, schema: Some("main".into()), name: "order".into() },
                        sort: vec![], offset: 0, limit: 300 };
    assert_eq!(select_page(&Sqlite, &q).sql, r#"SELECT * FROM "main"."order" LIMIT 301 OFFSET 0"#);
}
#[test] fn select_page_sorts_in_order() {
    let q = PageQuery { table: TableRef { database: None, schema: Some("public".into()), name: "users".into() },
        sort: vec![Sort { column: "created at".into(), descending: true }, Sort { column: "id".into(), descending: false }],
        offset: 600, limit: 300 };
    assert_eq!(select_page(&Postgres, &q).sql,
        r#"SELECT * FROM "public"."users" ORDER BY "created at" DESC, "id" ASC LIMIT 301 OFFSET 600"#);
}
#[test] fn mysql_uses_database_as_qualifier() {
    let t = TableRef { database: Some("shop".into()), schema: None, name: "items".into() };
    assert_eq!(qualified_table(&MySql, &t), "`shop`.`items`");
}
#[test] fn count_rows_sql() {
    let t = TableRef { database: None, schema: Some("main".into()), name: "t".into() };
    assert_eq!(count_rows(&Sqlite, &t).sql, r#"SELECT COUNT(*) FROM "main"."t""#);
}
```

- [ ] **Step 2: Vérifier l'échec** — `cargo test -p meridian-core sql::` · Expected: compilation KO.
- [ ] **Step 3: Implémenter** `dialect.rs` et `build.rs` selon les règles ci-dessus.
- [ ] **Step 4: Vérifier** — `cargo test -p meridian-core sql::` · Expected: 6 PASS.
- [ ] **Step 5: Commit** — `git commit -am "feat(core): add SQL dialects and paged select builder"` (ajouter les nouveaux fichiers avant).

---

### Task 3: `trait Driver` et driver SQLite

**Files:**
- Create: `crates/core/src/driver/mod.rs`, `crates/core/src/driver/sqlite.rs`
- Test: `crates/core/tests/sqlite_driver.rs`

**Interfaces:**
- Consumes: Tasks 1–2.
- Produces:
  ```rust
  #[async_trait]
  pub trait Driver: Send + Sync {
      fn dialect(&self) -> &dyn Dialect;
      async fn databases(&self) -> Result<Vec<String>>;
      async fn objects(&self, database: &str) -> Result<Vec<SchemaObjects>>;
      async fn page(&self, q: &PageQuery) -> Result<Page>;
      async fn count(&self, t: &TableRef) -> Result<u64>;
  }
  pub struct SqliteDriver;  impl SqliteDriver { pub fn open(path: &Path) -> Result<SqliteDriver> }
  ```
  (Les méthodes `structure`, `execute`, `apply` du spec arrivent aux étapes 4–6.)

Comportement SQLite :
- `open` : `OpenFlags::SQLITE_OPEN_READ_WRITE` **sans** `CREATE` ; vérifie avec `PRAGMA schema_version` que c'est une base (sinon `CoreError::Connection("… n'est pas une base SQLite")`). Connexion dans `Arc<Mutex<rusqlite::Connection>>`, chaque appel dans `tokio::task::spawn_blocking`.
- `databases` → `["main"]`. `objects("main")` → un `SchemaObjects { schema: Some("main") }` avec tables puis vues de `sqlite_schema`, triées par nom, sans `sqlite_%`.
- `page` : `select_page` ; `has_more = rows.len() > limit` puis tronque à `limit`. `type_name` = type déclaré de la colonne, ou `""`.
- Conversion (`ValueRef` + type déclaré en minuscules) : `Null`→`Null` ; `Integer`→`Bool` si type déclaré `bool`/`boolean`, sinon `Int` ; `Real`→`Float` ; `Text`→`Json` si type déclaré contient `json` **et** que le texte se parse, `Timestamp` si type contient `datetime`/`timestamp`, `Date` si `date`, sinon `Text` ; `Blob`→`Bytes { len, preview_hex }` (32 premiers octets en hex minuscule). Texte non UTF-8 → `Unknown { type_name, text: lossy }`.

- [ ] **Step 1: Écrire les tests qui échouent** (fixture : une base `tempfile` créée par le test)

```rust
#[tokio::test] async fn open_missing_file_fails_without_creating() {
    let dir = tempfile::tempdir().unwrap(); let p = dir.path().join("absent.db");
    assert!(matches!(SqliteDriver::open(&p), Err(CoreError::Connection(_))));
    assert!(!p.exists());
}
#[tokio::test] async fn open_non_database_file_fails() {
    let f = tempfile::NamedTempFile::new().unwrap(); std::fs::write(f.path(), b"pas une base").unwrap();
    assert!(matches!(SqliteDriver::open(f.path()), Err(CoreError::Connection(_))));
}
#[tokio::test] async fn objects_lists_tables_then_views() {
    // fixture : CREATE TABLE b(x); CREATE TABLE a(x); CREATE VIEW v AS SELECT 1;
    let objs = drv.objects("main").await.unwrap();
    assert_eq!(names_and_kinds(&objs[0].objects),
        vec![("a", ObjectKind::Table), ("b", ObjectKind::Table), ("v", ObjectKind::View)]);
}
#[tokio::test] async fn page_maps_tricky_values() {
    // CREATE TABLE t(id INTEGER, big INTEGER, s TEXT, e TEXT, j JSON, b BLOB, ok BOOLEAN, at DATETIME);
    // INSERT : (1, 9007199254740993, '', NULL, '{"a":1}', x'00ff', 1, '2026-01-02 03:04:05')
    // row 2 : s = 'émoji 🚀'
    let p = drv.page(&q("t", 0, 300)).await.unwrap();
    let r = &p.rows[0];
    assert_eq!(r[1], Value::Int(9007199254740993));
    assert_eq!(r[2], Value::Text("".into()));
    assert_eq!(r[3], Value::Null);
    assert_eq!(r[4], Value::Json(json!({"a":1})));
    assert_eq!(r[5], Value::Bytes { len: 2, preview_hex: "00ff".into() });
    assert_eq!(r[6], Value::Bool(true));
    assert_eq!(r[7], Value::Timestamp("2026-01-02 03:04:05".into()));
    assert_eq!(p.rows[1][2], Value::Text("émoji 🚀".into()));
}
#[tokio::test] async fn page_reports_has_more() {
    // 301 lignes insérées
    let p = drv.page(&q("n", 0, 300)).await.unwrap();
    assert_eq!(p.rows.len(), 300); assert!(p.has_more);
    let p2 = drv.page(&q("n", 300, 300)).await.unwrap();
    assert_eq!(p2.rows.len(), 1); assert!(!p2.has_more);
}
#[tokio::test] async fn count_counts() { assert_eq!(drv.count(&table("n")).await.unwrap(), 301); }
```

- [ ] **Step 2: Vérifier l'échec** — `cargo test -p meridian-core --test sqlite_driver` · Expected: compilation KO.
- [ ] **Step 3: Implémenter** `driver/mod.rs` (trait + `pub mod sqlite`) et `driver/sqlite.rs`.
- [ ] **Step 4: Vérifier** — même commande · Expected: 6 PASS.
- [ ] **Step 5: Commit** — `git commit -m "feat(core): add Driver trait and SQLite driver"`

---

### Task 4: Store des connexions et des groupes

**Files:**
- Create: `crates/core/src/store.rs`
- Test: module `tests` de `store.rs`

**Interfaces:**
- Produces:
  ```rust
  pub enum Engine { Postgres, MySql, Sqlite }      // serde: "postgres" | "mysql" | "sqlite"
  pub struct ConnectionConfig {
      pub id: String, pub name: String, pub engine: Engine,
      #[serde(default)] pub host: Option<String>, #[serde(default)] pub port: Option<u16>,
      #[serde(default)] pub user: Option<String>, #[serde(default)] pub database: Option<String>,
      #[serde(default)] pub file: Option<PathBuf>, #[serde(default)] pub group_id: Option<String>,
      #[serde(default)] pub color: Option<String>, #[serde(default)] pub ssl: bool,
  }
  pub struct Group { pub id: String, pub name: String }
  pub struct Store { /* dir, connections, groups */ }
  impl Store {
      pub fn load(dir: &Path) -> Store;                              // jamais d'erreur
      pub fn connections(&self) -> &[ConnectionConfig];
      pub fn groups(&self) -> &[Group];
      pub fn upsert_connection(&mut self, c: ConnectionConfig) -> ConnectionConfig; // id vide → uuid v4
      pub fn delete_connection(&mut self, id: &str) -> Result<()>;   // NotFound si absent
      pub fn upsert_group(&mut self, g: Group) -> Group;
      pub fn delete_group(&mut self, id: &str) -> Result<()>;        // les connexions du groupe passent à group_id = None
      pub fn save(&self) -> Result<()>;                              // écriture atomique (fichier .tmp puis rename)
  }
  pub fn data_dir() -> PathBuf;   // dirs::data_dir()/com.julesbourin.meridian
  ```
  Fichier : `connections.json` = `{ "version": 1, "connections": [...], "groups": [...] }`. Aucun mot de passe dans cette structure.

- [ ] **Step 1: Écrire les tests qui échouent**

```rust
#[test] fn load_empty_dir_gives_empty_store() { let d = tempdir(); assert!(Store::load(d.path()).connections().is_empty()); }
#[test] fn upsert_assigns_id_and_persists() {
    let d = tempdir(); let mut s = Store::load(d.path());
    let c = s.upsert_connection(sqlite_cfg("", "Local"));
    assert!(!c.id.is_empty()); s.save().unwrap();
    assert_eq!(Store::load(d.path()).connections()[0].name, "Local");
}
#[test] fn delete_group_ungroups_connections() {
    // groupe g + connexion dans g → delete_group(g) → connexion.group_id == None
}
#[test] fn delete_unknown_connection_is_not_found() {
    assert!(matches!(Store::load(tempdir().path()).delete_connection("x"), Err(CoreError::NotFound(_))));
}
#[test] fn load_corrupted_file_keeps_backup() {
    let d = tempdir(); std::fs::write(d.path().join("connections.json"), "{ pas du json").unwrap();
    let s = Store::load(d.path());
    assert!(s.connections().is_empty());
    assert_eq!(std::fs::read_to_string(d.path().join("connections.json.bak")).unwrap(), "{ pas du json");
}
#[test] fn unknown_fields_are_tolerated() { /* JSON avec un champ "ssh": {...} → charge sans erreur */ }
```

- [ ] **Step 2: Vérifier l'échec** — `cargo test -p meridian-core store::` · Expected: compilation KO.
- [ ] **Step 3: Implémenter** `store.rs`.
- [ ] **Step 4: Vérifier** — même commande · Expected: 6 PASS.
- [ ] **Step 5: Commit** — `git commit -m "feat(core): add connection and group store"`

---

### Task 5: Sessions

**Files:**
- Create: `crates/core/src/session.rs`, `crates/core/src/driver/connect.rs`
- Test: `crates/core/tests/session.rs`

**Interfaces:**
- Consumes: `Driver`, `SqliteDriver`, `ConnectionConfig`, `Engine`.
- Produces:
  ```rust
  pub async fn connect(cfg: &ConnectionConfig, password: Option<String>) -> Result<Arc<dyn Driver>>;
      // Sqlite → SqliteDriver::open(cfg.file) (file absent → CoreError::Connection) ;
      // Postgres/MySql → CoreError::Unsupported("… arrive à l'étape 2")
  pub struct SessionManager { /* tokio::sync::RwLock<HashMap<String, Arc<dyn Driver>>> */ }
  impl SessionManager {
      pub fn new() -> Self;
      pub async fn open(&self, cfg: &ConnectionConfig, password: Option<String>) -> Result<String>; // session_id uuid v4
      pub async fn driver(&self, session_id: &str) -> Result<Arc<dyn Driver>>;   // NotFound si inconnue
      pub async fn close(&self, session_id: &str);                               // idempotent
  }
  ```

- [ ] **Step 1: Écrire les tests qui échouent**

```rust
#[tokio::test] async fn open_then_use_then_close() {
    let m = SessionManager::new(); let id = m.open(&sqlite_cfg(fixture_path()), None).await.unwrap();
    assert_eq!(m.driver(&id).await.unwrap().databases().await.unwrap(), vec!["main"]);
    m.close(&id).await;
    assert!(matches!(m.driver(&id).await, Err(CoreError::NotFound(_))));
}
#[tokio::test] async fn two_sessions_are_independent() { /* deux open → ids différents, close de l'un n'affecte pas l'autre */ }
#[tokio::test] async fn postgres_is_unsupported_for_now() {
    assert!(matches!(SessionManager::new().open(&pg_cfg(), None).await, Err(CoreError::Unsupported(_))));
}
#[tokio::test] async fn sqlite_without_file_is_connection_error() { /* cfg.file = None → Connection */ }
```

- [ ] **Step 2: Vérifier l'échec** — `cargo test -p meridian-core --test session` · Expected: compilation KO.
- [ ] **Step 3: Implémenter**.
- [ ] **Step 4: Vérifier** — Expected: 4 PASS. Puis `cargo test -p meridian-core` : tout PASS.
- [ ] **Step 5: Commit** — `git commit -m "feat(core): add session manager"`

---

### Task 6: Coquille Tauri et commandes

**Files:**
- Create: `apps/desktop/package.json`, `apps/desktop/src-tauri/{Cargo.toml,build.rs,tauri.conf.json,Info.plist,capabilities/default.json}`, `apps/desktop/src-tauri/src/{main.rs,lib.rs,commands.rs,state.rs}`, `apps/desktop/ui/index.html` (page minimale « Meridian »)
- Modify: `Cargo.toml` (ajouter le membre `apps/desktop/src-tauri`)
- Test: `apps/desktop/src-tauri/src/state.rs` (module `tests`)

**Interfaces:**
- Consumes: `Store`, `SessionManager`, `connect`, `Driver`, types du modèle.
- Produces — `AppState` (testable sans Tauri) et commandes qui ne font que déléguer :
  ```rust
  pub struct CommandError { pub code: String, pub message: String }   // Serialize ; From<CoreError>
  pub struct AppState { store: std::sync::Mutex<Store>, sessions: SessionManager }
  impl AppState {
      pub fn load(dir: PathBuf) -> Self;
      pub fn list_connections(&self) -> Vec<ConnectionConfig>;
      pub fn save_connection(&self, c: ConnectionConfig) -> Result<ConnectionConfig, CommandError>; // upsert + save
      pub fn delete_connection(&self, id: &str) -> Result<(), CommandError>;
      pub fn list_groups(&self) -> Vec<Group>;
      pub fn save_group(&self, g: Group) -> Result<Group, CommandError>;
      pub fn delete_group(&self, id: &str) -> Result<(), CommandError>;
      pub async fn connect(&self, connection_id: &str) -> Result<String, CommandError>;
      pub async fn disconnect(&self, session_id: &str);
      pub async fn list_objects(&self, session_id: &str, database: &str) -> Result<Vec<SchemaObjects>, CommandError>;
      pub async fn list_databases(&self, session_id: &str) -> Result<Vec<String>, CommandError>;
      pub async fn get_page(&self, session_id: &str, query: PageQuery) -> Result<Page, CommandError>;
      pub async fn count_rows(&self, session_id: &str, table: TableRef) -> Result<u64, CommandError>;
  }
  ```
  Commandes Tauri `#[tauri::command]` du même nom, arguments en `camelCase` côté JS (convention Tauri : `sessionId`, `connectionId`). `tauri.conf.json` : copie de celui de constellation avec `productName` `Meridian`, `identifier` `com.julesbourin.meridian`, fenêtre 1440×860 (min 1000×560), `titleBarStyle: "Overlay"`, `hiddenTitle`, CSP des contraintes globales. Plugin `tauri-plugin-dialog` enregistré, permission `dialog:allow-open` dans `capabilities/default.json`. `package.json` : scripts `dev`, `build`, `test` comme constellation, `@tauri-apps/cli` 2.

- [ ] **Step 1: Écrire les tests qui échouent**

```rust
#[tokio::test] async fn connect_and_browse_sqlite() {
    let d = tempdir(); let st = AppState::load(d.path().into());
    let c = st.save_connection(sqlite_cfg(fixture_with_table("users", 5))).unwrap();
    let sid = st.connect(&c.id).await.unwrap();
    let objs = st.list_objects(&sid, "main").await.unwrap();
    assert_eq!(objs[0].objects[0].name, "users");
    let p = st.get_page(&sid, page_query("users", 0, 300)).await.unwrap();
    assert_eq!(p.rows.len(), 5);
    assert_eq!(st.count_rows(&sid, table("users")).await.unwrap(), 5);
}
#[tokio::test] async fn connect_unknown_id_is_not_found() {
    let e = AppState::load(tempdir().path().into()).connect("nope").await.unwrap_err();
    assert_eq!(e.code, "not_found");
}
#[tokio::test] async fn error_message_is_readable() {
    // connexion SQLite vers un fichier absent → code "connection", message contient le chemin
}
```

- [ ] **Step 2: Vérifier l'échec** — `cargo test -p meridian` · Expected: compilation KO.
- [ ] **Step 3: Implémenter** `state.rs`, `commands.rs`, `lib.rs` (`.manage(AppState::load(data_dir()))`, `.plugin(tauri_plugin_dialog::init())`, `generate_handler!` de toutes les commandes), `main.rs`, config.
- [ ] **Step 4: Vérifier** — `cargo test --workspace` PASS ; puis `cd apps/desktop && npm install && npx tauri dev` · Expected: une fenêtre « Meridian » s'ouvre.
- [ ] **Step 5: Commit** — `git commit -m "feat(desktop): add Tauri shell and commands"`

---

### Task 7: Style, logo et écran d'accueil des connexions

**Files:**
- Create: `apps/desktop/ui/styles/tokens.css` (copie exacte de constellation), `apps/desktop/ui/styles/app.css`, `apps/desktop/ui/assets/logo.svg`, `apps/desktop/ui/js/{api.js,main.js,connections-model.js}`, `apps/desktop/ui/js/views/{home.js,connection-sheet.js}`
- Modify: `apps/desktop/ui/index.html`
- Test: `apps/desktop/ui/tests/connections-model.test.js`

**Interfaces:**
- Consumes: commandes de la Task 6 via `window.__TAURI__.core.invoke`.
- Produces:
  ```js
  // api.js — une fonction par commande, mêmes noms en camelCase :
  export const api = { listConnections, saveConnection, deleteConnection, listGroups, saveGroup, deleteGroup,
                       connect, disconnect, listDatabases, listObjects, getPage, countRows, pickSqliteFile };
  // pickSqliteFile() → chemin ou null (window.__TAURI__.dialog.open, filtre .db/.sqlite/.sqlite3/.db3 + « Tous »)
  // connections-model.js
  export function groupConnections(connections, groups)
    // → [{ group: {id,name} | null, connections: [...] }] : groupes triés par nom (locale fr),
    //   connexions triées par nom, section « Sans groupe » (group: null) en dernier, groupes vides inclus
  ```
  Écran d'accueil : logo + « Meridian » en serif (`--font-serif`), liste par groupe, pastille de couleur, double-clic = ouvrir, bouton « Nouvelle connexion » qui ouvre une feuille (sheet, style constellation) : nom, moteur (seul SQLite actif ; Postgres/MySQL grisés « bientôt »), fichier (bouton « Choisir… »), groupe, couleur (6 couleurs vives de `tokens.css`). Erreur de connexion → toast.
  Logo : reprendre la silhouette de l'étoile filante de constellation (`apps/desktop/ui/assets/logo.png` du repo constellation) et la poser sur un arc de méridien (fin trait courbe) ; SVG monochrome `currentColor`.

- [ ] **Step 1: Écrire les tests qui échouent**

```js
test('groupe et trie, sans-groupe en dernier', () => {
  const r = groupConnections(
    [{id:'1',name:'zeta',group_id:null},{id:'2',name:'Alpha',group_id:'g'},{id:'3',name:'beta',group_id:'g'}],
    [{id:'g',name:'Prod'},{id:'h',name:'Archives'}]);
  assert.deepEqual(r.map(s => s.group?.name ?? null), ['Archives','Prod',null]);
  assert.deepEqual(r[1].connections.map(c => c.name), ['Alpha','beta']);
});
test('connexion dont le groupe a disparu → sans groupe', () => { /* group_id:'x' inconnu → section null */ });
```

- [ ] **Step 2: Vérifier l'échec** — `cd apps/desktop && npm test` · Expected: FAIL (module absent).
- [ ] **Step 3: Implémenter** le modèle, puis les vues et le style.
- [ ] **Step 4: Vérifier** — `npm test` PASS ; `npx tauri dev` : créer une connexion vers un fichier SQLite, la voir dans la liste, la relancer après redémarrage de l'app (persistance).
- [ ] **Step 5: Commit** — `git commit -m "feat(ui): add home screen, connection sheet and logo"`

---

### Task 8: Sidebar, onglets et grille paginée

**Files:**
- Create: `apps/desktop/ui/js/grid-model.js`, `apps/desktop/ui/js/tabs-model.js`, `apps/desktop/ui/js/format.js`, `apps/desktop/ui/js/views/{workspace.js,sidebar.js,tabs.js,grid.js,statusbar.js}`
- Test: `apps/desktop/ui/tests/{grid-model,tabs-model,format}.test.js`

**Interfaces:**
- Consumes: `api.getPage`, `api.countRows`, `api.listObjects`, `api.listDatabases`.
- Produces:
  ```js
  // grid-model.js
  export function createGridModel({ fetchPage, fetchCount, pageSize = 300 })
  // fetchPage(offset, limit, sort) → Promise<Page> ; fetchCount() → Promise<number>
  // model.ensureRange(first, last) → Promise ; charge les pages manquantes, une seule requête en vol par page
  // model.rowAt(i) → Array<Value> | undefined
  // model.rowCount → nombre de lignes connues (offset max chargé + has_more ? 1 : 0)
  // model.total → number | null (null tant que fetchCount n'a pas répondu)
  // model.columns → Column[]
  // model.toggleSort(column) → cycle aucun → ASC → DESC → aucun ; vide le cache ; tri à une colonne
  // model.sort → Sort[]
  // model.onChange(cb)
  // tabs-model.js
  export function createTabs()  // open({ key, title, kind }) réutilise l'onglet de même key ; close(key) active le voisin de droite, sinon gauche ; active ; list
  // format.js
  export function formatCell(value) // → { text, cls } : Null → {text:'NULL', cls:'null'} ; Bytes → '‹2 octets›' ;
                                    //   Json → JSON compact ; Text > 500 car. tronqué avec '…' ; Int → chaîne telle quelle
  ```
  Vue : sidebar (recherche qui filtre par nom, insensible à la casse et aux accents ; icônes table/vue lucide comme constellation), clic sur une table → onglet ; grille virtualisée (seules les lignes visibles + marge sont dans le DOM, hauteur de ligne fixe), en-têtes cliquables pour trier (flèche ▲/▼), NULL en gris italique ; barre d'état : « 300 / 1 204 lignes » puis total à l'arrivée du comptage ; ⌘W ferme l'onglet.

- [ ] **Step 1: Écrire les tests qui échouent**

```js
test('grid_renders_before_count_resolves', async () => {
  let resolveCount; const m = createGridModel({ fetchPage: fakePages(1000), fetchCount: () => new Promise(r => resolveCount = r) });
  await m.ensureRange(0, 50);
  assert.equal(m.rowAt(0)[0].v, '0'); assert.equal(m.total, null);
  resolveCount(1000); await tick(); assert.equal(m.total, 1000);
});
test('pas de requête en double pour une page en vol', async () => {
  const fp = spyPages(1000); const m = createGridModel({ fetchPage: fp, fetchCount: async () => 1000 });
  await Promise.all([m.ensureRange(0, 10), m.ensureRange(5, 20)]); assert.equal(fp.calls.length, 1);
});
test('ensureRange au-delà de la première page charge la page 2', async () => { /* ensureRange(310,320) → offset 300 */ });
test('toggleSort cycle et vide le cache', async () => {
  /* toggleSort('id') → [{column:'id',descending:false}] ; encore → descending:true ; encore → [] ; rowAt(0) undefined après chaque */
});
test('une réponse de page arrivée après un changement de tri est ignorée', async () => { /* tri pendant fetch lent → pas de mélange */ });
test('fermer un onglet active le voisin de droite', () => { /* a,b,c actif b ; close b → c */ });
test('formatCell', () => {
  assert.deepEqual(formatCell({t:'Null'}), {text:'NULL', cls:'null'});
  assert.equal(formatCell({t:'Bytes', v:{len:2, preview_hex:'00ff'}}).text, '‹2 octets›');
  assert.equal(formatCell({t:'Text', v:'x'.repeat(600)}).text.length, 501);
});
```

- [ ] **Step 2: Vérifier l'échec** — `npm test` · Expected: FAIL.
- [ ] **Step 3: Implémenter** les modèles, puis les vues.
- [ ] **Step 4: Vérifier** — `npm test` PASS ; `cargo test --workspace` PASS ; `npx tauri dev` avec une base SQLite de 1 million de lignes (générée par `crates/core/examples/make_big_sqlite.rs`, à créer dans cette tâche : `cargo run -p meridian-core --example make_big_sqlite -- /tmp/big.db 1000000`) : la grille s'affiche en moins d'une seconde, le défilement charge les pages, le tri fonctionne.
- [ ] **Step 5: Commit** — `git commit -m "feat(ui): add sidebar, tabs and paged grid"`

---

## Vérification de fin d'étape

```bash
cargo test --workspace && (cd apps/desktop && npm test) && (cd apps/desktop && npx tauri dev)
```
Attendu : tous les tests verts ; dans l'app, ouvrir un fichier SQLite, parcourir ses tables, trier, défiler sur 1 M de lignes sans gel.
