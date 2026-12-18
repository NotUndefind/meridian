use crate::model::{Filter, FilterOp, PageQuery, TableRef};
use crate::sql::dialect::Dialect;

/// Requête SQL et ses paramètres liés.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub sql: String,
    pub params: Vec<Param>,
}

/// Paramètre lié : texte, ou `NULL` (`None`).
pub type Param = Option<String>;

/// Motif `LIKE` (caractère d'échappement `!`) pour `Contains`, `NotContains`,
/// `StartsWith` et `EndsWith`.
pub fn like_pattern(op: FilterOp, value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(c, '!' | '%' | '_') {
            escaped.push('!');
        }
        escaped.push(c);
    }
    match op {
        FilterOp::StartsWith => format!("{escaped}%"),
        FilterOp::EndsWith => format!("%{escaped}"),
        _ => format!("%{escaped}%"),
    }
}

/// Construit ` WHERE …` (vide sans filtre) ; les valeurs vont dans `params`.
fn where_clause(
    d: &dyn Dialect,
    filters: &[Filter],
    qualifier: Option<&str>,
    params: &mut Vec<Param>,
) -> String {
    let mut rules: Vec<String> = Vec::with_capacity(filters.len());
    for f in filters {
        let mut col = d.quote_ident(&f.column);
        if let Some(t) = qualifier {
            col = format!("{t}.{col}");
        }
        let mut bind = |v: String| {
            params.push(Some(v));
            d.placeholder(params.len())
        };
        let rule = match f.op {
            FilterOp::Eq => format!("{col} = {}", bind(f.value.clone())),
            FilterOp::Ne => format!("{col} <> {}", bind(f.value.clone())),
            FilterOp::Lt => format!("{col} < {}", bind(f.value.clone())),
            FilterOp::Le => format!("{col} <= {}", bind(f.value.clone())),
            FilterOp::Gt => format!("{col} > {}", bind(f.value.clone())),
            FilterOp::Ge => format!("{col} >= {}", bind(f.value.clone())),
            FilterOp::Contains | FilterOp::StartsWith | FilterOp::EndsWith => format!(
                "{} {} {} ESCAPE '!'",
                d.text_cast(&col),
                d.like_op(),
                bind(like_pattern(f.op, &f.value))
            ),
            FilterOp::NotContains => format!(
                "NOT ({} {} {} ESCAPE '!')",
                d.text_cast(&col),
                d.like_op(),
                bind(like_pattern(f.op, &f.value))
            ),
            FilterOp::IsNull => format!("{col} IS NULL"),
            FilterOp::IsNotNull => format!("{col} IS NOT NULL"),
            FilterOp::In => {
                let items: Vec<&str> = f
                    .value
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                if items.is_empty() {
                    "1 = 0".to_string()
                } else {
                    let marks: Vec<String> = items.iter().map(|s| bind((*s).to_string())).collect();
                    format!("{col} IN ({})", marks.join(", "))
                }
            }
        };
        rules.push(rule);
    }
    if rules.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", rules.join(" AND "))
    }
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

/// Ajoute le filtre, le tri (colonnes préfixées par `qualifier` s'il est donné) et la pagination.
fn finish_page(d: &dyn Dialect, q: &PageQuery, mut sql: String, qualifier: Option<&str>) -> Built {
    let mut params = Vec::new();
    sql.push_str(&where_clause(d, &q.filters, qualifier, &mut params));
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
    Built { sql, params }
}

pub fn count_rows(d: &dyn Dialect, t: &TableRef, filters: &[Filter]) -> Built {
    let mut params = Vec::new();
    let mut sql = format!("SELECT COUNT(*) FROM {}", qualified_table(d, t));
    sql.push_str(&where_clause(d, filters, None, &mut params));
    Built { sql, params }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Filter, FilterOp, PageQuery, Sort, TableRef};
    use crate::sql::dialect::{MySql, Postgres, Sqlite};
    use serde_json::json;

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
            filters: vec![],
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
            filters: vec![],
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
            filters: vec![],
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
            filters: vec![],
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
            count_rows(&Sqlite, &t, &[]).sql,
            r#"SELECT COUNT(*) FROM "main"."t""#
        );
    }

    fn f(column: &str, op: FilterOp, value: &str) -> Filter {
        Filter {
            column: column.into(),
            op,
            value: value.into(),
        }
    }

    fn query(schema: Option<&str>, db: Option<&str>, filters: Vec<Filter>) -> PageQuery {
        PageQuery {
            table: TableRef {
                database: db.map(Into::into),
                schema: schema.map(Into::into),
                name: "t".into(),
            },
            sort: vec![],
            offset: 0,
            limit: 300,
            filters,
        }
    }

    #[test]
    fn like_pattern_escapes_wildcards() {
        assert_eq!(
            like_pattern(FilterOp::Contains, "50%_off!"),
            "%50!%!_off!!%"
        );
        assert_eq!(like_pattern(FilterOp::StartsWith, "ab"), "ab%");
        assert_eq!(like_pattern(FilterOp::EndsWith, "ab"), "%ab");
    }

    #[test]
    fn filters_build_where_with_numbered_params() {
        let mut q = query(
            Some("public"),
            None,
            vec![
                f("email", FilterOp::Contains, "@g"),
                f("age", FilterOp::Ge, "18"),
                f("deleted_at", FilterOp::IsNull, ""),
            ],
        );
        q.table.name = "users".into();
        let b = select_page(&Postgres, &q);
        assert_eq!(
            b.sql,
            concat!(
                r#"SELECT * FROM "public"."users" WHERE "email"::text ILIKE $1 ESCAPE '!' "#,
                r#"AND "age" >= $2 AND "deleted_at" IS NULL LIMIT 301 OFFSET 0"#
            )
        );
        assert_eq!(b.params, vec![Some("%@g%".into()), Some("18".into())]);
    }

    #[test]
    fn in_list_splits_trims_and_skips_empty() {
        let q = query(
            None,
            Some("shop"),
            vec![f("id", FilterOp::In, " 1, 2 ,,3 ")],
        );
        let b = select_page(&MySql, &q);
        assert!(b.sql.contains("`id` IN (?, ?, ?)"), "{}", b.sql);
        assert_eq!(
            b.params,
            vec![Some("1".into()), Some("2".into()), Some("3".into())]
        );
    }

    #[test]
    fn empty_in_list_matches_nothing() {
        let q = query(None, Some("shop"), vec![f("id", FilterOp::In, " , ")]);
        let b = select_page(&MySql, &q);
        assert!(b.sql.contains("WHERE 1 = 0"), "{}", b.sql);
        assert!(b.params.is_empty());
    }

    #[test]
    fn not_contains_wraps_in_not() {
        let q = query(Some("main"), None, vec![f("n", FilterOp::NotContains, "x")]);
        let b = select_page(&Sqlite, &q);
        assert!(
            b.sql.contains(r#"NOT ("n" LIKE ? ESCAPE '!')"#),
            "{}",
            b.sql
        );
        assert_eq!(b.params, vec![Some("%x%".into())]);
    }

    #[test]
    fn projected_select_qualifies_where_before_order_by() {
        let mut q = query(Some("public"), None, vec![f("id", FilterOp::Eq, "7")]);
        q.sort = vec![Sort {
            column: "id".into(),
            descending: true,
        }];
        let b = select_page_projected(&Postgres, &q, &[("id".into(), Projection::Plain)]);
        assert_eq!(
            b.sql,
            concat!(
                r#"SELECT "_t"."id" AS "_m0" FROM "public"."t" AS "_t" "#,
                r#"WHERE "_t"."id" = $1 ORDER BY "_t"."id" DESC LIMIT 301 OFFSET 0"#
            )
        );
        assert_eq!(b.params, vec![Some("7".into())]);
    }

    #[test]
    fn count_rows_with_filters() {
        let t = TableRef {
            database: None,
            schema: Some("main".into()),
            name: "t".into(),
        };
        let b = count_rows(&Sqlite, &t, &[f("label", FilterOp::StartsWith, "a")]);
        assert_eq!(
            b.sql,
            r#"SELECT COUNT(*) FROM "main"."t" WHERE "label" LIKE ? ESCAPE '!'"#
        );
        assert_eq!(b.params, vec![Some("a%".into())]);
    }

    #[test]
    fn filter_json_shape() {
        let f: Filter =
            serde_json::from_value(json!({"column":"x","op":"not_contains","value":"a"})).unwrap();
        assert_eq!(f.op, FilterOp::NotContains);
        let f: Filter = serde_json::from_value(json!({"column":"x","op":"is_null"})).unwrap();
        assert_eq!(f.value, "");
    }
}
