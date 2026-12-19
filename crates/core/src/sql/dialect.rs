/// Particularités SQL propres à chaque moteur.
pub trait Dialect: Send + Sync {
    fn quote_ident(&self, ident: &str) -> String;
    /// `index` commence à 1.
    fn placeholder(&self, index: usize) -> String;
    /// Vrai si `database` qualifie la table quand `schema` est absent (MySQL).
    fn database_qualifies(&self) -> bool {
        false
    }
    /// Expression convertie en texte.
    fn text_cast(&self, expr: &str) -> String {
        expr.to_string()
    }
    /// Opérateur de comparaison de texte avec motif (`ESCAPE '!'` ajouté par l'appelant).
    fn like_op(&self) -> &'static str {
        "LIKE"
    }
    /// Taille en octets d'une valeur binaire.
    fn byte_length(&self, expr: &str) -> String;
    /// `n` premiers octets d'une valeur binaire, en hexadécimal minuscule.
    fn hex_prefix(&self, expr: &str, n: u32) -> String;
    /// Valeur binaire entière, en hexadécimal minuscule.
    fn hex_full(&self, expr: &str) -> String;
    /// Insertion d'une ligne n'utilisant que les valeurs par défaut.
    fn insert_default_values(&self, table: &str) -> String {
        format!("INSERT INTO {table} DEFAULT VALUES")
    }
}

fn quote_with(ident: &str, q: char) -> String {
    let doubled = format!("{q}{q}");
    format!("{q}{}{q}", ident.replace(q, &doubled))
}

pub struct Sqlite;
pub struct Postgres;
pub struct MySql;

impl Dialect for Sqlite {
    fn quote_ident(&self, ident: &str) -> String {
        quote_with(ident, '"')
    }
    fn placeholder(&self, _index: usize) -> String {
        "?".into()
    }
    fn byte_length(&self, expr: &str) -> String {
        format!("length(CAST({expr} AS BLOB))")
    }
    fn hex_prefix(&self, expr: &str, n: u32) -> String {
        format!("lower(hex(substr(CAST({expr} AS BLOB), 1, {n})))")
    }
    fn hex_full(&self, expr: &str) -> String {
        format!("lower(hex({expr}))")
    }
}

impl Dialect for Postgres {
    fn quote_ident(&self, ident: &str) -> String {
        quote_with(ident, '"')
    }
    fn placeholder(&self, index: usize) -> String {
        format!("${index}")
    }
    fn text_cast(&self, expr: &str) -> String {
        format!("{expr}::text")
    }
    fn like_op(&self) -> &'static str {
        "ILIKE"
    }
    fn byte_length(&self, expr: &str) -> String {
        format!("octet_length({expr})")
    }
    fn hex_prefix(&self, expr: &str, n: u32) -> String {
        format!("encode(substring({expr} from 1 for {n}), 'hex')")
    }
    fn hex_full(&self, expr: &str) -> String {
        format!("encode({expr}, 'hex')")
    }
}

impl Dialect for MySql {
    fn quote_ident(&self, ident: &str) -> String {
        quote_with(ident, '`')
    }
    fn placeholder(&self, _index: usize) -> String {
        "?".into()
    }
    fn database_qualifies(&self) -> bool {
        true
    }
    fn byte_length(&self, expr: &str) -> String {
        format!("OCTET_LENGTH({expr})")
    }
    fn hex_prefix(&self, expr: &str, n: u32) -> String {
        format!("LOWER(HEX(LEFT({expr}, {n})))")
    }
    fn hex_full(&self, expr: &str) -> String {
        format!("LOWER(HEX({expr}))")
    }
    fn insert_default_values(&self, table: &str) -> String {
        format!("INSERT INTO {table} () VALUES ()")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_ident_escapes_embedded_quotes() {
        assert_eq!(Sqlite.quote_ident(r#"my "table""#), r#""my ""table""""#);
        assert_eq!(MySql.quote_ident("a`b"), "`a``b`");
    }

    #[test]
    fn projection_helpers() {
        assert_eq!(Postgres.text_cast("x"), "x::text");
        assert_eq!(MySql.text_cast("x"), "x");
        assert_eq!(Sqlite.text_cast("x"), "x");
        assert_eq!(Postgres.byte_length("x"), "octet_length(x)");
        assert_eq!(MySql.byte_length("x"), "OCTET_LENGTH(x)");
        assert_eq!(Sqlite.byte_length("x"), "length(CAST(x AS BLOB))");
        assert_eq!(
            Postgres.hex_prefix("x", 4),
            "encode(substring(x from 1 for 4), 'hex')"
        );
        assert_eq!(MySql.hex_prefix("x", 4), "LOWER(HEX(LEFT(x, 4)))");
        assert_eq!(
            Sqlite.hex_prefix("x", 4),
            "lower(hex(substr(CAST(x AS BLOB), 1, 4)))"
        );
    }

    #[test]
    fn placeholders() {
        assert_eq!(Postgres.placeholder(2), "$2");
        assert_eq!(MySql.placeholder(2), "?");
    }
}
