//! Lecture en flux d'une source d'export sur la connexion d'un canal.

use rusqlite::{Connection, Statement};
use tokio::sync::mpsc::Sender;

use super::{convert_full, prepare_single, result_columns, run_err, table_columns};
use crate::driver::{export_writes_refused, EXPORT_BATCH_ROWS};
use crate::error::{CoreError, Result};
use crate::model::{Column, ExportBatch, ExportSource, Value};
use crate::sql::{select_all, Param, Sqlite};

/// Envoie `Columns` puis les lignes par lots de `EXPORT_BATCH_ROWS`. À appeler hors
/// du runtime async : `blocking_send` attend que l'écriture du fichier suive.
pub(super) fn stream(
    conn: &Connection,
    src: &ExportSource,
    tx: &Sender<ExportBatch>,
) -> Result<u64> {
    let (mut stmt, columns, params) = prepare(conn, src)?;
    let types: Vec<String> = columns.iter().map(|c| c.type_name.to_lowercase()).collect();
    send(tx, ExportBatch::Columns(columns))?;
    let mut cursor = stmt
        .query(rusqlite::params_from_iter(params))
        .map_err(run_err)?;
    let (mut batch, mut total) = (Vec::with_capacity(EXPORT_BATCH_ROWS), 0u64);
    while let Some(row) = cursor.next().map_err(run_err)? {
        let cells = types
            .iter()
            .enumerate()
            .map(|(i, t)| row.get_ref(i).map(|v| convert_full(v, t)).map_err(run_err))
            .collect::<Result<Vec<_>>>()?;
        batch.push(cells);
        if batch.len() == EXPORT_BATCH_ROWS {
            total += send_rows(tx, &mut batch)?;
        }
    }
    if !batch.is_empty() {
        total += send_rows(tx, &mut batch)?;
    }
    Ok(total)
}

/// Instruction prête à lire, ses colonnes et ses paramètres.
fn prepare<'c>(
    conn: &'c Connection,
    src: &ExportSource,
) -> Result<(Statement<'c>, Vec<Column>, Vec<Param>)> {
    match src {
        ExportSource::Table {
            table,
            sort,
            filters,
        } => {
            // Même lecture que `page` (SELECT *), sans pagination.
            let built = select_all(&Sqlite, table, sort, filters);
            let stmt = conn.prepare(&built.sql).map_err(run_err)?;
            let columns = table_columns(&stmt);
            Ok((stmt, columns, built.params))
        }
        // SQLite n'a qu'une base : `database` est ignoré.
        ExportSource::Query { sql, .. } => {
            let stmt = prepare_single(conn, sql)?;
            let columns = result_columns(&stmt);
            if columns.is_empty() {
                return Err(CoreError::Query(
                    "Cette instruction ne renvoie pas de lignes : rien à exporter.".into(),
                ));
            }
            // Refusée avant toute exécution : `DELETE … RETURNING` renvoie des lignes.
            if !stmt.readonly() {
                return Err(export_writes_refused());
            }
            Ok((stmt, columns, vec![]))
        }
    }
}

/// Envoie le lot courant et le vide ; renvoie son nombre de lignes.
fn send_rows(tx: &Sender<ExportBatch>, batch: &mut Vec<Vec<Value>>) -> Result<u64> {
    let rows = std::mem::replace(batch, Vec::with_capacity(EXPORT_BATCH_ROWS));
    let n = rows.len() as u64;
    send(tx, ExportBatch::Rows(rows))?;
    Ok(n)
}

/// Récepteur abandonné (export annulé ou écriture en échec) → `Cancelled`.
fn send(tx: &Sender<ExportBatch>, batch: ExportBatch) -> Result<()> {
    tx.blocking_send(batch).map_err(|_| CoreError::Cancelled)
}
