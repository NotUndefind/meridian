//! Structure d'une table ou d'une vue MySQL / MariaDB, lue dans `information_schema`.

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Row};

use super::query_err;
use crate::error::{CoreError, Result};
use crate::model::{
    ColumnInfo, ConstraintInfo, ConstraintKind, ForeignKeyInfo, IndexInfo, TableRef, TableStructure,
};
use crate::sql::{Dialect, MySql};

/// Lit la structure de `t` ; une vue n'a que colonnes et DDL.
pub(super) async fn read(conn: &mut Conn, t: &TableRef) -> Result<TableStructure> {
    let (db, is_view) = resolve(conn, t).await?;
    let columns = columns(conn, &db, &t.name).await?;
    let ddl = ddl(conn, &db, &t.name, is_view).await?;
    if is_view {
        return Ok(TableStructure {
            columns,
            indexes: vec![],
            foreign_keys: vec![],
            constraints: vec![],
            ddl,
        });
    }
    let indexes = indexes(conn, &db, &t.name).await?;
    let mut constraints = key_constraints(&indexes);
    constraints.extend(checks(conn, &db, &t.name).await?);
    Ok(TableStructure {
        columns,
        foreign_keys: foreign_keys(conn, &db, &t.name).await?,
        indexes,
        constraints,
        ddl,
    })
}

/// Base effective (celle de la connexion si `t.database` est vide) et nature de l'objet.
async fn resolve(conn: &mut Conn, t: &TableRef) -> Result<(String, bool)> {
    let found: Option<(String, String)> = conn
        .exec_first(
            "SELECT TABLE_SCHEMA, TABLE_TYPE FROM information_schema.TABLES \
             WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ? \
               AND TABLE_TYPE IN ('BASE TABLE', 'VIEW')",
            (t.database.as_deref(), t.name.as_str()),
        )
        .await
        .map_err(query_err)?;
    match found {
        Some((db, kind)) => Ok((db, kind == "VIEW")),
        None => Err(CoreError::NotFound(format!(
            "Table introuvable : {}",
            t.name
        ))),
    }
}

async fn columns(conn: &mut Conn, db: &str, table: &str) -> Result<Vec<ColumnInfo>> {
    type Raw = (
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        Option<String>,
    );
    let rows: Vec<Raw> = conn
        .exec(
            "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, COLUMN_KEY, EXTRA, \
                    GENERATION_EXPRESSION \
             FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
            (db, table),
        )
        .await
        .map_err(query_err)?;
    Ok(rows
        .into_iter()
        .map(|(name, type_name, nullable, default, key, extra, expr)| {
            let nullable = nullable == "YES";
            let generated = if let Some(expr) = expr.filter(|e| !e.is_empty()) {
                Some(expr)
            } else if extra.to_ascii_lowercase().contains("auto_increment") {
                Some("auto_increment".to_string())
            } else {
                None
            };
            ColumnInfo {
                name,
                type_name: strip_int_width(&type_name),
                nullable,
                // MariaDB renvoie le texte `NULL` quand une colonne nullable n'a pas de défaut.
                default: default.filter(|d| !(nullable && d == "NULL")),
                primary_key: key == "PRI",
                generated,
            }
        })
        .collect())
}

/// MariaDB garde la largeur d'affichage des entiers (`bigint(20) unsigned`), MySQL 8 non :
/// on l'enlève pour un même libellé partout.
fn strip_int_width(type_name: &str) -> String {
    let base = type_name.split(['(', ' ']).next().unwrap_or_default();
    let is_int = matches!(
        base,
        "tinyint" | "smallint" | "mediumint" | "int" | "bigint"
    );
    // `tinyint(1)` reste l'idiome booléen ; `zerofill` donne un sens à la largeur.
    if !is_int || type_name.starts_with("tinyint(1)") || type_name.contains("zerofill") {
        return type_name.to_string();
    }
    match type_name
        .strip_prefix(base)
        .and_then(|r| r.strip_prefix('('))
    {
        Some(rest) => match rest.split_once(')') {
            Some((w, tail)) if w.bytes().all(|b| b.is_ascii_digit()) => format!("{base}{tail}"),
            _ => type_name.to_string(),
        },
        None => type_name.to_string(),
    }
}

/// Index regroupés par nom (clé primaire d'abord), colonnes dans l'ordre de l'index.
async fn indexes(conn: &mut Conn, db: &str, table: &str) -> Result<Vec<IndexInfo>> {
    let rows: Vec<(String, i64, Option<String>)> = conn
        .exec(
            "SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME FROM information_schema.STATISTICS \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
             ORDER BY INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME, SEQ_IN_INDEX",
            (db, table),
        )
        .await
        .map_err(query_err)?;
    let mut out: Vec<IndexInfo> = Vec::new();
    for (name, non_unique, column) in rows {
        // Index fonctionnel : pas de nom de colonne.
        let column = column.unwrap_or_else(|| "(expression)".to_string());
        match out.last_mut() {
            Some(last) if last.name == name => last.columns.push(column),
            _ => out.push(IndexInfo {
                primary: name == "PRIMARY",
                name,
                columns: vec![column],
                unique: non_unique == 0,
                predicate: None,
            }),
        }
    }
    Ok(out)
}

/// Clé primaire et contraintes d'unicité, déduites des index.
fn key_constraints(indexes: &[IndexInfo]) -> Vec<ConstraintInfo> {
    indexes
        .iter()
        .filter(|i| i.unique)
        .map(|i| {
            let (kind, label) = if i.primary {
                (ConstraintKind::PrimaryKey, "PRIMARY KEY")
            } else {
                (ConstraintKind::Unique, "UNIQUE")
            };
            ConstraintInfo {
                name: i.name.clone(),
                kind,
                definition: format!("{label} ({})", i.columns.join(", ")),
            }
        })
        .collect()
}

async fn checks(conn: &mut Conn, db: &str, table: &str) -> Result<Vec<ConstraintInfo>> {
    // MariaDB : nom de contrainte unique par table seulement, `CHECK_CONSTRAINTS` a `TABLE_NAME`.
    // MySQL : nom unique par base, et pas de `TABLE_NAME` dans `CHECK_CONSTRAINTS`.
    let per_table: Option<i64> = conn
        .query_first(
            "SELECT 1 FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = 'information_schema' \
             AND TABLE_NAME = 'CHECK_CONSTRAINTS' AND COLUMN_NAME = 'TABLE_NAME'",
        )
        .await
        .map_err(query_err)?;
    let scope = if per_table.is_some() {
        " AND cc.TABLE_NAME = tc.TABLE_NAME"
    } else {
        ""
    };
    let rows: Vec<(String, String)> = conn
        .exec(
            format!(
                "SELECT cc.CONSTRAINT_NAME, cc.CHECK_CLAUSE \
                 FROM information_schema.TABLE_CONSTRAINTS tc \
                 JOIN information_schema.CHECK_CONSTRAINTS cc \
                   ON cc.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA \
                  AND cc.CONSTRAINT_NAME = tc.CONSTRAINT_NAME{scope} \
                 WHERE tc.CONSTRAINT_TYPE = 'CHECK' AND tc.TABLE_SCHEMA = ? AND tc.TABLE_NAME = ? \
                 ORDER BY cc.CONSTRAINT_NAME"
            ),
            (db, table),
        )
        .await
        .map_err(query_err)?;
    Ok(rows
        .into_iter()
        .map(|(name, definition)| ConstraintInfo {
            name,
            kind: ConstraintKind::Check,
            definition,
        })
        .collect())
}

async fn foreign_keys(conn: &mut Conn, db: &str, table: &str) -> Result<Vec<ForeignKeyInfo>> {
    type Raw = (String, String, String, String, String, String, String);
    let rows: Vec<Raw> = conn
        .exec(
            "SELECT k.CONSTRAINT_NAME, k.COLUMN_NAME, k.REFERENCED_TABLE_SCHEMA, \
                    k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME, \
                    r.UPDATE_RULE, r.DELETE_RULE \
             FROM information_schema.KEY_COLUMN_USAGE k \
             JOIN information_schema.REFERENTIAL_CONSTRAINTS r \
               ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA \
              AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME AND r.TABLE_NAME = k.TABLE_NAME \
             WHERE k.TABLE_SCHEMA = ? AND k.TABLE_NAME = ? AND k.REFERENCED_TABLE_NAME IS NOT NULL \
             ORDER BY k.CONSTRAINT_NAME, k.ORDINAL_POSITION",
            (db, table),
        )
        .await
        .map_err(query_err)?;
    let mut out: Vec<ForeignKeyInfo> = Vec::new();
    for (name, column, ref_db, ref_table, ref_column, on_update, on_delete) in rows {
        match out.last_mut() {
            Some(last) if last.name == name => {
                last.columns.push(column);
                last.ref_columns.push(ref_column);
            }
            _ => out.push(ForeignKeyInfo {
                name,
                columns: vec![column],
                ref_table: TableRef {
                    database: Some(ref_db),
                    schema: None,
                    name: ref_table,
                },
                ref_columns: vec![ref_column],
                on_update,
                on_delete,
            }),
        }
    }
    Ok(out)
}

/// `SHOW CREATE TABLE` / `SHOW CREATE VIEW` (2e colonne), terminé par `;`.
async fn ddl(conn: &mut Conn, db: &str, table: &str, is_view: bool) -> Result<String> {
    let sql = format!(
        "SHOW CREATE {} {}.{}",
        if is_view { "VIEW" } else { "TABLE" },
        MySql.quote_ident(db),
        MySql.quote_ident(table)
    );
    let row: Option<Row> = conn.query_first(sql).await.map_err(query_err)?;
    let create: Option<String> = row.and_then(|r| r.get(1));
    let create = create.ok_or_else(|| CoreError::Query("DDL indisponible.".into()))?;
    Ok(format!("{};", create.trim_end_matches(';')))
}

#[cfg(test)]
mod tests {
    use super::strip_int_width;

    #[test]
    fn strips_integer_display_width_only() {
        assert_eq!(strip_int_width("bigint(20) unsigned"), "bigint unsigned");
        assert_eq!(strip_int_width("int(11)"), "int");
        assert_eq!(strip_int_width("int"), "int");
        assert_eq!(strip_int_width("tinyint(1)"), "tinyint(1)");
        assert_eq!(strip_int_width("tinyint(4)"), "tinyint");
        assert_eq!(strip_int_width("bit(1)"), "bit(1)");
        assert_eq!(
            strip_int_width("int(10) unsigned zerofill"),
            "int(10) unsigned zerofill"
        );
        assert_eq!(strip_int_width("decimal(30,10)"), "decimal(30,10)");
        assert_eq!(strip_int_width("varchar(20)"), "varchar(20)");
        assert_eq!(strip_int_width("enum('ok','ko')"), "enum('ok','ko')");
    }
}
