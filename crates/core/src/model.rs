use serde::{Deserialize, Serialize};

/// Nombre de lignes d'une table ; `estimated` vaut vrai quand il vient des statistiques du moteur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowCount {
    pub rows: u64,
    pub estimated: bool,
}

/// Valeur de cellule. `Int` est sérialisé en chaîne (précision JS limitée à 2^53).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "v")]
pub enum Value {
    Null,
    Bool(bool),
    Int(#[serde(with = "int_as_string")] i64),
    Float(f64),
    Decimal(String),
    Text(String),
    Json(serde_json::Value),
    Bytes { len: usize, preview_hex: String },
    Date(String),
    Time(String),
    Timestamp(String),
    Uuid(String),
    Array(Vec<Value>),
    Unknown { type_name: String, text: String },
}

mod int_as_string {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &i64, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(v)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableRef {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ObjectKind {
    Table,
    View,
    Function,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DbObject {
    pub name: String,
    pub kind: ObjectKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SchemaObjects {
    pub schema: Option<String>,
    pub objects: Vec<DbObject>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub type_name: String,
    /// Faux pour les colonnes que l'éditeur ne sait pas modifier (binaires).
    pub editable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sort {
    pub column: String,
    pub descending: bool,
}

/// Opérateur d'un filtre de colonne.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    IsNull,
    IsNotNull,
    In,
}

/// Règle de filtrage ; les règles d'une requête sont combinées par AND.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub column: String,
    pub op: FilterOp,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageQuery {
    pub table: TableRef,
    pub sort: Vec<Sort>,
    pub offset: u64,
    pub limit: u32,
    #[serde(default)]
    pub filters: Vec<Filter>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
    pub offset: u64,
    pub has_more: bool,
}

/// Colonne de clé et valeur courante identifiant une ligne.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyPart {
    pub column: String,
    pub value: Value,
}

/// Affectation d'une colonne ; `None` vaut `NULL`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assign {
    pub column: String,
    pub value: Option<String>,
}

/// Modification d'une ligne.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Change {
    Update { key: Vec<KeyPart>, set: Vec<Assign> },
    Insert { values: Vec<Assign> },
    Delete { key: Vec<KeyPart> },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn int_serializes_as_string() {
        assert_eq!(
            serde_json::to_value(Value::Int(9007199254740993)).unwrap(),
            json!({"t":"Int","v":"9007199254740993"})
        );
    }

    #[test]
    fn int_roundtrips() {
        let v: Value = serde_json::from_value(json!({"t":"Int","v":"-42"})).unwrap();
        assert_eq!(v, Value::Int(-42));
    }

    #[test]
    fn null_and_empty_text_differ() {
        assert_eq!(
            serde_json::to_value(Value::Null).unwrap(),
            json!({"t":"Null"})
        );
        assert_eq!(
            serde_json::to_value(Value::Text(String::new())).unwrap(),
            json!({"t":"Text","v":""})
        );
    }

    #[test]
    fn object_kind_is_lowercase() {
        assert_eq!(
            serde_json::to_value(ObjectKind::View).unwrap(),
            json!("view")
        );
    }
}
