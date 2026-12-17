/// Particularités SQL propres à chaque moteur.
pub trait Dialect: Send + Sync {
    fn quote_ident(&self, ident: &str) -> String;
    /// `index` commence à 1.
    fn placeholder(&self, index: usize) -> String;
    /// Vrai si `database` qualifie la table quand `schema` est absent (MySQL).
    fn database_qualifies(&self) -> bool {
        false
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
}

impl Dialect for Postgres {
    fn quote_ident(&self, ident: &str) -> String {
        quote_with(ident, '"')
    }
    fn placeholder(&self, index: usize) -> String {
        format!("${index}")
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
    fn placeholders() {
        assert_eq!(Postgres.placeholder(2), "$2");
        assert_eq!(MySql.placeholder(2), "?");
    }
}
