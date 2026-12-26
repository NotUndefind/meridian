//! Export CSV / JSON en flux : [`ExportWriter`] (pur, n'écrit que dans le `Write` fourni)
//! et [`run_export`], qui relie `Driver::export` à un fichier.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{self, Receiver};

use crate::driver::{Driver, EXPORT_CHANNEL_CAPACITY};
use crate::error::{CoreError, Result};
use crate::model::{Column, ExportBatch, ExportSource, QueryChannel, Value};

/// `progress` est appelé toutes les `PROGRESS_EVERY` lignes écrites.
const PROGRESS_EVERY: u64 = 10_000;

/// Exporte `src` vers `path` : écrit `<path>.part`, renomme à la fin. Ferme toujours le canal.
/// Erreur, annulation ou fermeture de session → `.part` supprimé, `path` d'origine intact.
/// `progress(n)` est appelé toutes les 10 000 lignes et une fois à la fin avec le total.
pub async fn run_export(
    driver: Arc<dyn Driver>,
    ch: QueryChannel,
    src: ExportSource,
    opts: ExportOptions,
    path: PathBuf,
    progress: impl Fn(u64) + Send + 'static,
) -> Result<u64> {
    let part = part_path(&path);
    let (tx, rx) = mpsc::channel(EXPORT_CHANNEL_CAPACITY);
    let writer = tokio::task::spawn_blocking({
        let part = part.clone();
        move || {
            let written = write_part(rx, &part, opts, &progress);
            (written, progress)
        }
    });
    let read = driver.export(&ch, &src, tx).await;
    let written = writer.await;
    driver.close_channel(&ch.id).await;

    let io_err = |e: &dyn std::fmt::Display| {
        CoreError::Io(format!("Impossible d'écrire {} : {e}", path.display()))
    };
    // Une erreur d'écriture prime : le driver n'a vu qu'un récepteur abandonné.
    let outcome = match (read, written) {
        (_, Err(join)) => Err(io_err(&join)),
        (_, Ok((Err(e), _))) => Err(io_err(&e)),
        (Err(e), _) => Err(e),
        (Ok(total), Ok((Ok(()), progress))) => std::fs::rename(&part, &path)
            .map(|()| {
                progress(total);
                total
            })
            .map_err(|e| io_err(&e)),
    };
    if outcome.is_err() {
        remove_part(&part);
    }
    outcome
}

/// `<path>.part`, dans le même dossier pour que le renommage final soit atomique.
fn part_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

fn remove_part(part: &Path) {
    // Absent (dossier non inscriptible, rien reçu) : rien à faire.
    let _ = std::fs::remove_file(part);
}

/// Écrit les lots reçus dans `part` jusqu'à la fermeture du canal. En cas d'erreur,
/// `rx` est abandonné : le driver s'arrête sur `Cancelled`.
fn write_part(
    mut rx: Receiver<ExportBatch>,
    part: &Path,
    opts: ExportOptions,
    progress: &dyn Fn(u64),
) -> io::Result<()> {
    let file = BufWriter::new(File::create(part)?);
    // Canal fermé avant `Columns` : le driver a échoué, son erreur sera rendue.
    let Some(ExportBatch::Columns(columns)) = rx.blocking_recv() else {
        return Ok(());
    };
    let mut writer = ExportWriter::new(file, opts, &columns)?;
    let mut rows = 0u64;
    while let Some(batch) = rx.blocking_recv() {
        let ExportBatch::Rows(batch) = batch else {
            continue;
        };
        for row in &batch {
            writer.write_row(row)?;
            rows += 1;
            if rows.is_multiple_of(PROGRESS_EVERY) {
                progress(rows);
            }
        }
    }
    writer
        .finish()?
        .into_inner()
        .map_err(|e| e.into_error())?
        .sync_all()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Csv,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportOptions {
    pub format: ExportFormat,
    #[serde(default)]
    pub bom: bool,
}

/// Au-delà de 2^53 un entier n'est plus représentable exactement côté JS.
const MAX_SAFE_INT: u64 = 1 << 53;

pub struct ExportWriter<W: Write> {
    out: W,
    format: ExportFormat,
    /// Clés JSON déjà sérialisées (avec guillemets), dans l'ordre des colonnes.
    json_keys: Vec<Vec<u8>>,
    rows: usize,
}

impl<W: Write> ExportWriter<W> {
    /// Écrit le BOM éventuel et l'en-tête CSV, ou `[` en JSON.
    pub fn new(mut out: W, opts: ExportOptions, columns: &[Column]) -> io::Result<Self> {
        let mut json_keys = Vec::new();
        match opts.format {
            ExportFormat::Csv => {
                if opts.bom {
                    out.write_all("\u{FEFF}".as_bytes())?;
                }
                for (i, c) in columns.iter().enumerate() {
                    if i > 0 {
                        out.write_all(b",")?;
                    }
                    write_csv_text(&mut out, &c.name)?;
                }
                out.write_all(b"\r\n")?;
            }
            ExportFormat::Json => {
                for name in unique_keys(columns) {
                    json_keys.push(serde_json::to_vec(&name).map_err(io::Error::from)?);
                }
                out.write_all(b"[")?;
            }
        }
        Ok(Self {
            out,
            format: opts.format,
            json_keys,
            rows: 0,
        })
    }

    pub fn write_row(&mut self, row: &[Value]) -> io::Result<()> {
        match self.format {
            ExportFormat::Csv => {
                for (i, v) in row.iter().enumerate() {
                    if i > 0 {
                        self.out.write_all(b",")?;
                    }
                    if let Some(s) = csv_field(v) {
                        write_csv_text(&mut self.out, &s)?;
                    }
                }
                self.out.write_all(b"\r\n")?;
            }
            ExportFormat::Json => {
                self.out
                    .write_all(if self.rows == 0 { b"\n{" } else { b",\n{" })?;
                for (i, (key, v)) in self.json_keys.iter().zip(row).enumerate() {
                    if i > 0 {
                        self.out.write_all(b",")?;
                    }
                    self.out.write_all(key)?;
                    self.out.write_all(b":")?;
                    serde_json::to_writer(&mut self.out, &json_value(v))
                        .map_err(io::Error::from)?;
                }
                self.out.write_all(b"}")?;
            }
        }
        self.rows += 1;
        Ok(())
    }

    /// Écrit la fin (`\n]\n` en JSON) et rend la sortie, vidée.
    pub fn finish(mut self) -> io::Result<W> {
        if self.format == ExportFormat::Json {
            self.out.write_all(b"\n]\n")?;
        }
        self.out.flush()?;
        Ok(self.out)
    }
}

/// Noms de clés JSON uniques : `a`, `a_2`, `a_3`… sans jamais empiéter sur un vrai nom de colonne.
fn unique_keys(columns: &[Column]) -> Vec<String> {
    let real: HashSet<&str> = columns.iter().map(|c| c.name.as_str()).collect();
    let mut used: HashSet<String> = HashSet::new();
    columns
        .iter()
        .map(|c| {
            let mut key = c.name.clone();
            let mut n = 1;
            while used.contains(&key) {
                n += 1;
                key = format!("{}_{n}", c.name);
                while real.contains(key.as_str()) && key != c.name {
                    n += 1;
                    key = format!("{}_{n}", c.name);
                }
            }
            used.insert(key.clone());
            key
        })
        .collect()
}

fn write_csv_text<W: Write>(out: &mut W, s: &str) -> io::Result<()> {
    let needs_quotes = s.is_empty()
        || s.contains([',', '"', '\r', '\n'])
        || s.starts_with(' ')
        || s.ends_with(' ');
    if !needs_quotes {
        return out.write_all(s.as_bytes());
    }
    out.write_all(b"\"")?;
    out.write_all(s.replace('"', "\"\"").as_bytes())?;
    out.write_all(b"\"")
}

/// Texte d'une cellule CSV ; `None` = NULL (champ vide non entouré).
pub fn csv_field(v: &Value) -> Option<String> {
    Some(match v {
        Value::Null => return None,
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) if f.is_nan() => "NaN".into(),
        Value::Float(f) if f.is_infinite() => {
            if *f > 0.0 { "Infinity" } else { "-Infinity" }.into()
        }
        Value::Float(f) => format!("{f}"),
        Value::Decimal(s)
        | Value::Text(s)
        | Value::Date(s)
        | Value::Time(s)
        | Value::Timestamp(s)
        | Value::Uuid(s) => s.clone(),
        Value::Json(j) => j.to_string(),
        Value::Array(_) => json_value(v).to_string(),
        Value::Bytes { preview_hex, .. } => format!("0x{preview_hex}"),
        Value::Unknown { text, .. } => text.clone(),
    })
}

pub fn json_value(v: &Value) -> serde_json::Value {
    use serde_json::Value as J;
    match v {
        Value::Null => J::Null,
        Value::Bool(b) => J::Bool(*b),
        Value::Int(n) if n.unsigned_abs() <= MAX_SAFE_INT => J::from(*n),
        Value::Int(n) => J::String(n.to_string()),
        Value::Float(f) => serde_json::Number::from_f64(*f).map_or(J::Null, J::Number),
        Value::Json(j) => j.clone(),
        Value::Array(items) => J::Array(items.iter().map(json_value).collect()),
        other => J::String(csv_field(other).unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Column, ColumnKind, Value};
    use serde_json::json;

    fn cols(names: &[&str]) -> Vec<Column> {
        names
            .iter()
            .map(|n| Column {
                name: (*n).into(),
                type_name: "text".into(),
                editable: true,
                kind: ColumnKind::default(),
                enum_values: vec![],
            })
            .collect()
    }

    fn run(format: ExportFormat, names: &[&str], rows: Vec<Vec<Value>>, bom: bool) -> String {
        let mut w =
            ExportWriter::new(Vec::new(), ExportOptions { format, bom }, &cols(names)).unwrap();
        for r in &rows {
            w.write_row(r).unwrap();
        }
        String::from_utf8(w.finish().unwrap()).unwrap()
    }
    fn csv(names: &[&str], rows: Vec<Vec<Value>>, bom: bool) -> String {
        run(ExportFormat::Csv, names, rows, bom)
    }
    fn json(names: &[&str], rows: Vec<Vec<Value>>) -> String {
        run(ExportFormat::Json, names, rows, false)
    }

    #[test]
    fn csv_header_and_crlf() {
        assert_eq!(
            csv(
                &["id", "name"],
                vec![vec![Value::Int(1), Value::Text("a".into())]],
                false
            ),
            "id,name\r\n1,a\r\n"
        );
    }
    #[test]
    fn csv_quotes_only_when_needed() {
        let f = |s: &str| csv_field(&Value::Text(s.into())).unwrap();
        let out = csv(
            &["c"],
            [
                "a,b",
                "say \"hi\"",
                "l1\nl2",
                "x\r",
                " pad",
                "pad ",
                "plain",
            ]
            .iter()
            .map(|s| vec![Value::Text((*s).into())])
            .collect(),
            false,
        );
        assert_eq!(
            out,
            "c\r\n\"a,b\"\r\n\"say \"\"hi\"\"\"\r\n\"l1\nl2\"\r\n\"x\r\"\r\n\" pad\"\r\n\"pad \"\r\nplain\r\n"
        );
        assert_eq!(f("plain"), "plain");
    }
    #[test]
    fn csv_header_names_are_quoted_too() {
        assert_eq!(csv(&["a,b"], vec![], false), "\"a,b\"\r\n");
    }
    #[test]
    fn csv_null_vs_empty_string() {
        assert_eq!(
            csv(
                &["a", "b"],
                vec![vec![Value::Null, Value::Text(String::new())]],
                false
            ),
            "a,b\r\n,\"\"\r\n"
        );
    }
    #[test]
    fn csv_bom_only_when_asked() {
        assert!(csv(&["id"], vec![], true).starts_with("\u{FEFF}id"));
        assert!(csv(&["id"], vec![], false).starts_with("id"));
    }
    #[test]
    fn csv_accents_and_emoji_are_utf8() {
        let mut w = ExportWriter::new(
            Vec::new(),
            ExportOptions {
                format: ExportFormat::Csv,
                bom: false,
            },
            &cols(&["t"]),
        )
        .unwrap();
        w.write_row(&[Value::Text("émoji 🚀".into())]).unwrap();
        let bytes = w.finish().unwrap();
        assert_eq!(bytes, "t\r\némoji 🚀\r\n".as_bytes());
    }
    #[test]
    fn csv_no_rows_is_header_only() {
        assert_eq!(csv(&["id"], vec![], false), "id\r\n");
    }

    #[test]
    fn dates_times_timestamps_pass_through() {
        for (v, s) in [
            (Value::Date("2026-01-02".into()), "2026-01-02"),
            (Value::Time("-838:59:59".into()), "-838:59:59"),
            (Value::Time("03:04:05.123456".into()), "03:04:05.123456"),
            (
                Value::Timestamp("2026-01-02 03:04:05+00".into()),
                "2026-01-02 03:04:05+00",
            ),
            (
                Value::Timestamp("2026-01-02T03:04:05.123456".into()),
                "2026-01-02T03:04:05.123456",
            ),
            (Value::Timestamp("infinity".into()), "infinity"),
            (Value::Timestamp("-infinity".into()), "-infinity"),
            (Value::Date("0000-00-00".into()), "0000-00-00"),
            (Value::Date("0001-01-01 BC".into()), "0001-01-01 BC"),
        ] {
            assert_eq!(csv_field(&v).as_deref(), Some(s));
            assert_eq!(json_value(&v), json!(s));
        }
    }
    #[test]
    fn big_ints_are_exact() {
        assert_eq!(
            json_value(&Value::Int(9_007_199_254_740_992)),
            json!(9_007_199_254_740_992_i64)
        );
        assert_eq!(
            json_value(&Value::Int(-9_007_199_254_740_992)),
            json!(-9_007_199_254_740_992_i64)
        );
        assert_eq!(
            json_value(&Value::Int(9_007_199_254_740_993)),
            json!("9007199254740993")
        );
        assert_eq!(
            json_value(&Value::Int(-9_007_199_254_740_993)),
            json!("-9007199254740993")
        );
        assert_eq!(
            json_value(&Value::Int(i64::MIN)),
            json!("-9223372036854775808")
        );
        assert_eq!(
            csv_field(&Value::Int(i64::MIN)).as_deref(),
            Some("-9223372036854775808")
        );
    }
    #[test]
    fn decimals_are_strings_without_scientific_notation() {
        let d = Value::Decimal("123456789012345678901234567890.1234567890".into());
        assert_eq!(
            json_value(&d),
            json!("123456789012345678901234567890.1234567890")
        );
        assert_eq!(
            csv_field(&d).as_deref(),
            Some("123456789012345678901234567890.1234567890")
        );
        assert_eq!(
            json_value(&Value::Decimal("0.0000001".into())),
            json!("0.0000001")
        );
        assert_eq!(
            csv_field(&Value::Decimal("18446744073709551615".into())).as_deref(),
            Some("18446744073709551615")
        );
    }
    #[test]
    fn floats_finite_and_special() {
        assert_eq!(json_value(&Value::Float(1.5)), json!(1.5));
        assert_eq!(csv_field(&Value::Float(0.1)).as_deref(), Some("0.1"));
        assert_eq!(json_value(&Value::Float(f64::NAN)), json!(null));
        assert_eq!(json_value(&Value::Float(f64::INFINITY)), json!(null));
        assert_eq!(json_value(&Value::Float(f64::NEG_INFINITY)), json!(null));
        assert_eq!(csv_field(&Value::Float(f64::NAN)).as_deref(), Some("NaN"));
        assert_eq!(
            csv_field(&Value::Float(f64::INFINITY)).as_deref(),
            Some("Infinity")
        );
        assert_eq!(
            csv_field(&Value::Float(f64::NEG_INFINITY)).as_deref(),
            Some("-Infinity")
        );
    }
    #[test]
    fn bools() {
        assert_eq!(csv_field(&Value::Bool(true)).as_deref(), Some("true"));
        assert_eq!(csv_field(&Value::Bool(false)).as_deref(), Some("false"));
        assert_eq!(json_value(&Value::Bool(true)), json!(true));
        assert_eq!(json_value(&Value::Bool(false)), json!(false));
    }
    #[test]
    fn json_and_arrays() {
        let j = Value::Json(json!({"a":1,"é":"🚀"}));
        assert_eq!(json_value(&j), json!({"a":1,"é":"🚀"}));
        assert_eq!(csv_field(&j).as_deref(), Some(r#"{"a":1,"é":"🚀"}"#));
        let arr = Value::Array(vec![
            Value::Text("x,y".into()),
            Value::Null,
            Value::Text("q\"uote".into()),
            Value::Int(9_007_199_254_740_993),
        ]);
        assert_eq!(
            json_value(&arr),
            json!(["x,y", null, "q\"uote", "9007199254740993"])
        );
        assert_eq!(
            csv_field(&arr).as_deref(),
            Some(r#"["x,y",null,"q\"uote","9007199254740993"]"#)
        );
    }
    #[test]
    fn bytes_are_full_hex() {
        let b = Value::Bytes {
            len: 2,
            preview_hex: "00ff".into(),
        };
        assert_eq!(csv_field(&b).as_deref(), Some("0x00ff"));
        assert_eq!(json_value(&b), json!("0x00ff"));
        assert_eq!(
            csv_field(&Value::Bytes {
                len: 0,
                preview_hex: String::new()
            })
            .as_deref(),
            Some("0x")
        );
    }
    #[test]
    fn uuid_and_unknown_as_text() {
        let u = Value::Uuid("6f9619ff-8b86-d011-b42d-00c04fc964ff".into());
        assert_eq!(
            csv_field(&u).as_deref(),
            Some("6f9619ff-8b86-d011-b42d-00c04fc964ff")
        );
        assert_eq!(
            json_value(&u),
            json!("6f9619ff-8b86-d011-b42d-00c04fc964ff")
        );
        let k = Value::Unknown {
            type_name: "interval".into(),
            text: "1 day".into(),
        };
        assert_eq!(csv_field(&k).as_deref(), Some("1 day"));
        assert_eq!(json_value(&k), json!("1 day"));
    }

    #[test]
    fn json_array_of_objects_in_column_order() {
        assert_eq!(
            json(
                &["z", "a"],
                vec![
                    vec![Value::Int(1), Value::Null],
                    vec![Value::Int(2), Value::Text("".into())]
                ]
            ),
            "[\n{\"z\":1,\"a\":null},\n{\"z\":2,\"a\":\"\"}\n]\n"
        );
    }
    #[test]
    fn json_no_rows_is_empty_array() {
        assert_eq!(json(&["a"], vec![]), "[\n]\n");
    }
    #[test]
    fn json_duplicate_column_names_get_suffix() {
        assert_eq!(
            json(
                &["a", "a", "a"],
                vec![vec![Value::Int(1), Value::Int(2), Value::Int(3)]]
            ),
            "[\n{\"a\":1,\"a_2\":2,\"a_3\":3}\n]\n"
        );
    }
    #[test]
    fn json_duplicate_suffix_does_not_collide_with_real_column() {
        assert_eq!(
            json(
                &["a", "a", "a_2"],
                vec![vec![Value::Int(1), Value::Int(2), Value::Int(3)]]
            ),
            "[\n{\"a\":1,\"a_3\":2,\"a_2\":3}\n]\n"
        );
    }
    #[test]
    fn csv_header_keeps_duplicate_names() {
        assert_eq!(csv(&["a", "a"], vec![], false), "a,a\r\n");
    }
    #[test]
    fn json_keys_are_escaped() {
        assert_eq!(
            json(&["a\"b"], vec![vec![Value::Int(1)]]),
            "[\n{\"a\\\"b\":1}\n]\n"
        );
    }
    #[test]
    fn json_output_parses_back() {
        let row = vec![
            Value::Null,
            Value::Bool(true),
            Value::Int(i64::MAX),
            Value::Float(f64::NAN),
            Value::Decimal("1.50".into()),
            Value::Text("t\"\n".into()),
            Value::Json(json!({"k":[1,2]})),
            Value::Bytes {
                len: 1,
                preview_hex: "ab".into(),
            },
            Value::Date("2026-01-02".into()),
            Value::Time("01:02:03".into()),
            Value::Timestamp("2026-01-02 01:02:03".into()),
            Value::Uuid("u".into()),
            Value::Array(vec![Value::Int(1)]),
            Value::Unknown {
                type_name: "x".into(),
                text: "y".into(),
            },
        ];
        let names: Vec<String> = (0..row.len()).map(|i| format!("c{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let out = json(&names, vec![row.clone(), row]);
        let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 2);
        assert_eq!(parsed[0]["c2"], json!("9223372036854775807"));
    }
    #[test]
    fn json_ignores_bom_option() {
        let out = run(ExportFormat::Json, &["a"], vec![], true);
        assert_eq!(out, "[\n]\n");
    }
}
