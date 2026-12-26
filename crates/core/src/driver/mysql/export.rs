//! Lecture en flux d'une source d'export sur la connexion d'un canal.
//!
//! Table : `exec_iter` (protocole préparé, paramètres des filtres), chaque colonne lue
//! telle quelle, binaire compris : octets bruts, sans la limite de `HEX()` (NULL au-delà de
//! `max_allowed_packet / 2`). Requête : `query_iter` (protocole texte, comme `run`), dans une
//! transaction `READ ONLY` refermée par `ROLLBACK` : l'export la relance, et un
//! `DELETE … RETURNING` (MariaDB) ne doit pas modifier la base une seconde fois. Les lignes
//! sont lues une à une, au rythme de l'écriture du fichier.

use std::sync::atomic::Ordering;

use futures_util::StreamExt;
use mysql_async::prelude::{Protocol, Queryable};
use mysql_async::{Conn, QueryResult, Row};
use tokio::sync::mpsc::Sender;

use super::{
    query_err, result_column, to_params, value, MyChannel, MySqlDriver, QUERY_INTERRUPTED,
};
use crate::driver::export_writes_refused;
use crate::driver::sink::ExportSink;
use crate::error::{CoreError, Result};
use crate::model::{Column, ExportBatch, ExportSource, Value};
use crate::sql::{select_all_projected, MySql, Projection};

/// `ER_UNSUPPORTED_PS` : instruction refusée par le protocole préparé.
const UNSUPPORTED_PS: u16 = 1295;
/// `ER_CANT_EXECUTE_IN_READ_ONLY_TRANSACTION` : écriture dans une transaction `READ ONLY`.
const READ_ONLY_TRANSACTION: u16 = 1792;

/// Envoie `Columns` puis les lignes de `src` par lots. Le verrou de la connexion du
/// canal est tenu par l'appelant pendant tout l'export.
pub(super) async fn stream(
    driver: &MySqlDriver,
    channel: &MyChannel,
    conn: &mut Conn,
    src: &ExportSource,
    tx: Sender<ExportBatch>,
) -> Result<u64> {
    let sink = ExportSink::new(tx);
    match src {
        ExportSource::Table {
            table,
            sort,
            filters,
        } => {
            let (columns, _) = driver
                .table_columns(conn, table)
                .await
                .map_err(|e| cancelled_or(channel, e))?;
            let projected: Vec<_> = columns
                .iter()
                .map(|c| (c.name.clone(), Projection::Plain))
                .collect();
            let built = select_all_projected(&MySql, table, sort, filters, &projected);
            stop_if_cancelled(channel)?;
            let result = conn
                .exec_iter(built.sql.as_str(), to_params(&built.params))
                .await
                .map_err(export_err)?;
            pump(driver, channel, result, columns, sink, full_row).await
        }
        // `database` est déjà celle du canal (`USE` à l'ouverture).
        ExportSource::Query { sql, .. } => {
            ensure_returns_rows(conn, sql)
                .await
                .map_err(|e| cancelled_or(channel, e))?;
            stop_if_cancelled(channel)?;
            conn.query_drop("START TRANSACTION READ ONLY")
                .await
                .map_err(export_err)?;
            let outcome = read_query(driver, channel, conn, sql, sink).await;
            // Toujours refermée, même après une erreur ou une annulation (`KILL QUERY`
            // n'interrompt que l'instruction).
            let closed = conn.query_drop("ROLLBACK").await.map_err(export_err);
            match (outcome, closed) {
                (Ok(n), Ok(())) => Ok(n),
                (Err(e), _) | (Ok(_), Err(e)) => Err(e),
            }
        }
    }
}

/// Exécute `sql` et envoie son résultat ; la transaction est ouverte par l'appelant.
async fn read_query(
    driver: &MySqlDriver,
    channel: &MyChannel,
    conn: &mut Conn,
    sql: &str,
    sink: ExportSink,
) -> Result<u64> {
    let result = conn.query_iter(sql).await.map_err(export_err)?;
    let columns: Vec<Column> = result
        .columns()
        .map(|c| c.iter().map(result_column).collect())
        .unwrap_or_default();
    if columns.is_empty() {
        result.drop_result().await.map_err(export_err)?;
        return Err(nothing_to_export());
    }
    pump(driver, channel, result, columns, sink, full_row).await
}

/// Convertit une ligne comme `run`, mais une valeur binaire garde tous ses octets.
fn full_row(row: Row) -> Vec<Value> {
    let columns = row.columns();
    columns
        .iter()
        .zip(row.unwrap())
        .map(|(c, v)| value::convert(c, v, None))
        .collect()
}

/// Envoie `columns`, puis chaque ligne du jeu de résultats converti par `convert`. En cas
/// d'arrêt avant la fin (annulation, récepteur abandonné), interrompt l'instruction
/// (`KILL QUERY`) puis vide le résultat : la connexion reste utilisable par le canal.
async fn pump<P: Protocol + Unpin>(
    driver: &MySqlDriver,
    channel: &MyChannel,
    mut result: QueryResult<'_, '_, P>,
    columns: Vec<Column>,
    mut sink: ExportSink,
    mut convert: impl FnMut(Row) -> Vec<Value>,
) -> Result<u64> {
    // Vrai quand le serveur a fini d'envoyer (dernière ligne ou erreur).
    let mut finished = false;
    let outcome: Result<()> = async {
        sink.columns(columns).await?;
        let Some(mut rows) = result.stream::<Row>().await.map_err(export_err)? else {
            finished = true;
            return Ok(());
        };
        loop {
            stop_if_cancelled(channel)?;
            let next = tokio::select! {
                biased;
                next = rows.next() => next,
                () = sink.closed() => return Err(CoreError::Cancelled),
            };
            match next {
                None => {
                    finished = true;
                    return Ok(());
                }
                Some(Err(e)) => {
                    finished = true;
                    return Err(export_err(e));
                }
                Some(Ok(row)) => sink.push(convert(row)).await?,
            }
        }
    }
    .await;
    match outcome {
        Ok(()) => {
            result.drop_result().await.map_err(export_err)?;
            sink.finish().await
        }
        Err(e) => {
            if !finished {
                // Échec ignoré : vider le résultat suffit, au prix de lire la suite.
                let _ = driver.kill_running(channel).await;
            }
            // Erreur ignorée : 1317 attendu après le KILL, l'erreur d'origine prime.
            let _ = result.drop_result().await;
            Err(e)
        }
    }
}

/// Refuse avant de l'exécuter une instruction sans colonnes (INSERT…) ; une instruction
/// que le protocole préparé refuse est vérifiée après exécution.
async fn ensure_returns_rows(conn: &mut Conn, sql: &str) -> Result<()> {
    match conn.prep(sql).await {
        Ok(stmt) => {
            let has_columns = !stmt.columns().is_empty();
            conn.close(stmt).await.map_err(export_err)?;
            if has_columns {
                Ok(())
            } else {
                Err(nothing_to_export())
            }
        }
        Err(mysql_async::Error::Server(s)) if s.code == UNSUPPORTED_PS => Ok(()),
        Err(e) => Err(export_err(e)),
    }
}

fn nothing_to_export() -> CoreError {
    CoreError::Query("Cette instruction ne renvoie pas de lignes : rien à exporter.".into())
}

/// Comme [`query_err`], mais une instruction interrompue devient `CoreError::Cancelled` et
/// une écriture refusée par la transaction `READ ONLY` donne le message de l'export.
fn export_err(e: mysql_async::Error) -> CoreError {
    match e {
        mysql_async::Error::Server(s) if s.code == QUERY_INTERRUPTED => CoreError::Cancelled,
        mysql_async::Error::Server(s) if s.code == READ_ONLY_TRANSACTION => export_writes_refused(),
        e => query_err(e),
    }
}

/// Erreur avant la lecture : `Cancelled` si une annulation a été demandée entre-temps.
fn cancelled_or(channel: &MyChannel, e: CoreError) -> CoreError {
    if channel.cancel_requested.load(Ordering::SeqCst) {
        CoreError::Cancelled
    } else {
        e
    }
}

/// `Cancelled` si une annulation a été demandée pendant l'export : un `KILL QUERY`
/// arrivé avant le début de l'instruction serait perdu, ce drapeau ne l'est pas.
fn stop_if_cancelled(channel: &MyChannel) -> Result<()> {
    if channel.cancel_requested.load(Ordering::SeqCst) {
        Err(CoreError::Cancelled)
    } else {
        Ok(())
    }
}
