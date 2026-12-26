mod export;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use rusqlite::types::ValueRef;
use rusqlite::{Batch, Connection, ErrorCode, InterruptHandle, OpenFlags, Statement};

use super::{row_gone_error, Driver, PREVIEW_BYTES};
use crate::error::{CoreError, Result};
use crate::model::{
    Change, Column, ColumnInfo, ColumnKind, ConstraintInfo, ConstraintKind, DbObject, ExportBatch,
    ExportSource, Filter, ForeignKeyInfo, IndexInfo, ObjectKind, Page, PageQuery, QueryChannel,
    QueryResult, RowCount, SchemaObjects, TableRef, TableStructure, Value,
};
use crate::sql::{build_change, count_rows, select_page, Dialect, Sqlite};

/// Attente maximale quand une autre application verrouille la base.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// Connexion dédiée à un onglet de requête.
struct SqliteChannel {
    conn: Arc<Mutex<Connection>>,
    /// Pris à l'ouverture : `cancel` l'appelle sans verrouiller `conn`, que
    /// l'instruction en cours tient.
    interrupt: InterruptHandle,
}

pub struct SqliteDriver {
    path: PathBuf,
    busy_timeout: Duration,
    channels: Mutex<HashMap<String, Arc<SqliteChannel>>>,
    conn: Arc<Mutex<Connection>>,
    /// Connexion en lecture seule réservée à `count` : un COUNT(*) lent ne
    /// bloque pas l'affichage de la première page.
    count_conn: Arc<Mutex<Connection>>,
}

impl SqliteDriver {
    /// Ouvre une base existante (jamais créée à la volée).
    pub fn open(path: &Path) -> Result<SqliteDriver> {
        Self::open_with_busy_timeout(path, BUSY_TIMEOUT)
    }

    fn open_with_busy_timeout(path: &Path, busy_timeout: Duration) -> Result<SqliteDriver> {
        let conn =
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(|e| {
                CoreError::Connection(format!("Impossible d'ouvrir « {} » : {e}", path.display()))
            })?;
        conn.busy_timeout(busy_timeout)
            .map_err(|e| open_err(path, e))?;
        conn.query_row("PRAGMA schema_version", [], |r| r.get::<_, i64>(0))
            .map_err(|e| open_err(path, e))?;
        let count_conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| open_err(path, e))?;
        count_conn
            .busy_timeout(busy_timeout)
            .map_err(|e| open_err(path, e))?;
        Ok(SqliteDriver {
            path: path.to_path_buf(),
            busy_timeout,
            channels: Mutex::new(HashMap::new()),
            conn: Arc::new(Mutex::new(conn)),
            count_conn: Arc::new(Mutex::new(count_conn)),
        })
    }

    /// Connexion utilisée par `count`.
    fn count_conn(&self) -> &Arc<Mutex<Connection>> {
        &self.count_conn
    }

    /// Canal existant, ou nouvelle connexion lecture/écriture ouverte pour lui.
    async fn channel(&self, id: &str) -> Result<Arc<SqliteChannel>> {
        if let Some(ch) = self.lock_channels().get(id) {
            return Ok(Arc::clone(ch));
        }
        let (path, busy_timeout) = (self.path.clone(), self.busy_timeout);
        let opened = tokio::task::spawn_blocking(move || {
            let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
                .map_err(|e| open_err(&path, e))?;
            conn.busy_timeout(busy_timeout)
                .map_err(|e| open_err(&path, e))?;
            let interrupt = conn.get_interrupt_handle();
            Ok::<_, CoreError>(SqliteChannel {
                conn: Arc::new(Mutex::new(conn)),
                interrupt,
            })
        })
        .await
        .map_err(|e| CoreError::Query(format!("Tâche SQLite interrompue : {e}")))??;
        // Deux `run` simultanés sur un même canal neuf : le premier inséré gagne.
        let mut channels = self.lock_channels();
        Ok(Arc::clone(
            channels
                .entry(id.to_string())
                .or_insert_with(|| Arc::new(opened)),
        ))
    }

    fn lock_channels(&self) -> MutexGuard<'_, HashMap<String, Arc<SqliteChannel>>> {
        self.channels.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Exécute `f` sur la connexion principale, hors du runtime async.
    async fn with_conn<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
    {
        run_blocking(&self.conn, f).await
    }
}

/// Exécute `f` sur `conn` dans un thread bloquant ; le verrou n'est jamais tenu
/// à travers un `.await`.
async fn run_blocking<T, F>(conn: &Arc<Mutex<Connection>>, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&Connection) -> Result<T> + Send + 'static,
{
    let conn = Arc::clone(conn);
    tokio::task::spawn_blocking(move || {
        let guard: MutexGuard<Connection> = conn
            .lock()
            .map_err(|_| CoreError::Query("La connexion SQLite est indisponible".into()))?;
        f(&guard)
    })
    .await
    .map_err(|e| CoreError::Query(format!("Tâche SQLite interrompue : {e}")))?
}

/// Traduit une erreur survenue à l'ouverture en message lisible (chemin inclus).
fn open_err(path: &Path, e: rusqlite::Error) -> CoreError {
    let path = path.display();
    let msg = match e.sqlite_error_code() {
        Some(ErrorCode::NotADatabase) => format!("« {path} » n'est pas une base SQLite"),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
            format!("« {path} » est verrouillée par une autre application")
        }
        _ => format!("Impossible d'ouvrir « {path} » : {e}"),
    };
    CoreError::Connection(msg)
}

fn query_err(e: rusqlite::Error) -> CoreError {
    CoreError::Query(e.to_string())
}

/// Lignes d'un PRAGMA, extraites par `f`.
fn pragma_rows<T>(
    conn: &Connection,
    sql: &str,
    f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut stmt = conn.prepare(sql).map_err(query_err)?;
    let rows = stmt
        .query_map([], f)
        .map_err(query_err)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(query_err)?;
    Ok(rows)
}

/// Vrai si le `CREATE TABLE` se termine par l'option `WITHOUT ROWID` (après la dernière parenthèse).
fn is_without_rowid(table_sql: &str) -> bool {
    let tail = table_sql
        .rsplit(')')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    tail.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == "ROWID")
        && tail.contains("WITHOUT")
}

fn read_structure(conn: &Connection, t: &TableRef) -> Result<TableStructure> {
    let schema = t.schema.clone().unwrap_or_else(|| "main".into());
    let qs = Sqlite.quote_ident(&schema);
    let qn = Sqlite.quote_ident(&t.name);
    let found: Option<(String, Option<String>)> = conn
        .query_row(
            &format!("SELECT type, sql FROM {qs}.sqlite_schema WHERE name = ?1 AND type IN ('table', 'view')"),
            [&t.name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })
        .map_err(query_err)?;
    let Some((kind, table_sql)) = found else {
        return Err(CoreError::NotFound(format!(
            "Table introuvable : {}",
            t.name
        )));
    };
    let table_sql = table_sql.unwrap_or_default();
    let is_view = kind == "view";

    // (name, type, notnull, default, pk, hidden)
    let raw = pragma_rows(conn, &format!("PRAGMA {qs}.table_xinfo({qn})"), |r| {
        Ok((
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)? != 0,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
        ))
    })?;
    let defs = column_defs(&table_sql);
    // SQLite n'écrit pas NOT NULL pour ces clés primaires, mais elles refusent NULL :
    // l'alias du rowid (unique colonne de clé, de type INTEGER) et toute clé d'une table WITHOUT ROWID.
    let pk_count = raw.iter().filter(|c| c.4 > 0).count();
    let without_rowid = is_without_rowid(&table_sql);
    let pk_not_null = |ty: &str, pk: i64| {
        pk > 0 && (without_rowid || (pk_count == 1 && ty.eq_ignore_ascii_case("INTEGER")))
    };
    let columns: Vec<ColumnInfo> = raw
        .iter()
        .filter(|c| c.5 != 1)
        .map(|(name, ty, notnull, default, pk, hidden)| ColumnInfo {
            name: name.clone(),
            type_name: ty.clone(),
            nullable: !notnull && !pk_not_null(ty, *pk),
            default: default.clone(),
            primary_key: *pk > 0,
            generated: if *hidden == 2 || *hidden == 3 {
                defs.iter()
                    .find(|d| def_name(d).eq_ignore_ascii_case(name))
                    .and_then(|d| generated_expr(d))
            } else {
                None
            },
        })
        .collect();

    let mut ddl = format!("{table_sql};");
    if is_view {
        return Ok(TableStructure {
            columns,
            indexes: vec![],
            foreign_keys: vec![],
            constraints: vec![],
            ddl,
        });
    }

    let mut indexes = Vec::new();
    let mut constraints = Vec::new();
    let listed = pragma_rows(conn, &format!("PRAGMA {qs}.index_list({qn})"), |r| {
        Ok((
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)? != 0,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut pk_index_name = None;
    for (name, unique, origin) in listed {
        let mut cols = pragma_rows(
            conn,
            &format!("PRAGMA {qs}.index_info({})", Sqlite.quote_ident(&name)),
            |r| r.get::<_, Option<String>>(2),
        )?;
        let index_sql: Option<String> = conn
            .query_row(
                &format!("SELECT sql FROM {qs}.sqlite_schema WHERE type = 'index' AND name = ?1"),
                [&name],
                |r| r.get(0),
            )
            .or_else(|e| match e {
                // Index implicite (clé primaire WITHOUT ROWID) : absent de sqlite_schema.
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
            .map_err(query_err)?;
        let mut names: Vec<String> = cols.drain(..).map(|c| c.unwrap_or_default()).collect();
        if names.iter().any(String::is_empty) {
            if let Some(exprs) = index_sql.as_deref().and_then(index_exprs) {
                if exprs.len() == names.len() {
                    names = exprs;
                }
            }
        }
        if origin == "u" {
            constraints.push(ConstraintInfo {
                name: name.clone(),
                kind: ConstraintKind::Unique,
                definition: format!("UNIQUE ({})", names.join(", ")),
            });
        }
        if origin == "pk" {
            pk_index_name = Some(name.clone());
        }
        let predicate = index_sql.as_deref().and_then(index_predicate);
        if let Some(sql) = index_sql {
            ddl.push_str(&format!("\n\n{sql};"));
        }
        indexes.push(IndexInfo {
            name,
            columns: names,
            unique,
            primary: origin == "pk",
            predicate,
        });
    }
    let mut pks: Vec<(i64, &str)> = raw
        .iter()
        .filter(|c| c.4 > 0)
        .map(|c| (c.4, c.0.as_str()))
        .collect();
    pks.sort_by_key(|(pk, _)| *pk);
    if !pks.is_empty() {
        let cols: Vec<&str> = pks.iter().map(|(_, n)| *n).collect();
        constraints.insert(
            0,
            ConstraintInfo {
                name: pk_index_name.unwrap_or_else(|| format!("{}_pkey", t.name)),
                kind: ConstraintKind::PrimaryKey,
                definition: format!("PRIMARY KEY ({})", cols.join(", ")),
            },
        );
    }

    // (id, seq, table, from, to, on_update, on_delete)
    let fk_rows = pragma_rows(conn, &format!("PRAGMA {qs}.foreign_key_list({qn})"), |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
        ))
    })?;
    let mut foreign_keys: Vec<(i64, ForeignKeyInfo)> = Vec::new();
    for (id, _seq, table, from, to, on_update, on_delete) in fk_rows {
        let to = match to {
            Some(to) => to,
            // Cible implicite : colonne(s) de clé primaire de la table référencée.
            None => {
                let existing = foreign_keys
                    .iter()
                    .find(|(i, _)| *i == id)
                    .map(|(_, f)| f.ref_columns.len())
                    .unwrap_or(0);
                let mut pk = pragma_rows(
                    conn,
                    &format!("PRAGMA {qs}.table_info({})", Sqlite.quote_ident(&table)),
                    |r| Ok((r.get::<_, i64>(5)?, r.get::<_, String>(1)?)),
                )?;
                pk.retain(|(p, _)| *p > 0);
                pk.sort_by_key(|(p, _)| *p);
                pk.into_iter()
                    .nth(existing)
                    .map(|(_, n)| n)
                    .unwrap_or_default()
            }
        };
        match foreign_keys.iter_mut().find(|(i, _)| *i == id) {
            Some((_, fk)) => {
                fk.columns.push(from);
                fk.ref_columns.push(to);
            }
            None => foreign_keys.push((
                id,
                ForeignKeyInfo {
                    name: String::new(),
                    columns: vec![from],
                    ref_table: TableRef {
                        database: None,
                        schema: Some(schema.clone()),
                        name: table,
                    },
                    ref_columns: vec![to],
                    on_update,
                    on_delete,
                },
            )),
        }
    }
    let foreign_keys = foreign_keys
        .into_iter()
        .map(|(_, mut fk)| {
            fk.name = format!("{}_{}_fkey", t.name, fk.columns.join("_"));
            fk
        })
        .collect();

    Ok(TableStructure {
        columns,
        indexes,
        foreign_keys,
        constraints,
        ddl,
    })
}

/// Caractères de code de `s` avec leur position : ignore chaînes, identifiants
/// entre guillemets ou crochets, et commentaires (`--`, `/* */`).
fn code_chars(s: &str) -> Vec<(usize, char)> {
    let mut out = Vec::new();
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match c {
            '\'' | '"' | '`' | '[' => {
                let end = if c == '[' { ']' } else { c };
                for (_, d) in it.by_ref() {
                    if d == end {
                        break;
                    }
                }
            }
            '-' if matches!(it.peek(), Some((_, '-'))) => {
                for (_, d) in it.by_ref() {
                    if d == '\n' {
                        break;
                    }
                }
            }
            '/' if matches!(it.peek(), Some((_, '*'))) => {
                it.next();
                let mut prev = ' ';
                for (_, d) in it.by_ref() {
                    if prev == '*' && d == '/' {
                        break;
                    }
                    prev = d;
                }
            }
            _ => out.push((i, c)),
        }
    }
    out
}

/// Position de la première parenthèse ouvrante de code.
fn find_open_paren(s: &str) -> Option<usize> {
    code_chars(s)
        .into_iter()
        .find(|(_, c)| *c == '(')
        .map(|(i, _)| i)
}

/// Index du `)` qui ferme la parenthèse ouverte à `open`.
fn matching_paren(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in code_chars(&s[open..]) {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Découpe `s` aux virgules de premier niveau.
fn split_top_level(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i32, 0usize);
    for (i, c) in code_chars(s) {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(s[start..].trim());
    parts
}

/// Retire les espaces et commentaires en tête de `s`.
fn skip_comments(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if s.starts_with("--") {
            s = s.find('\n').map_or("", |i| &s[i + 1..]);
        } else if s.starts_with("/*") {
            s = s.find("*/").map_or("", |i| &s[i + 2..]);
        } else {
            return s;
        }
    }
}

/// Définitions de colonnes (et contraintes de table) d'un `CREATE TABLE`.
fn column_defs(create_sql: &str) -> Vec<&str> {
    match find_open_paren(create_sql) {
        Some(open) => match matching_paren(create_sql, open) {
            Some(close) => split_top_level(&create_sql[open + 1..close])
                .into_iter()
                .map(skip_comments)
                .collect(),
            None => vec![],
        },
        None => vec![],
    }
}

/// Nom de colonne en tête d'une définition, sans guillemets.
fn def_name(def: &str) -> &str {
    let def = def.trim_start();
    match def.chars().next() {
        Some(q @ ('"' | '`')) => def[1..].split(q).next().unwrap_or(""),
        Some('[') => def[1..].split(']').next().unwrap_or(""),
        _ => def
            .split(|c: char| c.is_whitespace() || c == '(')
            .next()
            .unwrap_or(""),
    }
}

/// Expression `AS (…)` d'une définition de colonne générée.
fn generated_expr(def: &str) -> Option<String> {
    let lower = def.to_ascii_lowercase();
    let mut from = 0;
    while let Some(p) = lower[from..].find("as") {
        let at = from + p;
        let before_ok = at == 0 || !lower.as_bytes()[at - 1].is_ascii_alphanumeric();
        let rest = def[at + 2..].trim_start();
        if before_ok && rest.starts_with('(') {
            let open = def.len() - rest.len();
            let close = matching_paren(def, open)?;
            return Some(def[open + 1..close].trim().to_string());
        }
        from = at + 2;
    }
    None
}

/// Colonnes ou expressions d'un `CREATE INDEX`, d'après son texte.
fn index_exprs(sql: &str) -> Option<Vec<String>> {
    let open = find_open_paren(sql)?;
    let close = matching_paren(sql, open)?;
    Some(
        split_top_level(&sql[open + 1..close])
            .into_iter()
            .map(String::from)
            .collect(),
    )
}

/// Texte après `WHERE` d'un index partiel.
fn index_predicate(sql: &str) -> Option<String> {
    let open = find_open_paren(sql)?;
    let close = matching_paren(sql, open)?;
    let rest = skip_comments(&sql[close + 1..]);
    let head = rest.get(..5)?;
    head.eq_ignore_ascii_case("where")
        .then(|| rest[5..].trim().trim_end_matches(';').trim().to_string())
}

#[async_trait]
impl Driver for SqliteDriver {
    async fn databases(&self) -> Result<Vec<String>> {
        Ok(vec!["main".into()])
    }

    async fn objects(&self, database: &str) -> Result<Vec<SchemaObjects>> {
        if database != "main" {
            return Err(CoreError::NotFound(format!(
                "Base « {database} » introuvable"
            )));
        }
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type FROM sqlite_schema \
                     WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
                     ORDER BY (type = 'view'), name",
                )
                .map_err(query_err)?;
            let objects = stmt
                .query_map([], |r| {
                    let kind = if r.get::<_, String>(1)? == "view" {
                        ObjectKind::View
                    } else {
                        ObjectKind::Table
                    };
                    Ok(DbObject {
                        name: r.get(0)?,
                        kind,
                        detail: None,
                    })
                })
                .map_err(query_err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(query_err)?;
            Ok(vec![SchemaObjects {
                schema: Some("main".into()),
                objects,
            }])
        })
        .await
    }

    async fn page(&self, q: &PageQuery) -> Result<Page> {
        let built = select_page(&Sqlite, q);
        let (offset, limit) = (q.offset, q.limit as usize);
        let params = built.params;
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(&built.sql).map_err(query_err)?;
            let columns = table_columns(&stmt);
            let types: Vec<String> = columns.iter().map(|c| c.type_name.to_lowercase()).collect();
            let mut rows = Vec::new();
            let mut cursor = stmt
                .query(rusqlite::params_from_iter(params))
                .map_err(query_err)?;
            while let Some(row) = cursor.next().map_err(query_err)? {
                let cells = types
                    .iter()
                    .enumerate()
                    .map(|(i, t)| row.get_ref(i).map(|v| convert(v, t)).map_err(query_err))
                    .collect::<Result<Vec<_>>>()?;
                rows.push(cells);
            }
            let has_more = rows.len() > limit;
            rows.truncate(limit);
            Ok(Page {
                columns,
                rows,
                offset,
                has_more,
            })
        })
        .await
    }

    async fn count(&self, t: &TableRef, filters: &[Filter]) -> Result<RowCount> {
        let built = count_rows(&Sqlite, t, filters);
        run_blocking(self.count_conn(), move |conn| {
            let n: i64 = conn
                .query_row(&built.sql, rusqlite::params_from_iter(built.params), |r| {
                    r.get(0)
                })
                .map_err(query_err)?;
            Ok(RowCount {
                rows: u64::try_from(n).unwrap_or(0),
                estimated: false,
            })
        })
        .await
    }

    async fn primary_key(&self, t: &TableRef) -> Result<Vec<String>> {
        let schema = t.schema.clone().unwrap_or_else(|| "main".into());
        let sql = format!(
            "PRAGMA {}.table_info({})",
            Sqlite.quote_ident(&schema),
            Sqlite.quote_ident(&t.name)
        );
        self.with_conn(move |conn| {
            let mut stmt = conn.prepare(&sql).map_err(query_err)?;
            let mut keys = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(5)?, r.get::<_, String>(1)?)))
                .map_err(query_err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(query_err)?;
            keys.retain(|(pk, _)| *pk > 0);
            keys.sort_by_key(|(pk, _)| *pk);
            Ok(keys.into_iter().map(|(_, name)| name).collect())
        })
        .await
    }

    async fn structure(&self, t: &TableRef) -> Result<TableStructure> {
        let t = t.clone();
        self.with_conn(move |conn| read_structure(conn, &t)).await
    }

    async fn function_ddl(&self, _f: &TableRef, _detail: Option<&str>) -> Result<String> {
        Err(CoreError::Unsupported(
            "SQLite n'a pas de fonctions stockées.".into(),
        ))
    }

    async fn apply(&self, t: &TableRef, changes: &[Change]) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let built = changes
            .iter()
            .map(|c| build_change(&Sqlite, t, c))
            .collect::<Result<Vec<_>>>()?;
        let checked: Vec<bool> = changes
            .iter()
            .map(|c| !matches!(c, Change::Insert { .. }))
            .collect();
        self.with_conn(move |conn| {
            // Le drop sans commit annule la transaction.
            let tx = conn.unchecked_transaction().map_err(query_err)?;
            for (i, (b, must_hit)) in built.iter().zip(&checked).enumerate() {
                let n = tx
                    .execute(&b.sql, rusqlite::params_from_iter(&b.params))
                    .map_err(query_err)?;
                if *must_hit && n != 1 {
                    return Err(row_gone_error(i));
                }
            }
            tx.commit().map_err(query_err)
        })
        .await
    }

    async fn run(&self, ch: &QueryChannel, sql: &str, max_rows: u32) -> Result<QueryResult> {
        let channel = self.channel(&ch.id).await?;
        let sql = sql.to_string();
        run_blocking(&channel.conn, move |conn| {
            let mut stmt = prepare_single(conn, &sql)?;
            let columns = result_columns(&stmt);
            let started = Instant::now();
            if columns.is_empty() {
                // `total_changes` plutôt que `changes()` : ce dernier garde la
                // valeur de l'instruction précédente après un CREATE TABLE.
                let before = conn.total_changes();
                stmt.execute([]).map_err(run_err)?;
                return Ok(QueryResult {
                    columns,
                    rows: vec![],
                    total_rows: 0,
                    affected: Some(conn.total_changes() - before),
                    elapsed_ms: elapsed_ms(started),
                });
            }
            let types: Vec<String> = columns.iter().map(|c| c.type_name.to_lowercase()).collect();
            let keep = max_rows as usize;
            let (mut rows, mut total_rows) = (Vec::new(), 0u64);
            let mut cursor = stmt.query([]).map_err(run_err)?;
            while let Some(row) = cursor.next().map_err(run_err)? {
                total_rows += 1;
                if rows.len() < keep {
                    let cells = types
                        .iter()
                        .enumerate()
                        .map(|(i, t)| row.get_ref(i).map(|v| convert(v, t)).map_err(run_err))
                        .collect::<Result<Vec<_>>>()?;
                    rows.push(cells);
                }
            }
            Ok(QueryResult {
                columns,
                rows,
                total_rows,
                affected: None,
                elapsed_ms: elapsed_ms(started),
            })
        })
        .await
    }

    async fn cancel(&self, channel_id: &str) -> Result<()> {
        let channel = self.lock_channels().get(channel_id).cloned();
        if let Some(channel) = channel {
            channel.interrupt.interrupt();
        }
        Ok(())
    }

    async fn close_channel(&self, channel_id: &str) {
        // Retiré avant d'interrompre : une instruction en cours s'arrête au lieu
        // de garder son thread et ses verrous SQLite après la fermeture de l'onglet.
        let channel = self.lock_channels().remove(channel_id);
        if let Some(channel) = channel {
            channel.interrupt.interrupt();
        }
    }

    async fn close_all_channels(&self) {
        let channels: Vec<_> = self.lock_channels().drain().map(|(_, c)| c).collect();
        for channel in channels {
            channel.interrupt.interrupt();
        }
    }

    async fn export(
        &self,
        ch: &QueryChannel,
        src: &ExportSource,
        tx: tokio::sync::mpsc::Sender<ExportBatch>,
    ) -> Result<u64> {
        let channel = self.channel(&ch.id).await?;
        let src = src.clone();
        run_blocking(&channel.conn, move |conn| export::stream(conn, &src, &tx)).await
    }
}

/// Colonnes d'une lecture de table (`page`, export) : un BLOB n'est pas modifiable.
fn table_columns(stmt: &Statement<'_>) -> Vec<Column> {
    stmt.columns()
        .iter()
        .map(|c| {
            let type_name = c.decl_type().unwrap_or("").to_string();
            let lower = type_name.to_lowercase();
            Column {
                name: c.name().to_string(),
                editable: !lower.contains("blob"),
                kind: sqlite_kind(&lower),
                enum_values: vec![],
                type_name,
            }
        })
        .collect()
}

/// Colonnes du résultat d'une instruction libre : jamais modifiables.
fn result_columns(stmt: &Statement<'_>) -> Vec<Column> {
    stmt.columns()
        .iter()
        .map(|c| {
            let type_name = c.decl_type().unwrap_or("").to_string();
            Column {
                name: c.name().to_string(),
                editable: false,
                kind: sqlite_kind(&type_name.to_lowercase()),
                enum_values: vec![],
                type_name,
            }
        })
        .collect()
}

/// Prépare la seule instruction de `sql`. `prepare` ne compile que la première
/// et ignorerait la suite sans rien dire : une suite qui n'est pas faite que de
/// blancs ou de commentaires est refusée, sans rien exécuter.
fn prepare_single<'conn>(conn: &'conn Connection, sql: &str) -> Result<Statement<'conn>> {
    let mut batch = Batch::new(conn, sql);
    let stmt = match batch.next().map_err(run_err)? {
        Some(stmt) => stmt,
        // Rien que des commentaires : comportement de `prepare`.
        None => return conn.prepare(sql).map_err(run_err),
    };
    match batch.next() {
        Ok(None) => Ok(stmt),
        Err(e) if e.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) => {
            Err(CoreError::Cancelled)
        }
        _ => Err(CoreError::Query(
            "Une seule instruction à la fois : le texte contient plusieurs instructions.".into(),
        )),
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Comme `query_err`, mais une interruption devient `CoreError::Cancelled`.
fn run_err(e: rusqlite::Error) -> CoreError {
    if e.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) {
        CoreError::Cancelled
    } else {
        query_err(e)
    }
}

/// `declared` est le type déclaré de la colonne, en minuscules. Un BLOB n'est
/// qu'aperçu (`PREVIEW_BYTES` premiers octets).
fn convert(v: ValueRef<'_>, declared: &str) -> Value {
    convert_blob_limited(v, declared, PREVIEW_BYTES)
}

/// Comme [`convert`], mais un BLOB porte son hexadécimal complet (export).
fn convert_full(v: ValueRef<'_>, declared: &str) -> Value {
    convert_blob_limited(v, declared, usize::MAX)
}

/// Un BLOB garde au plus `max_bytes` octets dans `preview_hex`.
fn convert_blob_limited(v: ValueRef<'_>, declared: &str, max_bytes: usize) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) if declared.contains("bool") => Value::Bool(i != 0),
        ValueRef::Integer(i) => Value::Int(i),
        ValueRef::Real(f) => Value::Float(f),
        ValueRef::Text(bytes) => match std::str::from_utf8(bytes) {
            Err(_) => Value::Unknown {
                type_name: declared.to_string(),
                text: String::from_utf8_lossy(bytes).into_owned(),
            },
            Ok(text) => convert_text(text, declared),
        },
        ValueRef::Blob(bytes) => Value::Bytes {
            len: bytes.len(),
            preview_hex: hex_lower(&bytes[..bytes.len().min(max_bytes)]),
        },
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

/// Famille d'une colonne selon son type déclaré (règles d'affinité SQLite,
/// affinées pour les dates et booléens) ; `declared` est en minuscules.
fn sqlite_kind(declared: &str) -> ColumnKind {
    let has = |needle: &str| declared.contains(needle);
    if has("bool") {
        ColumnKind::Bool
    } else if has("datetime") || has("timestamp") {
        ColumnKind::Datetime
    } else if has("date") {
        ColumnKind::Date
    } else if has("time") {
        ColumnKind::Time
    } else if has("json") {
        ColumnKind::Json
    } else if has("int") {
        ColumnKind::Number
    } else if has("char") || has("clob") || has("text") {
        ColumnKind::Text
    } else if has("blob") {
        ColumnKind::Binary
    } else if ["real", "floa", "doub", "numeric", "decimal"]
        .iter()
        .any(|n| has(n))
    {
        ColumnKind::Number
    } else {
        ColumnKind::Text
    }
}

fn convert_text(text: &str, declared: &str) -> Value {
    if declared.contains("json") {
        if let Ok(json) = serde_json::from_str(text) {
            return Value::Json(json);
        }
    }
    if declared.contains("datetime") || declared.contains("timestamp") {
        Value::Timestamp(text.to_string())
    } else if declared.contains("date") {
        Value::Date(text.to_string())
    } else if declared.contains("time") {
        Value::Time(text.to_string())
    } else {
        Value::Text(text.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PageQuery, TableRef};

    #[test]
    fn time_column_text_becomes_time_value() {
        assert_eq!(
            convert_text("12:30:00", "time"),
            Value::Time("12:30:00".into())
        );
        assert_eq!(
            convert_text("2024-01-02 03:04:05", "datetime"),
            Value::Timestamp("2024-01-02 03:04:05".into())
        );
        assert_eq!(
            convert_text("2024-01-02", "date"),
            Value::Date("2024-01-02".into())
        );
    }

    #[test]
    fn integer_in_bool_like_type_becomes_bool() {
        assert_eq!(
            convert(ValueRef::Integer(1), "tinyint(1) bool"),
            Value::Bool(true)
        );
        assert_eq!(convert(ValueRef::Integer(0), "boolean"), Value::Bool(false));
        assert_eq!(convert(ValueRef::Integer(1), "integer"), Value::Int(1));
    }

    #[test]
    fn kind_follows_declared_type_affinity() {
        use ColumnKind::*;
        for (declared, kind) in [
            ("integer", Number),
            ("bigint", Number),
            ("unsigned big int", Number),
            ("real", Number),
            ("double precision", Number),
            ("float", Number),
            ("numeric(10,2)", Number),
            ("decimal", Number),
            ("bool", Bool),
            ("boolean", Bool),
            ("date", Date),
            ("datetime", Datetime),
            ("timestamp", Datetime),
            ("time", Time),
            ("blob", Binary),
            ("json", Json),
            ("text", Text),
            ("varchar(20)", Text),
            ("", Text),
        ] {
            assert_eq!(sqlite_kind(declared), kind, "{declared:?}");
        }
    }

    fn table(name: &str) -> TableRef {
        TableRef {
            database: None,
            schema: Some("main".into()),
            name: name.into(),
        }
    }

    #[tokio::test]
    async fn page_does_not_wait_for_a_running_count() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("n.db");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE n(i INTEGER); INSERT INTO n VALUES (1), (2), (3);")
            .unwrap();
        let drv = Arc::new(SqliteDriver::open(&path).unwrap());

        // Simule un COUNT(*) interminable : un thread tient la connexion de comptage.
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let count_conn = Arc::clone(drv.count_conn());
        let holder = std::thread::spawn(move || {
            let _guard = count_conn.lock().unwrap();
            locked_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        locked_rx.recv().unwrap();

        let counting = tokio::spawn({
            let drv = Arc::clone(&drv);
            async move { drv.count(&table("n"), &[]).await }
        });
        let query = PageQuery {
            table: table("n"),
            sort: vec![],
            offset: 0,
            limit: 300,
            filters: vec![],
        };
        let page = tokio::time::timeout(Duration::from_secs(2), drv.page(&query)).await;
        let count_done_early = counting.is_finished();
        release_tx.send(()).unwrap();
        holder.join().unwrap();

        let page = page.expect("la première page ne doit pas attendre le comptage");
        assert_eq!(page.unwrap().rows.len(), 3);
        assert!(!count_done_early, "le comptage aurait dû être bloqué");
        assert_eq!(counting.await.unwrap().unwrap().rows, 3);
    }

    #[test]
    fn open_locked_database_says_it_is_locked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locked.db");
        let locker = Connection::open(&path).unwrap();
        locker
            .execute_batch("CREATE TABLE t(x); BEGIN EXCLUSIVE; INSERT INTO t VALUES (1);")
            .unwrap();
        let err = SqliteDriver::open_with_busy_timeout(&path, Duration::from_millis(200))
            .err()
            .expect("l'ouverture doit échouer");
        let msg = err.to_string();
        assert!(matches!(err, CoreError::Connection(_)), "{msg}");
        assert!(msg.contains("verrouillée"), "{msg}");
        assert!(msg.contains(path.to_str().unwrap()), "{msg}");
    }
}
