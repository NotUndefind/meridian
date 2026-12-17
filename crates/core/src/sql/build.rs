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
    let mut sql = format!("SELECT * FROM {}", qualified_table(d, &q.table));
    if !q.sort.is_empty() {
        let order: Vec<String> = q
            .sort
            .iter()
            .map(|s| {
                format!(
                    "{} {}",
                    d.quote_ident(&s.column),
                    if s.descending { "DESC" } else { "ASC" }
                )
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
