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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    /// Type complet : `varchar(50)`, `numeric(40,10)`, `mood`, `text[]`.
    pub type_name: String,
    pub nullable: bool,
    /// Expression SQL telle que le moteur la donne.
    pub default: Option<String>,
    pub primary_key: bool,
    /// Expression d'une colonne générée / identity.
    pub generated: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexInfo {
    pub name: String,
    /// Colonnes ou expressions, dans l'ordre.
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
    /// Index partiel (`WHERE …`).
    pub predicate: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForeignKeyInfo {
    pub name: String,
    pub columns: Vec<String>,
    pub ref_table: TableRef,
    pub ref_columns: Vec<String>,
    /// `NO ACTION`, `CASCADE`, `SET NULL`, `SET DEFAULT` ou `RESTRICT`.
    pub on_update: String,
    pub on_delete: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintKind {
    PrimaryKey,
    Unique,
    Check,
    Exclusion,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConstraintInfo {
    pub name: String,
    pub kind: ConstraintKind,
    pub definition: String,
}

/// Structure d'une table ou d'une vue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableStructure {
    pub columns: Vec<ColumnInfo>,
    pub indexes: Vec<IndexInfo>,
    pub foreign_keys: Vec<ForeignKeyInfo>,
    pub constraints: Vec<ConstraintInfo>,
    /// Instruction de création, prête à copier.
    pub ddl: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SchemaObjects {
    pub schema: Option<String>,
    pub objects: Vec<DbObject>,
}

/// Famille de type d'une colonne, déterminée par le driver ; elle décide des
/// opérateurs et du champ de saisie proposés par les filtres.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Text,
    Number,
    Bool,
    Date,
    Datetime,
    Time,
    Uuid,
    Json,
    Enum,
    Binary,
    Array,
    #[default]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub type_name: String,
    /// Faux pour les colonnes que l'éditeur ne sait pas modifier (binaires).
    pub editable: bool,
    #[serde(default)]
    pub kind: ColumnKind,
    /// Valeurs possibles d'une colonne `Enum`, dans l'ordre de déclaration.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enum_values: Vec<String>,
}

/// Connexion dédiée à un onglet de requête.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryChannel {
    pub id: String,
    pub database: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryResult {
    /// Vide si l'instruction ne renvoie pas de lignes. `editable` toujours faux.
    pub columns: Vec<Column>,
    /// Au plus `max_rows` lignes.
    pub rows: Vec<Vec<Value>>,
    /// Lignes renvoyées par le serveur, y compris celles non gardées.
    pub total_rows: u64,
    /// Lignes modifiées, pour une instruction sans colonnes ; `None` sinon.
    pub affected: Option<u64>,
    pub elapsed_ms: u64,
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
    /// `value <= colonne <= to` (bornes incluses).
    Between,
}

/// Règle de filtrage ; les règles d'une requête sont combinées par AND.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub column: String,
    pub op: FilterOp,
    #[serde(default)]
    pub value: String,
    /// Borne haute de `Between` ; ignorée par les autres opérateurs.
    #[serde(default)]
    pub to: String,
}

/// Ce qu'exporte `Driver::export`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ExportSource {
    /// Table ou vue entière, avec tri et filtres (pas de pagination).
    Table {
        table: TableRef,
        #[serde(default)]
        sort: Vec<Sort>,
        #[serde(default)]
        filters: Vec<Filter>,
    },
    /// Une instruction SQL qui renvoie des lignes, relancée sans limite.
    Query {
        database: Option<String>,
        sql: String,
    },
}

/// Message envoyé par `Driver::export` : `Columns` d'abord, puis des lots de lignes.
#[derive(Debug, Clone, PartialEq)]
pub enum ExportBatch {
    Columns(Vec<Column>),
    Rows(Vec<Vec<Value>>),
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
    fn db_object_detail_is_omitted_when_none() {
        let o = DbObject {
            name: "t".into(),
            kind: ObjectKind::Table,
            detail: None,
        };
        assert_eq!(
            serde_json::to_value(&o).unwrap(),
            json!({"name":"t","kind":"table"})
        );
    }

    #[test]
    fn constraint_kind_is_snake_case() {
        assert_eq!(
            serde_json::to_value(ConstraintKind::PrimaryKey).unwrap(),
            json!("primary_key")
        );
    }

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
    fn column_kind_and_enum_values_serialize() {
        let c = Column {
            name: "m".into(),
            type_name: "mood".into(),
            editable: true,
            kind: ColumnKind::Enum,
            enum_values: vec!["ok".into(), "ko".into()],
        };
        assert_eq!(
            serde_json::to_value(&c).unwrap(),
            json!({"name":"m","type_name":"mood","editable":true,"kind":"enum","enum_values":["ok","ko"]})
        );
        let plain = Column {
            kind: ColumnKind::Datetime,
            enum_values: vec![],
            ..c
        };
        let v = serde_json::to_value(&plain).unwrap();
        assert_eq!(v["kind"], json!("datetime"));
        assert!(v.get("enum_values").is_none(), "{v}");
    }

    #[test]
    fn object_kind_is_lowercase() {
        assert_eq!(
            serde_json::to_value(ObjectKind::View).unwrap(),
            json!("view")
        );
    }
}
