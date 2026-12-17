use crate::model::{PageQuery, TableRef, Value};
use crate::sql::dialect::Dialect;

/// Requête SQL et ses paramètres liés.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub sql: String,
    pub params: Vec<Value>,
}

pub fn qualified_table(d: &dyn Dialect, t: &TableRef) -> String {
    let qualifier = match (&t.schema, &t.database) {
        (Some(s), _) => Some(s),
        (None, Some(db)) if d.database_qualifies() => Some(db),
        _ => None,
    };
    match qualifier {
        Some(q) => format!("{}.{}", d.quote_ident(q), d.quote_ident(&t.name)),
        None => d.quote_ident(&t.name),
    }
}

/// Demande `limit + 1` lignes pour détecter s'il existe une page suivante.
pub fn select_page(d: &dyn Dialect, q: &PageQuery) -> Built {
    let sql = format!("SELECT * FROM {}", qualified_table(d, &q.table));
    finish_page(d, q, sql, None)
}

/// Lecture d'une colonne dans [`select_page_projected`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Projection {
    /// Valeur telle quelle.
    Plain,
    /// Valeur convertie en texte par le moteur.
    Text,
    /// Taille (`_m{i}_len`) et 32 premiers octets en hexadécimal (`_m{i}`).
    BytesPreview,
}

const PREVIEW_BYTES: u32 = 32;
const TABLE_ALIAS: &str = "_t";

/// Comme [`select_page`], mais chaque colonne `i` est lue sous l'alias `_m{i}`
/// selon sa [`Projection`] ; la table est aliasée `_t`.
pub fn select_page_projected(
    d: &dyn Dialect,
    q: &PageQuery,
    columns: &[(String, Projection)],
) -> Built {
    let alias = d.quote_ident(TABLE_ALIAS);
    let list: Vec<String> = columns
        .iter()
        .enumerate()
        .map(|(i, (name, projection))| {
            let col = format!("{alias}.{}", d.quote_ident(name));
            let out = d.quote_ident(&format!("_m{i}"));
            match projection {
                Projection::Plain => format!("{col} AS {out}"),
                Projection::Text => format!("{} AS {out}", d.text_cast(&col)),
                Projection::BytesPreview => format!(
                    "{} AS {}, {} AS {out}",
                    d.byte_length(&col),
                    d.quote_ident(&format!("_m{i}_len")),
                    d.hex_prefix(&col, PREVIEW_BYTES)
                ),
            }
        })
        .collect();
    let sql = format!(
        "SELECT {} FROM {} AS {alias}",
        list.join(", "),
        qualified_table(d, &q.table)
    );
    finish_page(d, q, sql, Some(&alias))
}

/// Ajoute le tri (colonnes préfixées par `qualifier` s'il est donné) et la pagination.
fn finish_page(d: &dyn Dialect, q: &PageQuery, mut sql: String, qualifier: Option<&str>) -> Built {
    if !q.sort.is_empty() {
        let order: Vec<String> = q
            .sort
            .iter()
            .map(|s| {
                let col = d.quote_ident(&s.column);
                let col = match qualifier {
                    Some(t) => format!("{t}.{col}"),
                    None => col,
                };
                format!("{col} {}", if s.descending { "DESC" } else { "ASC" })
            })
            .collect();
        sql.push_str(" ORDER BY ");
        sql.push_str(&order.join(", "));
    }
    sql.push_str(&format!(
        " LIMIT {} OFFSET {}",
        u64::from(q.limit) + 1,
        q.offset
    ));
    Built {
        sql,
        params: vec![],
    }
}

pub fn count_rows(d: &dyn Dialect, t: &TableRef) -> Built {
    Built {
        sql: format!("SELECT COUNT(*) FROM {}", qualified_table(d, t)),
        params: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PageQuery, Sort, TableRef};
    use crate::sql::dialect::{MySql, Postgres, Sqlite};

    #[test]
    fn select_page_reserved_word_table() {
        let q = PageQuery {
            table: TableRef {
                database: None,
                schema: Some("main".into()),
                name: "order".into(),
            },
            sort: vec![],
            offset: 0,
            limit: 300,
        };
        assert_eq!(
            select_page(&Sqlite, &q).sql,
            r#"SELECT * FROM "main"."order" LIMIT 301 OFFSET 0"#
        );
    }

    #[test]
    fn select_page_sorts_in_order() {
        let q = PageQuery {
            table: TableRef {
                database: None,
                schema: Some("public".into()),
                name: "users".into(),
            },
            sort: vec![
                Sort {
                    column: "created at".into(),
                    descending: true,
                },
                Sort {
                    column: "id".into(),
                    descending: false,
                },
            ],
            offset: 600,
            limit: 300,
        };
        assert_eq!(
            select_page(&Postgres, &q).sql,
            r#"SELECT * FROM "public"."users" ORDER BY "created at" DESC, "id" ASC LIMIT 301 OFFSET 600"#
        );
    }

    #[test]
    fn mysql_uses_database_as_qualifier() {
        let t = TableRef {
            database: Some("shop".into()),
            schema: None,
            name: "items".into(),
        };
        assert_eq!(qualified_table(&MySql, &t), "`shop`.`items`");
    }

    #[test]
    fn projected_select_qualifies_order_by() {
        let q = PageQuery {
            table: TableRef {
                database: None,
                schema: Some("public".into()),
                name: "t".into(),
            },
            sort: vec![Sort {
                column: "id".into(),
                descending: true,
            }],
            offset: 0,
            limit: 300,
        };
        let b = select_page_projected(
            &Postgres,
            &q,
            &[
                ("id".into(), Projection::Text),
                ("b".into(), Projection::BytesPreview),
            ],
        );
        assert_eq!(
            b.sql,
            concat!(
                r#"SELECT "_t"."id"::text AS "_m0", octet_length("_t"."b") AS "_m1_len", "#,
                r#"encode(substring("_t"."b" from 1 for 32), 'hex') AS "_m1" FROM "public"."t" AS "_t" "#,
                r#"ORDER BY "_t"."id" DESC LIMIT 301 OFFSET 0"#
            )
        );
    }

    #[test]
    fn projected_select_plain_mysql() {
        let q = PageQuery {
            table: TableRef {
                database: Some("shop".into()),
                schema: None,
                name: "items".into(),
            },
            sort: vec![],
            offset: 10,
            limit: 5,
        };
        let b = select_page_projected(&MySql, &q, &[("n".into(), Projection::Plain)]);
        assert_eq!(
            b.sql,
            "SELECT `_t`.`n` AS `_m0` FROM `shop`.`items` AS `_t` LIMIT 6 OFFSET 10"
        );
    }

    #[test]
    fn count_rows_sql() {
        let t = TableRef {
            database: None,
            schema: Some("main".into()),
            name: "t".into(),
        };
        assert_eq!(
            count_rows(&Sqlite, &t).sql,
            r#"SELECT COUNT(*) FROM "main"."t""#
        );
    }
}
