//! Conversion des valeurs MySQL / MariaDB en [`Value`].

use std::fmt::Write;

use mysql_async::consts::{ColumnFlags, ColumnType};
use mysql_async::{Column, Value as My};

use crate::model::{ColumnKind, Value};

/// Jeu de caractères `binary` : données brutes, pas du texte.
const BINARY_CHARSET: u16 = 63;
/// Octets montrés par l'aperçu d'une valeur binaire d'un résultat SQL.
pub(super) const PREVIEW_BYTES: usize = 32;

/// Vrai pour les colonnes lues en aperçu (taille + premiers octets) :
/// chaînes et BLOB de jeu `binary`, BIT, GEOMETRY.
pub(super) fn is_binary(col: &Column) -> bool {
    use ColumnType::*;
    match col.column_type() {
        MYSQL_TYPE_BIT | MYSQL_TYPE_GEOMETRY => true,
        ty => is_string(ty) && col.character_set() == BINARY_CHARSET,
    }
}

fn is_string(ty: ColumnType) -> bool {
    use ColumnType::*;
    matches!(
        ty,
        MYSQL_TYPE_VARCHAR
            | MYSQL_TYPE_VAR_STRING
            | MYSQL_TYPE_STRING
            | MYSQL_TYPE_ENUM
            | MYSQL_TYPE_SET
            | MYSQL_TYPE_TINY_BLOB
            | MYSQL_TYPE_MEDIUM_BLOB
            | MYSQL_TYPE_LONG_BLOB
            | MYSQL_TYPE_BLOB
    )
}

/// Nom affiché : `int`, `bigint unsigned`, `varchar`, `blob`…
pub(super) fn type_name(col: &Column) -> String {
    use ColumnType::*;
    let flags = col.flags();
    let binary = col.character_set() == BINARY_CHARSET;
    let name = match col.column_type() {
        MYSQL_TYPE_TINY => "tinyint",
        MYSQL_TYPE_SHORT => "smallint",
        MYSQL_TYPE_INT24 => "mediumint",
        MYSQL_TYPE_LONG => "int",
        MYSQL_TYPE_LONGLONG => "bigint",
        MYSQL_TYPE_YEAR => "year",
        MYSQL_TYPE_FLOAT => "float",
        MYSQL_TYPE_DOUBLE => "double",
        MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => "decimal",
        MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE => "date",
        MYSQL_TYPE_DATETIME | MYSQL_TYPE_DATETIME2 => "datetime",
        MYSQL_TYPE_TIMESTAMP | MYSQL_TYPE_TIMESTAMP2 => "timestamp",
        MYSQL_TYPE_TIME | MYSQL_TYPE_TIME2 => "time",
        MYSQL_TYPE_JSON => "json",
        MYSQL_TYPE_BIT => "bit",
        MYSQL_TYPE_GEOMETRY => "geometry",
        MYSQL_TYPE_VECTOR => "vector",
        MYSQL_TYPE_NULL => "null",
        _ if flags.contains(ColumnFlags::ENUM_FLAG) => "enum",
        _ if flags.contains(ColumnFlags::SET_FLAG) => "set",
        MYSQL_TYPE_ENUM => "enum",
        MYSQL_TYPE_SET => "set",
        MYSQL_TYPE_TINY_BLOB | MYSQL_TYPE_MEDIUM_BLOB | MYSQL_TYPE_LONG_BLOB | MYSQL_TYPE_BLOB => {
            if binary {
                "blob"
            } else {
                "text"
            }
        }
        MYSQL_TYPE_VARCHAR | MYSQL_TYPE_VAR_STRING => {
            if binary {
                "varbinary"
            } else {
                "varchar"
            }
        }
        MYSQL_TYPE_STRING => {
            if binary {
                "binary"
            } else {
                "char"
            }
        }
        ty => return format!("{ty:?}").to_lowercase(),
    };
    if col.column_type().is_numeric_type() && flags.contains(ColumnFlags::UNSIGNED_FLAG) {
        format!("{name} unsigned")
    } else {
        name.to_string()
    }
}

/// Famille de type d'une colonne ; `TINYINT(1)` (alias `BOOL`) est un booléen.
pub(super) fn column_kind(col: &Column) -> ColumnKind {
    use ColumnType::*;
    if is_binary(col) {
        return ColumnKind::Binary;
    }
    let flags = col.flags();
    match col.column_type() {
        MYSQL_TYPE_TINY if col.column_length() == 1 => ColumnKind::Bool,
        MYSQL_TYPE_TINY
        | MYSQL_TYPE_SHORT
        | MYSQL_TYPE_INT24
        | MYSQL_TYPE_LONG
        | MYSQL_TYPE_LONGLONG
        | MYSQL_TYPE_YEAR
        | MYSQL_TYPE_FLOAT
        | MYSQL_TYPE_DOUBLE
        | MYSQL_TYPE_DECIMAL
        | MYSQL_TYPE_NEWDECIMAL => ColumnKind::Number,
        MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE => ColumnKind::Date,
        MYSQL_TYPE_DATETIME
        | MYSQL_TYPE_DATETIME2
        | MYSQL_TYPE_TIMESTAMP
        | MYSQL_TYPE_TIMESTAMP2 => ColumnKind::Datetime,
        MYSQL_TYPE_TIME | MYSQL_TYPE_TIME2 => ColumnKind::Time,
        MYSQL_TYPE_JSON => ColumnKind::Json,
        MYSQL_TYPE_VECTOR => ColumnKind::Binary,
        MYSQL_TYPE_ENUM => ColumnKind::Enum,
        _ if flags.contains(ColumnFlags::ENUM_FLAG) => ColumnKind::Enum,
        MYSQL_TYPE_SET => ColumnKind::Other,
        _ if flags.contains(ColumnFlags::SET_FLAG) => ColumnKind::Other,
        ty if is_string(ty) => ColumnKind::Text,
        _ => ColumnKind::Other,
    }
}

/// Valeurs de `enum('a','it''s')` (forme de `information_schema.COLUMNS.COLUMN_TYPE`).
pub(super) fn parse_enum_values(column_type: &str) -> Vec<String> {
    let Some(inner) = column_type
        .get(..5)
        .filter(|prefix| prefix.eq_ignore_ascii_case("enum("))
        .and_then(|_| column_type[5..].strip_suffix(')'))
    else {
        return vec![];
    };
    let mut values = Vec::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\'' {
            continue; // séparateurs `,` et espaces
        }
        let mut value = String::new();
        loop {
            match chars.next() {
                None => return values,
                Some('\'') if chars.next_if_eq(&'\'').is_some() => value.push('\''),
                Some('\'') => break,
                Some(c) => value.push(c),
            }
        }
        values.push(value);
    }
    values
}

/// Valeur binaire : taille totale et hexadécimal des `preview_bytes` premiers octets
/// (`None` : tous).
fn bytes_value(bytes: &[u8], preview_bytes: Option<usize>) -> Value {
    let shown = preview_bytes.map_or(bytes, |n| &bytes[..bytes.len().min(n)]);
    let mut preview_hex = String::with_capacity(shown.len() * 2);
    for b in shown {
        // Écrire dans une `String` n'échoue jamais.
        let _ = write!(preview_hex, "{b:02x}");
    }
    Value::Bytes {
        len: bytes.len(),
        preview_hex,
    }
}

/// Convertit une valeur lue (protocole binaire, ou texte en repli) ; n'échoue
/// jamais (repli sur `Value::Unknown`). Une valeur binaire n'est qu'un aperçu.
pub fn mysql_to_value(col: &Column, v: My) -> Value {
    convert(col, v, Some(PREVIEW_BYTES))
}

/// Comme [`mysql_to_value`] ; `preview_bytes` : octets gardés d'une valeur binaire
/// (`None` : tous, pour l'export).
pub(super) fn convert(col: &Column, v: My, preview_bytes: Option<usize>) -> Value {
    use ColumnType::*;
    let ty = col.column_type();
    match v {
        My::NULL => Value::Null,
        My::Int(i) => Value::Int(i),
        My::UInt(u) => unsigned(u),
        // Passer par le texte évite les décimales parasites de f32 → f64 (1.1 → 1.100000023…).
        My::Float(f) => Value::Float(f.to_string().parse().unwrap_or(f64::from(f))),
        My::Double(d) => Value::Float(d),
        My::Date(y, mo, d, h, mi, s, us) => {
            if matches!(ty, MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE) {
                Value::Date(format!("{y:04}-{mo:02}-{d:02}"))
            } else {
                Value::Timestamp(format!(
                    "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}{}",
                    fraction(us, col.decimals())
                ))
            }
        }
        My::Time(neg, days, h, mi, s, us) => Value::Time(format!(
            "{}{:02}:{mi:02}:{s:02}{}",
            if neg { "-" } else { "" },
            u64::from(days) * 24 + u64::from(h),
            fraction(us, col.decimals())
        )),
        My::Bytes(b) => from_bytes(col, b, preview_bytes),
    }
}

fn unsigned(u: u64) -> Value {
    i64::try_from(u).map_or_else(|_| Value::Decimal(u.to_string()), Value::Int)
}

/// `.ffffff` : autant de chiffres que la précision de la colonne, ou 6 si elle
/// est inconnue et que la fraction n'est pas nulle.
fn fraction(us: u32, decimals: u8) -> String {
    let digits = match decimals {
        1..=6 => usize::from(decimals),
        _ if us != 0 => 6,
        _ => return String::new(),
    };
    let full = format!("{us:06}");
    format!(".{}", &full[..digits])
}

fn from_bytes(col: &Column, b: Vec<u8>, preview_bytes: Option<usize>) -> Value {
    use ColumnType::*;
    let ty = col.column_type();
    if is_binary(col) {
        return bytes_value(&b, preview_bytes);
    }
    let text = match String::from_utf8(b) {
        Ok(text) => text,
        Err(e) => {
            return Value::Unknown {
                type_name: type_name(col),
                text: String::from_utf8_lossy(e.as_bytes()).into_owned(),
            }
        }
    };
    let parsed = match ty {
        _ if is_string(ty) => Some(Value::Text(text.clone())),
        MYSQL_TYPE_JSON => Some(
            serde_json::from_str(&text)
                .map(Value::Json)
                .unwrap_or_else(|_| Value::Text(text.clone())),
        ),
        MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => Some(Value::Decimal(text.clone())),
        // Formes texte (protocole texte) des types que le protocole binaire type déjà.
        MYSQL_TYPE_TINY | MYSQL_TYPE_SHORT | MYSQL_TYPE_INT24 | MYSQL_TYPE_LONG
        | MYSQL_TYPE_LONGLONG | MYSQL_TYPE_YEAR => text
            .parse()
            .map(Value::Int)
            .ok()
            .or_else(|| text.parse().map(unsigned).ok()),
        MYSQL_TYPE_FLOAT | MYSQL_TYPE_DOUBLE => text.parse().map(Value::Float).ok(),
        MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE => Some(Value::Date(text.clone())),
        MYSQL_TYPE_DATETIME
        | MYSQL_TYPE_DATETIME2
        | MYSQL_TYPE_TIMESTAMP
        | MYSQL_TYPE_TIMESTAMP2 => Some(Value::Timestamp(text.clone())),
        MYSQL_TYPE_TIME | MYSQL_TYPE_TIME2 => Some(Value::Time(text.clone())),
        _ => None,
    };
    parsed.unwrap_or_else(|| Value::Unknown {
        type_name: type_name(col),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTF8MB4: u16 = 45;
    const BINARY: u16 = 63;

    fn col(ty: ColumnType) -> Column {
        Column::new(ty).with_character_set(BINARY)
    }

    #[test]
    fn enum_values_unquote_doubled_quotes() {
        assert_eq!(parse_enum_values("enum('ok','ko')"), ["ok", "ko"]);
        assert_eq!(
            parse_enum_values("ENUM('it''s','a,b','')"),
            ["it's", "a,b", ""]
        );
        assert!(parse_enum_values("varchar(10)").is_empty());
    }

    #[test]
    fn column_kind_by_type() {
        use ColumnKind::*;
        use ColumnType::*;
        let text = |ty| Column::new(ty).with_character_set(UTF8MB4);
        for (c, kind) in [
            (col(MYSQL_TYPE_TINY).with_column_length(1), Bool),
            (col(MYSQL_TYPE_TINY).with_column_length(4), Number),
            (col(MYSQL_TYPE_LONGLONG), Number),
            (col(MYSQL_TYPE_NEWDECIMAL), Number),
            (col(MYSQL_TYPE_DOUBLE), Number),
            (col(MYSQL_TYPE_YEAR), Number),
            (col(MYSQL_TYPE_DATE), Date),
            (col(MYSQL_TYPE_DATETIME), Datetime),
            (col(MYSQL_TYPE_TIMESTAMP), Datetime),
            (col(MYSQL_TYPE_TIME), Time),
            (col(MYSQL_TYPE_JSON), Json),
            (col(MYSQL_TYPE_BLOB), Binary),
            (col(MYSQL_TYPE_BIT), Binary),
            (text(MYSQL_TYPE_BLOB), Text),
            (text(MYSQL_TYPE_VAR_STRING), Text),
            (
                text(MYSQL_TYPE_STRING).with_flags(ColumnFlags::ENUM_FLAG),
                Enum,
            ),
            (
                text(MYSQL_TYPE_STRING).with_flags(ColumnFlags::SET_FLAG),
                Other,
            ),
        ] {
            assert_eq!(column_kind(&c), kind, "{:?}", c.column_type());
        }
    }

    #[test]
    fn unsigned_bigint_overflow_is_decimal() {
        let c = col(ColumnType::MYSQL_TYPE_LONGLONG).with_flags(ColumnFlags::UNSIGNED_FLAG);
        assert_eq!(
            mysql_to_value(&c, My::UInt(u64::MAX)),
            Value::Decimal("18446744073709551615".into())
        );
        assert_eq!(mysql_to_value(&c, My::UInt(7)), Value::Int(7));
        assert_eq!(type_name(&c), "bigint unsigned");
        assert_eq!(
            mysql_to_value(&col(ColumnType::MYSQL_TYPE_LONG), My::Int(-3)),
            Value::Int(-3)
        );
    }

    #[test]
    fn datetime_and_negative_time() {
        assert_eq!(
            mysql_to_value(
                &col(ColumnType::MYSQL_TYPE_DATETIME),
                My::Date(2026, 1, 2, 3, 4, 5, 123456)
            ),
            Value::Timestamp("2026-01-02 03:04:05.123456".into())
        );
        assert_eq!(
            mysql_to_value(
                &col(ColumnType::MYSQL_TYPE_DATE),
                My::Date(2026, 1, 2, 0, 0, 0, 0)
            ),
            Value::Date("2026-01-02".into())
        );
        assert_eq!(
            mysql_to_value(
                &col(ColumnType::MYSQL_TYPE_TIMESTAMP),
                My::Date(2026, 1, 2, 3, 4, 5, 0)
            ),
            Value::Timestamp("2026-01-02 03:04:05".into())
        );
        assert_eq!(
            mysql_to_value(
                &col(ColumnType::MYSQL_TYPE_DATETIME).with_decimals(3),
                My::Date(2026, 1, 2, 3, 4, 5, 120000)
            ),
            Value::Timestamp("2026-01-02 03:04:05.120".into())
        );
        assert_eq!(
            mysql_to_value(
                &col(ColumnType::MYSQL_TYPE_TIME),
                My::Time(true, 34, 22, 59, 59, 0)
            ),
            Value::Time("-838:59:59".into())
        );
        assert_eq!(
            mysql_to_value(
                &col(ColumnType::MYSQL_TYPE_TIME),
                My::Time(false, 0, 1, 2, 3, 500)
            ),
            Value::Time("01:02:03.000500".into())
        );
    }

    #[test]
    fn text_vs_unknown() {
        let s = Column::new(ColumnType::MYSQL_TYPE_VAR_STRING).with_character_set(UTF8MB4);
        assert_eq!(
            mysql_to_value(&s, My::Bytes("émoji 🚀".as_bytes().to_vec())),
            Value::Text("émoji 🚀".into())
        );
        assert!(matches!(
            mysql_to_value(&s, My::Bytes(vec![0xff, 0xfe])),
            Value::Unknown { .. }
        ));
    }

    #[test]
    fn binary_strings_are_previewed() {
        let b = col(ColumnType::MYSQL_TYPE_BLOB);
        assert!(is_binary(&b));
        assert_eq!(
            mysql_to_value(&b, My::Bytes(vec![0xab; 40])),
            Value::Bytes {
                len: 40,
                preview_hex: "ab".repeat(32)
            }
        );
        assert_eq!(
            convert(&b, My::Bytes(vec![0xab; 40]), None),
            Value::Bytes {
                len: 40,
                preview_hex: "ab".repeat(40)
            }
        );
        let text = Column::new(ColumnType::MYSQL_TYPE_BLOB).with_character_set(UTF8MB4);
        assert!(!is_binary(&text));
        assert_eq!(type_name(&text), "text");
    }

    #[test]
    fn numbers_json_and_null() {
        assert_eq!(
            mysql_to_value(
                &col(ColumnType::MYSQL_TYPE_NEWDECIMAL),
                My::Bytes(b"1.50".to_vec())
            ),
            Value::Decimal("1.50".into())
        );
        assert_eq!(
            mysql_to_value(&col(ColumnType::MYSQL_TYPE_FLOAT), My::Float(1.1)),
            Value::Float(1.1)
        );
        assert_eq!(
            mysql_to_value(&col(ColumnType::MYSQL_TYPE_DOUBLE), My::Double(2.5)),
            Value::Float(2.5)
        );
        assert_eq!(
            mysql_to_value(&col(ColumnType::MYSQL_TYPE_YEAR), My::UInt(2026)),
            Value::Int(2026)
        );
        assert_eq!(
            mysql_to_value(
                &col(ColumnType::MYSQL_TYPE_LONGLONG),
                My::Bytes(b"18446744073709551615".to_vec())
            ),
            Value::Decimal("18446744073709551615".into())
        );
        let j = Column::new(ColumnType::MYSQL_TYPE_JSON).with_character_set(UTF8MB4);
        assert_eq!(
            mysql_to_value(&j, My::Bytes(br#"{"a":1}"#.to_vec())),
            Value::Json(serde_json::json!({"a":1}))
        );
        assert_eq!(
            mysql_to_value(&j, My::Bytes(b"{oops".to_vec())),
            Value::Text("{oops".into())
        );
        assert_eq!(
            mysql_to_value(&col(ColumnType::MYSQL_TYPE_LONG), My::NULL),
            Value::Null
        );
    }

    #[test]
    fn unhandled_type_is_unknown() {
        assert_eq!(
            mysql_to_value(
                &Column::new(ColumnType::MYSQL_TYPE_VECTOR).with_character_set(UTF8MB4),
                My::Bytes(b"[1]".to_vec())
            ),
            Value::Unknown {
                type_name: "vector".into(),
                text: "[1]".into()
            }
        );
    }
}
