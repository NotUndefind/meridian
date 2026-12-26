use crate::error::{CoreError, Result};
use crate::model::{Assign, Change, Filter, FilterOp, KeyPart, PageQuery, Sort, TableRef, Value};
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
            FilterOp::Between => {
                let low = bind(f.value.clone());
                let high = bind(f.to.clone());
                format!("{col} BETWEEN {low} AND {high}")
            }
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
    finish(d, &q.sort, &q.filters, sql, None, Some((q.limit, q.offset)))
}

/// Comme [`select_page`], sans pagination : toutes les lignes, filtrées et triées.
pub fn select_all(d: &dyn Dialect, table: &TableRef, sort: &[Sort], filters: &[Filter]) -> Built {
    let sql = format!("SELECT * FROM {}", qualified_table(d, table));
    finish(d, sort, filters, sql, None, None)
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
    /// Taille (`_m{i}_len`) et valeur entière en hexadécimal (`_m{i}`).
    BytesFull,
}

const PREVIEW_BYTES: u32 = crate::driver::PREVIEW_BYTES as u32;
const TABLE_ALIAS: &str = "_t";

/// Comme [`select_page`], mais chaque colonne `i` est lue sous l'alias `_m{i}`
/// selon sa [`Projection`] ; la table est aliasée `_t`.
pub fn select_page_projected(
    d: &dyn Dialect,
    q: &PageQuery,
    columns: &[(String, Projection)],
) -> Built {
    let alias = d.quote_ident(TABLE_ALIAS);
    let sql = projected_select(d, &q.table, columns, &alias);
    finish(
        d,
        &q.sort,
        &q.filters,
        sql,
        Some(&alias),
        Some((q.limit, q.offset)),
    )
}

/// [`select_page_projected`] sans `LIMIT` ni `OFFSET` (export).
pub fn select_all_projected(
    d: &dyn Dialect,
    table: &TableRef,
    sort: &[Sort],
    filters: &[Filter],
    columns: &[(String, Projection)],
) -> Built {
    let alias = d.quote_ident(TABLE_ALIAS);
    let sql = projected_select(d, table, columns, &alias);
    finish(d, sort, filters, sql, Some(&alias), None)
}

/// `SELECT <colonnes projetées> FROM <table> AS <alias>`.
fn projected_select(
    d: &dyn Dialect,
    table: &TableRef,
    columns: &[(String, Projection)],
    alias: &str,
) -> String {
    let list: Vec<String> = columns
        .iter()
        .enumerate()
        .map(|(i, (name, projection))| {
            let col = format!("{alias}.{}", d.quote_ident(name));
            let out = d.quote_ident(&format!("_m{i}"));
            let len = d.quote_ident(&format!("_m{i}_len"));
            match projection {
                Projection::Plain => format!("{col} AS {out}"),
                Projection::Text => format!("{} AS {out}", d.text_cast(&col)),
                Projection::BytesPreview => format!(
                    "{} AS {len}, {} AS {out}",
                    d.byte_length(&col),
                    d.hex_prefix(&col, PREVIEW_BYTES)
                ),
                Projection::BytesFull => format!(
                    "{} AS {len}, {} AS {out}",
                    d.byte_length(&col),
                    d.hex_full(&col)
                ),
            }
        })
        .collect();
    format!(
        "SELECT {} FROM {} AS {alias}",
        list.join(", "),
        qualified_table(d, table)
    )
}

/// Ajoute le filtre, le tri (colonnes préfixées par `qualifier` s'il est donné) et,
/// si `page` = `(limit, offset)` est donné, la pagination.
fn finish(
    d: &dyn Dialect,
    sort: &[Sort],
    filters: &[Filter],
    mut sql: String,
    qualifier: Option<&str>,
    page: Option<(u32, u64)>,
) -> Built {
    let mut params = Vec::new();
    sql.push_str(&where_clause(d, filters, qualifier, &mut params));
    if !sort.is_empty() {
        let order: Vec<String> = sort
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
    if let Some((limit, offset)) = page {
        sql.push_str(&format!(" LIMIT {} OFFSET {offset}", u64::from(limit) + 1));
    }
    Built { sql, params }
}

pub fn count_rows(d: &dyn Dialect, t: &TableRef, filters: &[Filter]) -> Built {
    let mut params = Vec::new();
    let mut sql = format!("SELECT COUNT(*) FROM {}", qualified_table(d, t));
    sql.push_str(&where_clause(d, filters, None, &mut params));
    Built { sql, params }
}

/// Texte d'une valeur de clé primaire, lié comme paramètre.
pub fn key_text(v: &Value) -> Result<String> {
    match v {
        Value::Int(i) => Ok(i.to_string()),
        Value::Bool(b) => Ok(if *b { "1" } else { "0" }.to_string()),
        Value::Float(f) => Ok(f.to_string()),
        Value::Decimal(s)
        | Value::Text(s)
        | Value::Date(s)
        | Value::Time(s)
        | Value::Timestamp(s)
        | Value::Uuid(s) => Ok(s.clone()),
        Value::Null => Err(CoreError::Invalid("Clé primaire NULL".into())),
        Value::Json(_) | Value::Bytes { .. } | Value::Array(_) | Value::Unknown { .. } => Err(
            CoreError::Unsupported("Clé primaire de type non pris en charge".into()),
        ),
    }
}

/// ` WHERE k1 = $n AND …` ; les valeurs de clé vont dans `params`.
fn key_clause(d: &dyn Dialect, key: &[KeyPart], params: &mut Vec<Param>) -> Result<String> {
    if key.is_empty() {
        return Err(CoreError::Invalid("Clé primaire manquante".into()));
    }
    let mut rules = Vec::with_capacity(key.len());
    for k in key {
        params.push(Some(key_text(&k.value)?));
        rules.push(format!(
            "{} = {}",
            d.quote_ident(&k.column),
            d.placeholder(params.len())
        ));
    }
    Ok(format!(" WHERE {}", rules.join(" AND ")))
}

fn bind_assigns(d: &dyn Dialect, assigns: &[Assign], params: &mut Vec<Param>) -> Vec<String> {
    assigns
        .iter()
        .map(|a| {
            params.push(a.value.clone());
            format!(
                "{} = {}",
                d.quote_ident(&a.column),
                d.placeholder(params.len())
            )
        })
        .collect()
}

/// Construit l'`UPDATE`, l'`INSERT` ou le `DELETE` d'une modification ;
/// toutes les valeurs sont liées en paramètres (SET d'abord, puis clé).
pub fn build_change(d: &dyn Dialect, t: &TableRef, c: &Change) -> Result<Built> {
    let table = qualified_table(d, t);
    let mut params = Vec::new();
    let sql = match c {
        Change::Update { key, set } => {
            if set.is_empty() {
                return Err(CoreError::Invalid("Aucune colonne à modifier".into()));
            }
            let sets = bind_assigns(d, set, &mut params);
            let clause = key_clause(d, key, &mut params)?;
            format!("UPDATE {table} SET {}{clause}", sets.join(", "))
        }
        Change::Delete { key } => {
            let clause = key_clause(d, key, &mut params)?;
            format!("DELETE FROM {table}{clause}")
        }
        Change::Insert { values } => {
            if values.is_empty() {
                d.insert_default_values(&table)
            } else {
                let cols: Vec<String> = values.iter().map(|a| d.quote_ident(&a.column)).collect();
                let marks: Vec<String> = values
                    .iter()
                    .map(|a| {
                        params.push(a.value.clone());
                        d.placeholder(params.len())
                    })
                    .collect();
                format!(
                    "INSERT INTO {table} ({}) VALUES ({})",
                    cols.join(", "),
                    marks.join(", ")
                )
            }
        }
    };
    Ok(Built { sql, params })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;
    use crate::model::{
        Assign, Change, Filter, FilterOp, KeyPart, PageQuery, Sort, TableRef, Value,
    };
    use crate::sql::dialect::{MySql, Postgres, Sqlite};
    use serde_json::json;

    fn tref(schema: Option<&str>, db: Option<&str>) -> TableRef {
        TableRef {
            database: db.map(Into::into),
            schema: schema.map(Into::into),
            name: "t".into(),
        }
    }

    fn kp(column: &str, value: Value) -> KeyPart {
        KeyPart {
            column: column.into(),
            value,
        }
    }

    fn asg(column: &str, value: Option<&str>) -> Assign {
        Assign {
            column: column.into(),
            value: value.map(Into::into),
        }
    }

    #[test]
    fn key_text_keeps_big_ints() {
        assert_eq!(
            key_text(&Value::Int(9007199254740993)).unwrap(),
            "9007199254740993"
        );
        assert_eq!(key_text(&Value::Bool(true)).unwrap(), "1");
        assert_eq!(key_text(&Value::Bool(false)).unwrap(), "0");
        assert_eq!(key_text(&Value::Text("a".into())).unwrap(), "a");
        assert!(matches!(key_text(&Value::Null), Err(CoreError::Invalid(_))));
        assert!(matches!(
            key_text(&Value::Bytes {
                len: 1,
                preview_hex: "00".into()
            }),
            Err(CoreError::Unsupported(_))
        ));
    }

    #[test]
    fn update_sets_then_keys() {
        let c = Change::Update {
            key: vec![kp("id", Value::Int(7))],
            set: vec![asg("name", Some("Zoé")), asg("note", None)],
        };
        let b = build_change(&Postgres, &tref(Some("public"), None), &c).unwrap();
        assert_eq!(
            b.sql,
            r#"UPDATE "public"."t" SET "name" = $1, "note" = $2 WHERE "id" = $3"#
        );
        assert_eq!(b.params, vec![Some("Zoé".into()), None, Some("7".into())]);
    }

    #[test]
    fn assign_empty_string_is_not_null() {
        let c = Change::Update {
            key: vec![kp("id", Value::Int(1))],
            set: vec![asg("name", Some(""))],
        };
        let b = build_change(&Sqlite, &tref(Some("main"), None), &c).unwrap();
        assert_eq!(b.params[0], Some(String::new()));
    }

    #[test]
    fn delete_with_composite_key() {
        let c = Change::Delete {
            key: vec![kp("a", Value::Int(1)), kp("b", Value::Text("x".into()))],
        };
        let b = build_change(&MySql, &tref(None, Some("shop")), &c).unwrap();
        assert_eq!(b.sql, "DELETE FROM `shop`.`t` WHERE `a` = ? AND `b` = ?");
        assert_eq!(b.params, vec![Some("1".into()), Some("x".into())]);
    }

    #[test]
    fn insert_with_and_without_columns() {
        let with = Change::Insert {
            values: vec![asg("n", Some("v"))],
        };
        let b = build_change(&Sqlite, &tref(Some("main"), None), &with).unwrap();
        assert_eq!(b.sql, r#"INSERT INTO "main"."t" ("n") VALUES (?)"#);
        assert_eq!(b.params, vec![Some("v".into())]);
        let none = Change::Insert { values: vec![] };
        let b = build_change(&Sqlite, &tref(Some("main"), None), &none).unwrap();
        assert_eq!(b.sql, r#"INSERT INTO "main"."t" DEFAULT VALUES"#);
        assert!(b.params.is_empty());
        let b = build_change(&MySql, &tref(None, Some("shop")), &none).unwrap();
        assert_eq!(b.sql, "INSERT INTO `shop`.`t` () VALUES ()");
    }

    #[test]
    fn update_without_set_or_key_is_invalid() {
        let t = tref(Some("main"), None);
        let no_set = Change::Update {
            key: vec![kp("id", Value::Int(1))],
            set: vec![],
        };
        assert!(matches!(
            build_change(&Sqlite, &t, &no_set),
            Err(CoreError::Invalid(_))
        ));
        let no_key = Change::Update {
            key: vec![],
            set: vec![asg("n", Some("x"))],
        };
        assert!(matches!(
            build_change(&Sqlite, &t, &no_key),
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            build_change(&Sqlite, &t, &Change::Delete { key: vec![] }),
            Err(CoreError::Invalid(_))
        ));
    }

    #[test]
    fn change_json_shape() {
        let c: Change = serde_json::from_value(json!({
            "kind":"update",
            "key":[{"column":"id","value":{"t":"Int","v":"1"}}],
            "set":[{"column":"n","value":"x"},{"column":"m","value":null}]
        }))
        .unwrap();
        assert_eq!(
            c,
            Change::Update {
                key: vec![kp("id", Value::Int(1))],
                set: vec![asg("n", Some("x")), asg("m", None)],
            }
        );
    }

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
            to: String::new(),
        }
    }

    fn between(column: &str, from: &str, to: &str) -> Filter {
        Filter {
            to: to.into(),
            ..f(column, FilterOp::Between, from)
        }
    }

    #[test]
    fn between_binds_two_numbered_params() {
        let q = query(
            Some("public"),
            None,
            vec![
                f("n", FilterOp::Eq, "x"),
                between("at", "2026-01-01", "2026-12-31 23:59:59"),
                f("k", FilterOp::Gt, "3"),
            ],
        );
        let b = select_page(&Postgres, &q);
        assert!(
            b.sql
                .contains(r#"WHERE "n" = $1 AND "at" BETWEEN $2 AND $3 AND "k" > $4 LIMIT"#),
            "{}",
            b.sql
        );
        assert_eq!(
            b.params,
            vec![
                Some("x".into()),
                Some("2026-01-01".into()),
                Some("2026-12-31 23:59:59".into()),
                Some("3".into())
            ]
        );
        let b = count_rows(
            &MySql,
            &tref(None, Some("shop")),
            &[between("id", "1", "9")],
        );
        assert_eq!(
            b.sql,
            "SELECT COUNT(*) FROM `shop`.`t` WHERE `id` BETWEEN ? AND ?"
        );
        assert_eq!(b.params, vec![Some("1".into()), Some("9".into())]);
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
        assert_eq!(f.to, "");
        let f: Filter =
            serde_json::from_value(json!({"column":"x","op":"between","value":"1","to":"5"}))
                .unwrap();
        assert_eq!(f, between("x", "1", "5"));
    }

    #[test]
    fn select_all_projected_has_no_limit_and_keeps_filters_and_sort() {
        let t = TableRef {
            database: None,
            schema: Some("public".into()),
            name: "t".into(),
        };
        let sort = [Sort {
            column: "id".into(),
            descending: true,
        }];
        let b = select_all_projected(
            &Postgres,
            &t,
            &sort,
            &[f("id", FilterOp::Gt, "5")],
            &[
                ("id".into(), Projection::Plain),
                ("b".into(), Projection::BytesFull),
            ],
        );
        assert_eq!(
            b.sql,
            r#"SELECT "_t"."id" AS "_m0", octet_length("_t"."b") AS "_m1_len", encode("_t"."b", 'hex') AS "_m1" FROM "public"."t" AS "_t" WHERE "_t"."id" > $1 ORDER BY "_t"."id" DESC"#
        );
        assert_eq!(b.params, vec![Some("5".into())]);
    }

    #[test]
    fn select_all_reads_every_column_without_limit() {
        let t = TableRef {
            database: None,
            schema: Some("main".into()),
            name: "t".into(),
        };
        let sort = [Sort {
            column: "id".into(),
            descending: false,
        }];
        let b = select_all(&Sqlite, &t, &sort, &[f("id", FilterOp::Le, "10")]);
        assert_eq!(
            b.sql,
            r#"SELECT * FROM "main"."t" WHERE "id" <= ? ORDER BY "id" ASC"#
        );
        assert_eq!(b.params, vec![Some("10".into())]);
    }

    #[test]
    fn hex_full_per_dialect() {
        assert_eq!(Postgres.hex_full("\"b\""), "encode(\"b\", 'hex')");
        assert_eq!(MySql.hex_full("`b`"), "LOWER(HEX(`b`))");
        assert_eq!(Sqlite.hex_full("\"b\""), "lower(hex(\"b\"))");
    }
}
