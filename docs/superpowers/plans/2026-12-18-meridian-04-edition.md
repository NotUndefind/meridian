# Meridian — Étape 4 : filtres, édition en brouillon, copie, inspecteur

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Corriger des données au quotidien : filtrer une table côté serveur, éditer des cellules et ajouter / dupliquer / supprimer des lignes dans un brouillon validé par ⌘S en une transaction, copier une sélection en TSV / CSV / JSON / `INSERT`, et voir la ligne sélectionnée dans un inspecteur.

**Architecture:** Le core gagne `Filter` (dans `PageQuery` et `count`) et `Change` (Update / Insert / Delete). Toute valeur saisie voyage en **texte** (`Option<String>`, `None` = NULL) et c'est le serveur qui la convertit vers le type de la colonne : PostgreSQL reçoit des paramètres au format texte dont il déduit le type, MySQL et SQLite convertissent implicitement. `sql/build.rs` produit le `WHERE` paramétré et les requêtes de modification ; chaque driver lie les paramètres, lit la clé primaire et applique une liste de `Change` dans une transaction qui exige exactement 1 ligne touchée par Update/Delete. Côté UI, trois modèles purs testés (`filters-model`, `draft-model`, `selection-model` + `copy-format`) et des vues qui les branchent.

**Tech Stack:** existant + `bytes` 1 (encodage des paramètres texte PostgreSQL via `ToSql::encode_format`). Aucune dépendance front nouvelle.

**Spec:** `docs/superpowers/specs/2026-12-17-meridian-design.md` (§2 Données, §5.1, §5.3 « Éditer », §8 « Opérateurs de filtre », « Types éditables », « NULL vs vide », anti-objectifs).

## État de départ (fin de l'étape 3, `main` à jour)

- `trait Driver` : `dialect`, `databases`, `objects`, `page`, `count(&TableRef)` (`crates/core/src/driver/mod.rs`).
- `PageQuery { table, sort, offset, limit }` ; `Built { sql, params: Vec<Value> }` jamais utilisé avec des paramètres (`sql/build.rs`).
- PG lit chaque colonne en `::text` via `select_page_projected` ; MySQL en `Plain` ; SQLite en `SELECT *` avec `select_page`.
- Pool PG par `(base, Purpose)` avec `Browse` et `Count` ; MySQL : pool `mysql_async` de 4 ; SQLite : `conn` + `count_conn` en lecture seule.
- UI : `grid-model.js` (cache de pages, `toggleSort`, comptage lancé une seule fois à la création), `views/grid.js` (lecture seule, pas de sélection), `views/workspace.js` (une grille par onglet), pas d'inspecteur.
- Tauri : `get_page`, `count_rows(session_id, table)`.

## Décisions de cette étape (choix Claude, à valider en relecture)

1. **Conversion de type côté serveur sans nom de type** : au lieu de `$1::type` (spec §8), PG reçoit les paramètres au format texte et déduit leur type du contexte (`"col" = $1`, `SET "col" = $1`). Même résultat, et marche pour les enums d'un autre schéma et les domaines sans connaître leur nom.
2. **`contient` insensible à la casse** partout : `ILIKE` en PG ; `LIKE` en MySQL (collation) et SQLite (déjà insensible pour l'ASCII).
3. **Ordre d'application** dans la transaction : suppressions, puis modifications, puis insertions (libère les valeurs uniques avant de les réutiliser).
4. **Ligne introuvable** : chaque Update/Delete doit toucher exactement 1 ligne, sinon rollback complet et message « La ligne … n'existe plus ou a changé ».
5. **Dupliquer** copie toutes les colonnes **sauf la clé primaire** (laissée à `DEFAULT`).
6. **Nouvelle ligne** : cellules non saisies = `DEFAULT` (non envoyées) ; affichées en gris « DEFAULT ». Les nouvelles lignes s'affichent en haut de la grille.
7. **⌘Z** jette tout le brouillon (spec §2), hors des champs de saisie où ⌘Z garde son sens natif.
8. **Brouillon non vide** : trier, filtrer, fermer l'onglet ou se déconnecter demande confirmation (« Jeter les modifications ? »). Changer d'onglet garde le brouillon.
9. **Copie** : valeurs telles qu'en base (pas celles du brouillon), seulement les lignes en mémoire ; une sélection qui touche des lignes non chargées est refusée avec un message. `INSERT` refusé si la sélection contient du binaire ou un tableau.
10. **Comptage filtré** : toujours exact (`COUNT(*)` avec le `WHERE`) ; l'estimation PG ne sert que sans filtre.
11. **Table sans clé primaire** (y compris les tables SQLite `rowid` sans `PRIMARY KEY`) et vues : lecture seule, bandeau « Lecture seule : … ».

## Global Constraints

- Libellés de l'interface en français.
- Jamais de valeur interpolée dans le SQL : identifiants via `quote_ident`, valeurs en paramètres.
- Valeur saisie : `Option<String>`, `None` = NULL ; la chaîne vide `""` reste une chaîne vide (jamais NULL).
- Opérateurs de filtre (spec §8), libellés exacts : `=`, `≠`, `<`, `≤`, `>`, `≥`, `contient`, `ne contient pas`, `commence par`, `finit par`, `est NULL`, `n'est pas NULL`, `dans (liste)`. Règles combinées en ET.
- `dans (liste)` : valeurs séparées par des virgules, espaces autour retirés, éléments vides ignorés ; liste vide → aucune ligne.
- Motifs `LIKE` : caractère d'échappement `!` (`ESCAPE '!'`), `!`, `%`, `_` échappés.
- Types éditables : texte, nombres, booléens, dates/heures, uuid, enum, JSON (validé avant envoi). Tableaux, binaire, `Unknown` : lecture seule, infobulle « Type non éditable ».
- Booléen saisi normalisé en `"1"` / `"0"` (accepté par PG, MySQL, SQLite).
- `apply` : une transaction ; toute erreur → rollback, brouillon conservé, erreur affichée.
- Tests Docker : `#[ignore = "docker"]` ; chaque test d'écriture crée sa propre table (`DROP TABLE IF EXISTS` puis `CREATE`), jamais les tables de fixtures.
- Commits sans ligne `Co-Authored-By` ni mention d'IA.

## Review Focus

1. **MySQL, valeur réécrite à l'identique** (`UPDATE … SET x = 'a'` alors que `x` vaut déjà `'a'`) → MySQL renvoie 0 ligne *modifiée* ; sans `CLIENT_FOUND_ROWS` la sauvegarde échouerait à tort. Test : Task 5 `update_with_same_value_is_found`.
2. **Ligne supprimée ou clé changée par quelqu'un d'autre depuis le chargement** → rollback complet, rien d'enregistré, message clair. Tests : Task 3 `apply_rolls_back_when_row_is_gone`, Task 4 `pg_apply_rolls_back_when_row_is_gone`.
3. **Valeur invalide pour le type** (`abc` dans un `int`) au milieu d'un lot → aucune des modifications du lot n'est appliquée. Test : Task 4 `invalid_value_rolls_back_whole_batch`.
4. **`%`, `_`, `!` dans un filtre `contient`** → recherchés littéralement. Tests : Task 1 `like_pattern_escapes_wildcards`, Task 3 `contains_matches_wildcards_literally`.
5. **Clé primaire `bigint` > 2^53** → la ligne visée est exactement la bonne. Tests : Task 2 `key_text_keeps_big_ints`, Task 4 `update_by_big_int_key`.

Couverts par ailleurs : NULL vs chaîne vide (Task 2 `assign_empty_string_is_not_null`, Task 8 `vider une cellule texte donne ''`) ; brouillon non vide avant tri/filtre/fermeture (Task 11, vérification manuelle).

---

## Ordre et parallélisation

```
T1 ── T2 ── T3 ──┬─ T4 ──┐
                 ├─ T5 ──┼─ T6 ──┐
T7 ─┐            │       │       │
T8 ─┼────────────┴───────┴───────┴─ T10 ── T11
T9 ─┘
```

T7, T8, T9 (JS pur) peuvent démarrer tout de suite, en parallèle du core. T4 ‖ T5 après T3.

---

### Task 1: Filtres dans le modèle et le SQL

**Files:**
- Modify: `crates/core/src/model.rs`, `crates/core/src/sql/build.rs`, `crates/core/src/sql/dialect.rs`, `crates/core/src/sql/mod.rs`
- Modify (compilation) : `crates/core/src/driver/{sqlite,postgres,mysql}.rs`, tests qui construisent `PageQuery` (ajout `filters: vec![]`)

**Interfaces:**
- Produces:
  ```rust
  // model.rs
  #[serde(rename_all = "snake_case")]
  pub enum FilterOp { Eq, Ne, Lt, Le, Gt, Ge, Contains, NotContains, StartsWith, EndsWith, IsNull, IsNotNull, In }
  pub struct Filter { pub column: String, pub op: FilterOp, #[serde(default)] pub value: String }
  pub struct PageQuery { /* … */ #[serde(default)] pub filters: Vec<Filter> }
  // sql/build.rs
  pub type Param = Option<String>;
  pub struct Built { pub sql: String, pub params: Vec<Param> }   // remplace Vec<Value>
  pub fn like_pattern(op: FilterOp, value: &str) -> String;      // « %a!%b% » pour Contains
  pub fn select_page(d, q) -> Built;                             // + WHERE
  pub fn select_page_projected(d, q, columns) -> Built;          // + WHERE (colonnes qualifiées `_t`)
  pub fn count_rows(d: &dyn Dialect, t: &TableRef, filters: &[Filter]) -> Built;
  // dialect.rs
  fn like_op(&self) -> &'static str { "LIKE" }   // Postgres : "ILIKE"
  ```

Forme du `WHERE` (placeholders numérotés dans l'ordre, `<c>` = colonne quotée, qualifiée par `_t` dans la version projetée) :

| Op | SQL |
|---|---|
| Eq…Ge | `<c> = $n` / `<>` / `<` / `<=` / `>` / `>=` |
| Contains, StartsWith, EndsWith | `text_cast(<c>) <like_op> $n ESCAPE '!'` |
| NotContains | `NOT (text_cast(<c>) <like_op> $n ESCAPE '!')` |
| IsNull / IsNotNull | `<c> IS NULL` / `<c> IS NOT NULL` (pas de paramètre) |
| In | `<c> IN ($n, $n+1, …)` ; liste vide → `1 = 0` |

Règles jointes par ` AND `, `WHERE` placé avant `ORDER BY`.

- [ ] **Step 1: Write the failing tests** (`sql/build.rs`, module `tests`)

```rust
#[test]
fn like_pattern_escapes_wildcards() {
    assert_eq!(like_pattern(FilterOp::Contains, "50%_off!"), "%50!%!_off!!%");
    assert_eq!(like_pattern(FilterOp::StartsWith, "ab"), "ab%");
    assert_eq!(like_pattern(FilterOp::EndsWith, "ab"), "%ab");
}

#[test]
fn filters_build_where_with_numbered_params() {
    // Postgres, table public.users, filtres : email contient "@g", age ≥ "18", deleted_at est NULL
    let b = select_page(&Postgres, &q);
    assert_eq!(b.sql, concat!(
        r#"SELECT * FROM "public"."users" WHERE "email"::text ILIKE $1 ESCAPE '!' "#,
        r#"AND "age" >= $2 AND "deleted_at" IS NULL LIMIT 301 OFFSET 0"#));
    assert_eq!(b.params, vec![Some("%@g%".into()), Some("18".into())]);
}

#[test]
fn in_list_splits_trims_and_skips_empty() {
    // MySQL, `id` dans " 1, 2 ,,3 "
    assert!(b.sql.contains("`id` IN (?, ?, ?)"));
    assert_eq!(b.params, vec![Some("1".into()), Some("2".into()), Some("3".into())]);
}

#[test]
fn empty_in_list_matches_nothing() { /* `id` dans " , " → contient "WHERE 1 = 0", params vides */ }

#[test]
fn not_contains_wraps_in_not() { /* SQLite → `NOT ("n" LIKE ? ESCAPE '!')` */ }

#[test]
fn projected_select_qualifies_where_before_order_by() {
    // Postgres, filtre id = "7", tri id DESC → `… FROM "public"."t" AS "_t" WHERE "_t"."id" = $1 ORDER BY "_t"."id" DESC LIMIT 301 OFFSET 0`
}

#[test]
fn count_rows_with_filters() {
    // SQLite, filtre label commence par "a" → `SELECT COUNT(*) FROM "main"."t" WHERE "label" LIKE ? ESCAPE '!'`, params ["a%"]
}

#[test]
fn filter_json_shape() {
    let f: Filter = serde_json::from_value(json!({"column":"x","op":"not_contains","value":"a"})).unwrap();
    assert_eq!(f.op, FilterOp::NotContains);
    let f: Filter = serde_json::from_value(json!({"column":"x","op":"is_null"})).unwrap();
    assert_eq!(f.value, "");
}
```

- [ ] **Step 2: Run** `cargo test -p meridian-core --lib sql::` — Expected: FAIL (types absents).
- [ ] **Step 3: Implement** les types, `like_op`, `like_pattern`, une fonction privée `where_clause(d, filters, qualifier: Option<&str>, params: &mut Vec<Param>) -> String` partagée par `select_page`, `select_page_projected` et `count_rows`. Les drivers compilent en passant `&[]` à `count_rows` et en ignorant encore `built.params` (branchés en Task 3–5).
- [ ] **Step 4: Run** `cargo test -p meridian-core --lib` — Expected: PASS (anciens tests compris).
- [ ] **Step 5: Commit** `feat(core): build parameterized WHERE clauses from filters`

---

### Task 2: Modifications (`Change`) en SQL

**Files:**
- Modify: `crates/core/src/model.rs`, `crates/core/src/sql/build.rs`, `crates/core/src/sql/dialect.rs`, `crates/core/src/sql/mod.rs`

**Interfaces:**
- Consumes: `Built`, `Param`, `qualified_table` (Task 1).
- Produces:
  ```rust
  // model.rs — JSON : {"kind":"update","key":[{"column":"id","value":{"t":"Int","v":"1"}}],"set":[{"column":"n","value":"x"}]}
  pub struct KeyPart { pub column: String, pub value: Value }
  pub struct Assign { pub column: String, pub value: Option<String> } // None = NULL
  #[serde(tag = "kind", rename_all = "lowercase")]
  pub enum Change {
      Update { key: Vec<KeyPart>, set: Vec<Assign> },
      Insert { values: Vec<Assign> },
      Delete { key: Vec<KeyPart> },
  }
  // sql/build.rs
  pub fn key_text(v: &Value) -> Result<String>;
  pub fn build_change(d: &dyn Dialect, t: &TableRef, c: &Change) -> Result<Built>;
  // dialect.rs
  fn insert_default_values(&self, table: &str) -> String; // `INSERT INTO t DEFAULT VALUES` ; MySql : `INSERT INTO t () VALUES ()`
  ```

`key_text` : `Int` → décimal, `Bool` → `"1"`/`"0"`, `Float` → `to_string()`, `Decimal|Text|Date|Time|Timestamp|Uuid` → la chaîne ; `Null` → `Invalid("Clé primaire NULL")` ; `Json|Bytes|Array|Unknown` → `Unsupported("Clé primaire de type non pris en charge")`.

SQL produit :
- Update : `UPDATE <t> SET <c1> = $1, <c2> = $2 WHERE <k1> = $3 AND <k2> = $4`
- Delete : `DELETE FROM <t> WHERE <k1> = $1`
- Insert : `INSERT INTO <t> (<c1>, <c2>) VALUES ($1, $2)` ; sans colonne → `insert_default_values`.
- Update sans `set` ou Update/Delete sans `key` → `Invalid`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn key_text_keeps_big_ints() {
    assert_eq!(key_text(&Value::Int(9007199254740993)).unwrap(), "9007199254740993");
    assert_eq!(key_text(&Value::Bool(true)).unwrap(), "1");
    assert!(matches!(key_text(&Value::Null), Err(CoreError::Invalid(_))));
    assert!(matches!(key_text(&Value::Bytes { len: 1, preview_hex: "00".into() }), Err(CoreError::Unsupported(_))));
}

#[test]
fn update_sets_then_keys() {
    // Postgres, public.t, key id=Int(7), set name="Zoé", note=None
    assert_eq!(b.sql, r#"UPDATE "public"."t" SET "name" = $1, "note" = $2 WHERE "id" = $3"#);
    assert_eq!(b.params, vec![Some("Zoé".into()), None, Some("7".into())]);
}

#[test]
fn assign_empty_string_is_not_null() { /* set name = Some("") → params[0] == Some("") */ }

#[test]
fn delete_with_composite_key() { /* MySQL shop.t, key a=Int(1), b=Text("x") → "DELETE FROM `shop`.`t` WHERE `a` = ? AND `b` = ?" */ }

#[test]
fn insert_with_and_without_columns() {
    // SQLite : `INSERT INTO "main"."t" ("n") VALUES (?)` ; sans colonne : `INSERT INTO "main"."t" DEFAULT VALUES`
    // MySQL sans colonne : "INSERT INTO `shop`.`t` () VALUES ()"
}

#[test]
fn update_without_set_or_key_is_invalid() { /* deux cas → CoreError::Invalid */ }

#[test]
fn change_json_shape() { /* désérialise l'exemple JSON de l'interface ci-dessus ; "value":null → None */ }
```

- [ ] **Step 2: Run** `cargo test -p meridian-core --lib sql::build` — Expected: FAIL.
- [ ] **Step 3: Implement** les types, `key_text`, `insert_default_values`, `build_change`.
- [ ] **Step 4: Run** `cargo test -p meridian-core --lib` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): build UPDATE/INSERT/DELETE statements from changes`

---

### Task 3: Trait `Driver` étendu + SQLite complet

**Files:**
- Modify: `crates/core/src/driver/mod.rs`, `crates/core/src/model.rs`, `crates/core/src/driver/sqlite.rs`
- Modify (stubs temporaires) : `crates/core/src/driver/{postgres,mysql}.rs`
- Modify: `apps/desktop/src-tauri/src/state.rs` (appel `count(&table, &[])` pour compiler)
- Test: `crates/core/tests/sqlite_driver.rs`

**Interfaces:**
- Consumes: Tasks 1–2.
- Produces:
  ```rust
  pub struct Column { pub name: String, pub type_name: String, pub editable: bool }
  #[async_trait]
  pub trait Driver: Send + Sync {
      // … existant …
      async fn count(&self, t: &TableRef, filters: &[Filter]) -> Result<RowCount>;
      /// Colonnes de la clé primaire, dans l'ordre ; vide pour une vue ou une table sans clé.
      async fn primary_key(&self, t: &TableRef) -> Result<Vec<String>>;
      /// Applique `changes` dans l'ordre, en une transaction. Update/Delete doivent
      /// toucher exactement 1 ligne, sinon rollback et `CoreError::Query`.
      async fn apply(&self, t: &TableRef, changes: &[Change]) -> Result<()>;
  }
  /// Message commun quand une ligne visée n'est pas trouvée.
  pub fn row_gone_error(index: usize) -> CoreError; // Query("La ligne n° {index+1} du lot n'existe plus ou a changé : rien n'a été enregistré.")
  ```

SQLite :
- `page` / `count` lient `built.params` (`rusqlite::params_from_iter`, `Option<String>` → TEXT ou NULL).
- `editable` : faux si le type déclaré (minuscules) contient `blob`, vrai sinon.
- `primary_key` : `PRAGMA "<schema>".table_info("<name>")` (identifiants quotés), colonnes `pk > 0` triées par `pk`.
- `apply` : `conn.unchecked_transaction()`, `execute` de chaque `build_change` ; nombre de lignes ≠ 1 pour Update/Delete → `row_gone_error(i)` ; `commit` seulement si tout passe (le drop de la transaction fait le rollback). `changes` vide → `Ok(())` sans transaction.
- PG et MySQL (provisoire, remplacé en Task 4/5) : `count` renvoie `Unsupported("Filtres pas encore pris en charge")` si `filters` non vide ; `primary_key` → `Ok(vec![])` ; `apply` → `Unsupported`; `editable: false`.

- [ ] **Step 1: Write the failing tests** (`crates/core/tests/sqlite_driver.rs`, table `t(id INTEGER PRIMARY KEY, n TEXT, k INTEGER, b BLOB)` remplie de `(1,'a50%x',1,x'00')`, `(2,'b',2,NULL)`, `(3,NULL,3,NULL)`)

```rust
#[tokio::test] async fn filters_page_and_count() {
    // k ≥ "2" → ids [2,3] ; count(&t, &filters).rows == 2
}
#[tokio::test] async fn contains_matches_wildcards_literally() {
    // n contient "0%" → [1] ; n contient "_" → []
}
#[tokio::test] async fn is_null_and_in() { /* n est NULL → [3] ; id dans "1,3" → [1,3] */ }
#[tokio::test] async fn primary_key_and_editable_columns() {
    // primary_key == ["id"] ; table sans clé `CREATE TABLE nokey(x)` → [] ; vue → []
    // page.columns : editable == [true, true, true, false]
}
#[tokio::test] async fn apply_update_insert_delete_in_one_go() {
    // [Delete id=3, Update id=1 set n="z", Insert n="new" k="9"] → lignes (1,'z'),(2,'b'),(4,'new')
}
#[tokio::test] async fn apply_rolls_back_when_row_is_gone() {
    // [Update id=1 set n="ok", Update id=99 set n="x"] → Err(Query) contenant "n° 2" ; la ligne 1 garde "a50%x"
}
#[tokio::test] async fn apply_sets_null_and_empty_string() {
    // Update id=2 set n=None puis id=1 set n=Some("") → n IS NULL pour 2, n = '' pour 1
}
```

- [ ] **Step 2: Run** `cargo test -p meridian-core --test sqlite_driver` — Expected: FAIL (méthodes absentes).
- [ ] **Step 3: Implement** le trait, `row_gone_error`, SQLite complet, stubs PG/MySQL, `state.rs` passe `&[]`.
- [ ] **Step 4: Run** `cargo test --workspace` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): filters, primary key and transactional apply for SQLite`

---

### Task 4: PostgreSQL — filtres, clé primaire, `apply`

**Files:**
- Modify: `Cargo.toml` (workspace : `bytes = "1"`), `crates/core/Cargo.toml`, `crates/core/src/driver/postgres.rs`
- Modify: `crates/core/tests/common/mod.rs` (+ `pg_batch`)
- Test: `crates/core/tests/postgres_driver.rs`

**Interfaces:**
- Consumes: trait de Task 3, `build_change`, `count_rows(d, t, filters)`.
- Produces: `pub async fn pg_batch(sql: &str)` dans `tests/common` (connexion `tokio_postgres` directe sur `pg_config()`, `NoTls`).

Comportement :
- Paramètres : type privé `TextParam<'a>(Option<&'a str>)` qui implémente `ToSql` : `accepts` → toujours vrai, `encode_format` → `Format::Text`, `to_sql` écrit les octets UTF-8 (ou `IsNull::Yes`), `to_sql_checked!()`. Le serveur en déduit le type.
- `page` / `count` : passent `built.params` en `&[&(dyn ToSql + Sync)]`. `count` avec filtres : pas d'estimation, `COUNT(*)` exact.
- `editable` : vrai si le type de base (domaine déroulé) n'est ni `bytea` ni un tableau et que `is_scalar` le reconnaît.
- `primary_key` :
  ```sql
  SELECT a.attname FROM pg_index i
  JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey)
  WHERE i.indrelid = to_regclass($1) AND i.indisprimary
  ORDER BY array_position(i.indkey::int2[], a.attnum)
  ```
  avec `$1 = qualified_table(&Postgres, t)`.
- `apply` : nouveau `Purpose::Write` (client dédié, pour que les lectures en cours ne tombent pas dans la transaction) + `write_lock: tokio::sync::Mutex<()>` tenu pendant tout `apply`. `BEGIN` → chaque `execute` → nombre ≠ 1 sur Update/Delete → `ROLLBACK` + `row_gone_error(i)` ; erreur SQL → `ROLLBACK` + `query_err` ; sinon `COMMIT`.

- [ ] **Step 1: Write the failing tests** (Docker ; chaque test crée sa table)

```rust
#[tokio::test] #[ignore = "docker"] async fn pg_filters_cast_on_server() {
    // tricky : at ≥ "2026-01-01" → [1] ; m = "ok" (enum) → [1] ; j contient "🚀" → [1] ; e (domaine) = "a@b.fr" → [1]
    // count avec filtre id = "2" → RowCount { rows: 1, estimated: false }
}
#[tokio::test] #[ignore = "docker"] async fn pg_filtered_count_is_exact_on_big_table() {
    // big : id ≤ "10" → RowCount { rows: 10, estimated: false }
}
#[tokio::test] #[ignore = "docker"] async fn pg_primary_key_and_editable() {
    // tricky → ["id"] ; v_tricky → [] ; billing.invoices → []
    // editable : id, j, u, big, at, m, e, f, order → true ; tags, nums, b, iv → false
}
#[tokio::test] #[ignore = "docker"] async fn pg_apply_casts_text_values() {
    // edit_cast(id int8 PK, j jsonb, u uuid, at timestamptz, flag bool, m mood DEFAULT 'ok')
    // Insert {id:"1", j:"{\"a\":1}", u:"a0eebc99-…", at:"2026-01-02 03:04:05+00", flag:"1"} puis relit la page :
    // j == Json({"a":1}), flag == Bool(true), m == Text("ok")
}
#[tokio::test] #[ignore = "docker"] async fn update_by_big_int_key() {
    // edit_big(id int8 PK, n text) avec 9007199254740993 et 9007199254740992
    // Update key Int(9007199254740993) set n="x" → seule cette ligne vaut "x"
}
#[tokio::test] #[ignore = "docker"] async fn invalid_value_rolls_back_whole_batch() {
    // edit_bad(id int PK, k int) : [Update id=1 set k="5", Update id=2 set k="abc"] → Err(Query) ; k de la ligne 1 inchangé
}
#[tokio::test] #[ignore = "docker"] async fn pg_apply_rolls_back_when_row_is_gone() { /* Delete id=99 → Err contenant "n'existe plus" */ }
```

- [ ] **Step 2: Run** `docker compose -f docker-compose.test.yml up -d --wait && cargo test -p meridian-core --test postgres_driver -- --ignored` — Expected: FAIL.
- [ ] **Step 3: Implement** `TextParam`, `Purpose::Write`, `write_lock`, les trois méthodes et `editable`.
- [ ] **Step 4: Run** la même commande, puis `cargo test --workspace` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): filters, primary key and transactional apply for PostgreSQL`

---

### Task 5: MySQL / MariaDB — filtres, clé primaire, `apply`

**Files:**
- Modify: `crates/core/src/driver/mysql.rs`, `crates/core/tests/common/mod.rs` (+ `mysql_batch(cfg, sql)`)
- Test: `crates/core/tests/mysql_driver.rs`

**Interfaces:**
- Consumes: trait de Task 3.
- Produces: `pub async fn mysql_batch(cfg: (ConnectionConfig, Option<String>), sql: &str)` dans `tests/common`.

Comportement :
- `pool_opts` : `.client_found_rows(true)` (une valeur réécrite à l'identique compte comme ligne trouvée).
- Paramètres : `Params::Positional`, `Some(s)` → `mysql_async::Value::Bytes(s.into_bytes())`, `None` → `Value::NULL` ; `params` vide → `()`.
- `editable` : faux si `is_binary(col)` (binaire, BIT, GEOMETRY) ou type `vector`.
- `primary_key` : `information_schema.KEY_COLUMN_USAGE` où `CONSTRAINT_NAME = 'PRIMARY'`, `TABLE_SCHEMA = COALESCE(?, DATABASE())`, `TABLE_NAME = ?`, trié par `ORDINAL_POSITION`.
- `apply` : connexion du pool, `start_transaction(TxOpts::default())`, `exec_drop` puis `affected_rows()` ; ≠ 1 sur Update/Delete → `rollback` + `row_gone_error(i)` ; sinon `commit`.

- [ ] **Step 1: Write the failing tests** (Docker, MySQL **et** MariaDB comme les tests existants)

```rust
#[tokio::test] #[ignore = "docker"] async fn mysql_filters() {
    // tricky : ubig = "18446744073709551615" → [1] ; e = "ok" → [1] ; s contient "ÉMOJI" → [1] (collation insensible) ; at IS NULL → [2]
}
#[tokio::test] #[ignore = "docker"] async fn mysql_primary_key_and_editable() {
    // tricky → ["id"] ; v_tricky → [] ; editable de b == false, de j/at/e/flag == true
}
#[tokio::test] #[ignore = "docker"] async fn update_with_same_value_is_found() {
    // edit_same(id INT PK, n VARCHAR(10)) avec (1,'a') : Update id=1 set n="a" → Ok(())
}
#[tokio::test] #[ignore = "docker"] async fn mysql_apply_batch_and_rollback() {
    // [Insert id="2" n="b", Delete id=1] → lignes [2] ; puis [Update id=2 set n="c", Delete id=99] → Err, n vaut toujours "b"
}
#[tokio::test] #[ignore = "docker"] async fn mysql_insert_default_values() {
    // edit_def(id INT AUTO_INCREMENT PK, n VARCHAR(5) DEFAULT 'x') : Insert { values: [] } → une ligne (1, 'x')
}
```

- [ ] **Step 2: Run** `cargo test -p meridian-core --test mysql_driver -- --ignored` — Expected: FAIL.
- [ ] **Step 3: Implement**.
- [ ] **Step 4: Run** la même commande, puis `cargo test --workspace` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): filters, primary key and transactional apply for MySQL`

---

### Task 6: Commandes Tauri

**Files:**
- Modify: `apps/desktop/src-tauri/src/state.rs`, `apps/desktop/src-tauri/src/commands.rs`, `apps/desktop/src-tauri/src/lib.rs`, `apps/desktop/ui/js/api.js`

**Interfaces:**
- Consumes: trait de Task 3.
- Produces:
  ```rust
  // AppState
  pub async fn count_rows(&self, session_id: &str, table: TableRef, filters: Vec<Filter>) -> Result<RowCount, CommandError>;
  pub async fn primary_key(&self, session_id: &str, table: TableRef) -> Result<Vec<String>, CommandError>;
  pub async fn apply_changes(&self, session_id: &str, table: TableRef, changes: Vec<Change>) -> Result<(), CommandError>;
  // commandes : count_rows(session_id, table, filters: Option<Vec<Filter>>), primary_key(session_id, table), apply_changes(session_id, table, changes)
  ```
  ```js
  api.countRows(sessionId, table, filters = [])
  api.primaryKey(sessionId, table)
  api.applyChanges(sessionId, table, changes)
  ```

`apply_changes` vérifie avant d'appeler le driver : clé primaire vide → `Unsupported("Table sans clé primaire : lecture seule.")` ; chaque `key` d'Update/Delete doit nommer exactement les colonnes de la clé (ensemble égal), sinon `Invalid("La clé ne correspond pas à la clé primaire de la table.")`.

- [ ] **Step 1: Write the failing tests** (`state.rs`, avec `fixture_with_table`)

```rust
#[tokio::test] async fn count_rows_applies_filters() { /* 10 lignes, label = "row3" → rows 1 */ }
#[tokio::test] async fn apply_changes_updates_sqlite() { /* Update id=1 set label="x" puis get_page → "x" */ }
#[tokio::test] async fn apply_changes_refuses_table_without_key() { /* CREATE TABLE nokey(x) → code "unsupported" */ }
#[tokio::test] async fn apply_changes_refuses_key_not_matching_pk() { /* key sur "label" → code "invalid", rien de modifié */ }
```

- [ ] **Step 2: Run** `cargo test -p meridian` — Expected: FAIL.
- [ ] **Step 3: Implement** les méthodes, les commandes, leur enregistrement dans `generate_handler!`, et `api.js`.
- [ ] **Step 4: Run** `cargo test --workspace` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(desktop): commands for filtered count, primary key and applying changes`

---

### Task 7: Modèle des filtres + rechargement de la grille (JS)

**Files:**
- Create: `apps/desktop/ui/js/filters-model.js`, `apps/desktop/ui/tests/filters-model.test.js`
- Modify: `apps/desktop/ui/js/grid-model.js`, `apps/desktop/ui/tests/grid-model.test.js`

**Interfaces:**
- Produces:
  ```js
  // filters-model.js
  export const OPERATORS; // [{ op: 'eq', label: '=', needsValue: true }, … 13 entrées dans l'ordre des Global Constraints ; is_null / is_not_null : needsValue false]
  export function toQuery(rules); // [{ column, op, value }] → règles avec column non vide ; value '' pour les ops sans valeur
  // grid-model.js
  createGridModel({ fetchPage(offset, limit, sort, filters), fetchCount(filters), … })
  model.filters        // tableau courant
  model.setFilters(filters) // vide le cache, invalide la requête en vol, relance le comptage
  model.reload()       // même tri et filtres : vide le cache et relance le comptage (après ⌘S)
  ```

Le comptage est relancé par `setFilters` et `reload` (pas par `toggleSort`, le tri ne change pas le total) ; la réponse d'un comptage d'une génération périmée est ignorée.

- [ ] **Step 1: Write the failing tests**

```js
test('OPERATORS suit la spec', () => {
  assert.deepEqual(OPERATORS.map((o) => o.label), ['=', '≠', '<', '≤', '>', '≥', 'contient', 'ne contient pas',
    'commence par', 'finit par', 'est NULL', "n'est pas NULL", 'dans (liste)']);
});
test('toQuery ignore les règles sans colonne et vide la valeur des ops sans valeur', () => {
  assert.deepEqual(toQuery([{ column: '', op: 'eq', value: 'x' }, { column: 'a', op: 'is_null', value: 'zz' }, { column: 'b', op: 'eq', value: '' }]),
    [{ column: 'a', op: 'is_null', value: '' }, { column: 'b', op: 'eq', value: '' }]);
});
test('setFilters vide le cache et passe les filtres à fetchPage et fetchCount', async () => { /* … */ });
test('le comptage d’une génération périmée est ignoré', async () => { /* fetchCount lent puis setFilters : total = celui du 2e comptage */ });
test('reload garde tri et filtres et redemande les pages', async () => { /* … */ });
```

- [ ] **Step 2: Run** `cd apps/desktop && npm test` — Expected: FAIL.
- [ ] **Step 3: Implement** ; factoriser la remise à zéro de `toggleSort` dans une fonction `reset({ recount })`.
- [ ] **Step 4: Run** `npm test` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): filter model and grid reload`

---

### Task 8: Modèle du brouillon (JS)

**Files:**
- Create: `apps/desktop/ui/js/draft-model.js`, `apps/desktop/ui/tests/draft-model.test.js`

**Interfaces:**
- Produces:
  ```js
  export function valueToText(value);           // Null → null ; Int/Decimal/Text/Date/Time/Timestamp/Uuid → v ; Bool → 'true'|'false' ; Float → String(v) ; Json → JSON.stringify(v)
  export function normalizeInput(column, original, text);
  //   → { ok: true, text } | { ok: false, error }
  //   booléen (original.t === 'Bool' ou type bool/boolean) : true/false/1/0/t/f/oui/non (casse ignorée) → '1'/'0', sinon error 'Valeur booléenne attendue'
  //   JSON (original.t === 'Json' ou type json/jsonb) : JSON.parse sinon error 'JSON invalide'
  //   text === null → { ok: true, text: null }
  export function createDraft({ columns, primaryKey }); // primaryKey : noms de colonnes
  draft.readOnly                // primaryKey vide
  draft.canEdit(colIndex, value) // !readOnly && columns[i].editable && value?.t ∉ {Bytes, Array, Unknown}
  draft.keyOf(row)              // JSON.stringify des .v des colonnes de clé
  draft.setCell(row, colIndex, text) // text null = NULL ; revenir à la valeur d'origine retire l'édition
  draft.addRow(texts = {})      // → id ; nouvelle ligne en tête
  draft.duplicate(row)          // addRow avec toutes les colonnes non-clé, valeurs de `row`
  draft.setNewCell(id, colIndex, text)
  draft.toggleDelete(row) ; draft.removeNew(id)
  draft.newRows                 // [{ id, texts: Map(colIndex → text|null) }] (ordre d'affichage)
  draft.cell(row, colIndex)     // { edited: boolean, text } pour l'affichage
  draft.isDeleted(row)
  draft.count                   // lignes modifiées + nouvelles + supprimées
  draft.toChanges()             // [...deletes, ...updates, ...inserts] au format Change de Task 2
  draft.discard() ; draft.onChange(cb)
  ```

Une ligne à la fois modifiée et supprimée ne produit que le Delete. Les cellules non saisies d'une nouvelle ligne ne sont pas envoyées.

- [ ] **Step 1: Write the failing tests**

```js
test('vider une cellule texte donne \'\'', () => { /* setCell(row, n, '') → toChanges()[0].set == [{ column: 'n', value: '' }] */ });
test('Mettre à NULL envoie null', () => { /* setCell(row, n, null) → value: null */ });
test('revenir à la valeur d’origine retire l’édition', () => { /* count repasse à 0 */ });
test('clé Int envoyée telle quelle (chaîne)', () => { /* key: [{ column: 'id', value: { t: 'Int', v: '9007199254740993' } }] */ });
test('ordre : suppressions, modifications, insertions', () => { /* … */ });
test('supprimer une ligne modifiée ne garde que le Delete', () => { /* … */ });
test('dupliquer omet la clé primaire', () => { /* insert values sans 'id' */ });
test('nouvelle ligne sans saisie → Insert sans colonne', () => { /* values: [] */ });
test('lecture seule sans clé primaire, binaire non éditable', () => { /* readOnly ; canEdit(i, { t: 'Bytes', … }) false */ });
test('normalizeInput booléen et JSON', () => {
  assert.deepEqual(normalizeInput(boolCol, { t: 'Bool', v: true }, 'Non'), { ok: true, text: '0' });
  assert.equal(normalizeInput(jsonCol, { t: 'Json', v: {} }, '{a').ok, false);
});
```

- [ ] **Step 2: Run** `npm test` — Expected: FAIL.
- [ ] **Step 3: Implement**.
- [ ] **Step 4: Run** `npm test` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): draft model for cell edits, new and deleted rows`

---

### Task 9: Sélection et formats de copie (JS)

**Files:**
- Create: `apps/desktop/ui/js/selection-model.js`, `apps/desktop/ui/js/copy-format.js`, `apps/desktop/ui/tests/selection-model.test.js`, `apps/desktop/ui/tests/copy-format.test.js`

**Interfaces:**
- Produces:
  ```js
  // selection-model.js
  export function createSelection();
  sel.select(row, col) ; sel.extend(row, col) ; sel.selectAll(rowCount, colCount) ; sel.clear()
  sel.rect   // { top, left, bottom, right } | null
  sel.has(row, col) ; sel.anchorRow ; sel.onChange(cb)
  // copy-format.js — columns: [{ name }], rows: Value[][] (déjà réduits au rectangle)
  export function toTSV(columns, rows);   // sans en-tête ; NULL → 'NULL' ; champ avec tab, \n ou " → entre guillemets, " doublé
  export function toCSV(columns, rows);   // en-tête + lignes, séparateur ',', fin '\r\n' ; NULL → champ vide, '' → ""
  export function toJSON(columns, rows);  // tableau d'objets ; Int/Decimal → nombre si entier sûr / fini, sinon chaîne ; Json → valeur ; Bytes → null
  export function toInsertSQL(engine, table, columns, rows); // une instruction par ligne ; lève Error('Binaire ou tableau : copie en SQL impossible')
  ```

`toInsertSQL` : identifiants `"…"` (postgres, sqlite) ou `` `…` `` (mysql), échappement par doublement ; table qualifiée comme `qualified_table` (schéma, sinon base pour MySQL) ; littéraux : NULL, nombres bruts, booléens `TRUE`/`FALSE`, le reste entre `'…'` avec `'` doublé et, pour mysql, `\` doublé ; Json → `JSON.stringify` en littéral.

- [ ] **Step 1: Write the failing tests**

```js
test('rectangle quel que soit le sens', () => { /* select(5,3) extend(2,1) → { top: 2, left: 1, bottom: 5, right: 3 } */ });
test('TSV : NULL, tabulation et guillemets', () => {
  assert.equal(toTSV(cols, [[{ t: 'Null' }, { t: 'Text', v: 'a\tb' }], [{ t: 'Int', v: '1' }, { t: 'Text', v: 'say "hi"' }]]),
    'NULL\t"a\tb"\n1\t"say ""hi"""');
});
test('CSV : en-tête, NULL vide, chaîne vide citée', () => { /* 'id,n\r\n1,\r\n2,""' */ });
test('JSON : grands entiers en chaîne', () => { /* Int '9007199254740993' → "9007199254740993", Int '42' → 42 */ });
test('INSERT mysql échappe antislash et apostrophe', () => {
  assert.equal(toInsertSQL('mysql', { database: 'shop', schema: null, name: 't' }, cols, [[{ t: 'Int', v: '1' }, { t: 'Text', v: "l'a\\b" }]]),
    "INSERT INTO `shop`.`t` (`id`, `n`) VALUES (1, 'l''a\\\\b');");
});
test('INSERT refuse le binaire', () => { /* assert.throws */ });
```

- [ ] **Step 2: Run** `npm test` — Expected: FAIL.
- [ ] **Step 3: Implement**.
- [ ] **Step 4: Run** `npm test` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): selection model and TSV/CSV/JSON/SQL copy formats`

---

### Task 10: Barre de filtres, sélection, copie, inspecteur (vues)

**Files:**
- Create: `apps/desktop/ui/js/views/filter-bar.js`, `apps/desktop/ui/js/views/inspector.js`
- Modify: `apps/desktop/ui/js/views/grid.js`, `apps/desktop/ui/js/views/workspace.js`, `apps/desktop/ui/styles/app.css`

**Interfaces:**
- Consumes: `OPERATORS`, `toQuery`, `model.setFilters` (T7) ; `createSelection` et `copy-format` (T9) ; `api.primaryKey` (T6).
- Produces:
  ```js
  createFilterBar({ columns: () => model.columns, onApply(filters) }) → { el, show(), hide(), toggle() }
  createInspector({ onEdit(colIndex, text) }) → { el, show({ columns, values, canEdit(i), cell(i) } | null) }
  createGrid({ model, selection, draft, onError, onContextMenu(e, cell) }) // selection/draft lus au rendu
  ```

Comportement :
- Barre d'outils de l'onglet (au-dessus de la grille) : bouton « Filtrer » (⌘F) qui affiche la barre ; chaque règle = `select` colonne · `select` opérateur (libellés `OPERATORS`) · champ valeur (masqué si `needsValue` faux) · `+` / `−`. « Appliquer » ou Entrée → `model.setFilters(toQuery(rules))` ; nombre de règles actives affiché sur le bouton.
- Sélection : clic = `select`, ⇧-clic = `extend`, ⌘A (grille focalisée) = `selectAll`. Cellules sélectionnées : classe `is-selected` (fond `--accent` faible).
- Copie : événement DOM `copy` sur `document` quand la grille a le focus → `toTSV` dans `clipboardData`, `preventDefault`. Menu contextuel (`openMenu`) : « Copier », « Copier en CSV », « Copier en JSON », « Copier en INSERT » via `navigator.clipboard.writeText`. Lignes non chargées dans le rectangle → toast « Sélection trop grande : seules les lignes chargées peuvent être copiées. » ; erreur de `toInsertSQL` → toast.
- Inspecteur : panneau à droite (repris de `.inspector` de constellation : bordure gauche `.5px var(--line)`, largeur 300 px), bouton ◫ dans la barre d'outils, affiche la ligne de `selection.anchorRow` : nom, type en gris, valeur (`formatCell`). Champs éditables seulement à partir de Task 11 (`onEdit` non branché ici).
- `workspace.js` : `api.primaryKey` à l'ouverture d'un onglet de type `table` (vue → `[]`), stocké dans l'entrée de l'onglet avec `selection` et la barre de filtres.

- [ ] **Step 1: Run** `npm test` et `cargo test --workspace` — Expected: PASS (base saine).
- [ ] **Step 2: Implement** les vues et les styles.
- [ ] **Step 3: Vérification manuelle** `cd apps/desktop && npm run dev`, sur la base SQLite de `cargo run -p meridian-core --example make_big_sqlite` et le PG Docker :
  - filtre `contient` sur une colonne texte, puis `est NULL`, puis `dans (liste)` : la grille et le total suivent ;
  - ⇧-clic sélectionne un rectangle ; ⌘C puis collage dans un éditeur → TSV ; menu « Copier en INSERT » sur PG et MySQL ;
  - l'inspecteur suit la ligne sélectionnée.
- [ ] **Step 4: Commit** `feat(ui): filter bar, cell selection, copy and row inspector`

---

### Task 11: Édition, nouvelles lignes, ⌘S / ⌘Z (vues)

**Files:**
- Modify: `apps/desktop/ui/js/views/grid.js`, `apps/desktop/ui/js/views/workspace.js`, `apps/desktop/ui/js/views/inspector.js`, `apps/desktop/ui/js/views/statusbar.js`, `apps/desktop/ui/js/views/confirm-sheet.js`, `apps/desktop/ui/styles/app.css`

**Interfaces:**
- Consumes: `createDraft`, `normalizeInput`, `valueToText` (T8) ; `api.applyChanges` (T6) ; `model.reload` (T7) ; vues de T10.
- Produces:
  ```js
  // confirm-sheet.js
  export async function confirmDiscard(count); // → true si l'utilisateur jette ; « Jeter les modifications ? » / « {count} modification(s) non enregistrée(s) seront perdues. » / Annuler · Jeter
  // statusbar.js
  statusbar.show(model, draft) // à gauche : « {n} modification(s) · ⌘S valider » si draft.count > 0
  ```

Comportement :
- Indices d'affichage : lignes `0 … draft.newRows.length - 1` = nouvelles lignes, puis les lignes de la table décalées d'autant.
- Double-clic ou Entrée sur une cellule éditable → `input` en place (textarea pour Json/Text long) ; Entrée valide (`normalizeInput` ; erreur → toast, l'éditeur reste ouvert), Échap annule. Cellule non éditable → infobulle « Type non éditable » ou « Lecture seule : table sans clé primaire » / « Lecture seule : vue ».
- Rendu : cellule éditée `grid-td--edited` (fond jaune pâle), ligne supprimée `grid-row--deleted` (barrée), nouvelle ligne `grid-row--new` (fond vert pâle), cellule non saisie d'une nouvelle ligne : « DEFAULT » en gris.
- Barre d'outils : « + Ligne » ; menu contextuel complété : « Mettre à NULL », « Dupliquer la ligne », « Supprimer la ligne » (⌫ sur la sélection). Inspecteur : champs éditables (Entrée ou perte du focus valide), bouton « NULL ».
- ⌘S : `api.applyChanges(sessionId, table, draft.toChanges())` → succès : `draft.discard()`, `model.reload()`, toast « {n} modification(s) enregistrée(s) » ; échec : toast rouge avec le message, brouillon conservé. Bouton « Valider » et « Annuler » à côté du compteur.
- ⌘Z hors champ de saisie : `draft.discard()`. Touches gérées en `keydown` avec `preventDefault` ; si ⌘Z n'arrive pas à la page à cause de l'élément « Annuler » du menu Édition natif, remplacer cet élément dans `lib.rs` par un `MenuItem` personnalisé qui émet l'événement `menu-undo`, écouté par le workspace (le champ focalisé reçoit alors `document.execCommand('undo')`).
- Garde du brouillon : tri, « Appliquer » des filtres, fermeture d'onglet (bouton et ⌘W) et déconnexion appellent `confirmDiscard` si `draft.count > 0` ; refus → rien ne change.

- [ ] **Step 1: Run** `npm test` et `cargo test --workspace` — Expected: PASS.
- [ ] **Step 2: Implement**.
- [ ] **Step 3: Vérification manuelle** (`npm run dev`, SQLite, PG et MySQL Docker) :
  - éditer 2 cellules, ajouter une ligne, en dupliquer une, en supprimer une → statut « 4 modifications » → ⌘S → toast, grille rechargée avec les bons résultats ;
  - saisir `abc` dans une colonne `int` → ⌘S → erreur, brouillon intact, aucune ligne modifiée en base ;
  - « Mettre à NULL » puis vider une autre cellule texte → la base contient NULL et `''` ;
  - JSON invalide refusé avant envoi ; booléen `non` → `false` ;
  - brouillon non vide puis tri / filtre / ⌘W / déconnexion → feuille « Jeter les modifications ? » ; Annuler garde tout ;
  - ⌘Z hors champ jette le brouillon ; dans un champ, annule la frappe ;
  - vue et table sans clé : aucune édition possible, message lisible.
- [ ] **Step 4: Commit** `feat(ui): edit cells, add/duplicate/delete rows and save with ⌘S`

---

## Vérification de fin d'étape

- `cargo test --workspace` ; `cargo clippy --workspace --all-targets -- -D warnings` ; `cargo fmt --check`
- `docker compose -f docker-compose.test.yml up -d --wait && cargo test -p meridian-core -- --ignored`
- `cd apps/desktop && npm test`
- Vérifications manuelles de Task 10 et Task 11 faites sur les trois moteurs, dont une connexion via SSH.
