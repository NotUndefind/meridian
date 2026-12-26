//! Lecture en flux d'une source d'export sur le client d'un canal.
//!
//! Table : `query_raw` (protocole étendu, paramètres des filtres), chaque colonne projetée
//! en texte et un `bytea` en hexadécimal entier. Requête : `prepare` donne les colonnes, puis
//! `simple_query_raw` la lit au format texte, comme `run` : `query_raw` renverrait le format
//! binaire de chaque type, que la conversion de `run` ne lit pas. Les deux flux sont lus ligne
//! à ligne, au rythme de l'écriture du fichier (pas de curseur `DECLARE`). Une requête est lue
//! dans une transaction `READ ONLY`, refermée par `ROLLBACK` : l'export la relance, et un
//! `DELETE … RETURNING` ne doit pas modifier la base une seconde fois.

use std::pin::Pin;
use std::sync::atomic::Ordering;

use futures_util::{pin_mut, Stream, StreamExt};
use tokio::sync::mpsc::Sender;
use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, SimpleQueryMessage};

use super::{
    as_sql, projected_row, projections, result_column, result_row, run_err, table_columns,
    text_params, PgChannel, PostgresDriver,
};
use crate::driver::export_writes_refused;
use crate::driver::sink::ExportSink;
use crate::error::{CoreError, Result};
use crate::model::{ExportBatch, ExportSource, Value};
use crate::sql::{select_all_projected, Postgres, Projection};

/// Envoie `Columns` puis les lignes de `src` par lots. Le verrou du client du canal
/// est tenu par l'appelant pendant tout l'export.
pub(super) async fn stream(
    driver: &PostgresDriver,
    channel: &PgChannel,
    client: &Client,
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
            let (columns, types) = table_columns(client, table)
                .await
                .map_err(|e| cancelled_or(channel, e))?;
            let projected = projections(&columns, &types, Projection::BytesFull);
            let built = select_all_projected(&Postgres, table, sort, filters, &projected);
            sink.columns(columns).await?;
            stop_if_cancelled(channel)?;
            let params = text_params(&built);
            let rows = client
                .query_raw(&built.sql, as_sql(&params))
                .await
                .map_err(run_err)?;
            pin_mut!(rows);
            pump(driver, channel, rows, sink, |row| {
                projected_row(&row, &types).map(Some)
            })
            .await
        }
        // `database` est déjà celle du canal.
        ExportSource::Query { sql, .. } => {
            let stmt = client
                .prepare(sql)
                .await
                .map_err(|e| cancelled_or(channel, run_err(e)))?;
            if stmt.columns().is_empty() {
                return Err(CoreError::Query(
                    "Cette instruction ne renvoie pas de lignes : rien à exporter.".into(),
                ));
            }
            let types: Vec<_> = stmt.columns().iter().map(|c| c.type_().clone()).collect();
            let columns = stmt
                .columns()
                .iter()
                .map(|c| result_column(c.name(), c.type_()))
                .collect();
            sink.columns(columns).await?;
            stop_if_cancelled(channel)?;
            client
                .batch_execute("BEGIN READ ONLY")
                .await
                .map_err(run_err)?;
            let outcome = async {
                let messages = client.simple_query_raw(sql).await.map_err(export_err)?;
                pin_mut!(messages);
                pump(driver, channel, messages, sink, |msg| match msg {
                    SimpleQueryMessage::Row(row) => result_row(&row, &types, None).map(Some),
                    _ => Ok(None),
                })
                .await
            }
            .await;
            // Toujours refermée, même après une erreur ou une annulation.
            let closed = client.batch_execute("ROLLBACK").await.map_err(run_err);
            match (outcome, closed) {
                (Ok(n), Ok(())) => Ok(n),
                (Err(e), _) | (Ok(_), Err(e)) => Err(e),
            }
        }
    }
}

/// Lit `items` jusqu'au bout et envoie chaque ligne que `convert` en tire. En cas
/// d'arrêt avant la fin (annulation, récepteur abandonné, valeur illisible), demande au
/// serveur d'interrompre l'instruction et vide le flux : le client reste utilisable.
async fn pump<S, T, F>(
    driver: &PostgresDriver,
    channel: &PgChannel,
    mut items: Pin<&mut S>,
    mut sink: ExportSink,
    mut convert: F,
) -> Result<u64>
where
    S: Stream<Item = std::result::Result<T, tokio_postgres::Error>>,
    F: FnMut(T) -> Result<Option<Vec<Value>>>,
{
    // Vrai quand le serveur a fini d'envoyer (dernière ligne ou erreur).
    let mut finished = false;
    let outcome: Result<()> = async {
        loop {
            stop_if_cancelled(channel)?;
            let next = tokio::select! {
                biased;
                next = items.next() => next,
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
                Some(Ok(item)) => {
                    if let Some(row) = convert(item)? {
                        sink.push(row).await?;
                    }
                }
            }
        }
    }
    .await;
    match outcome {
        Ok(()) => sink.finish().await,
        Err(e) => {
            if !finished {
                // Échec ignoré : vider le flux suffit, au prix de lire la suite.
                let _ = driver.cancel_running(channel).await;
                while items.next().await.is_some() {}
            }
            Err(e)
        }
    }
}

/// Comme `run_err`, mais une écriture refusée par la transaction `READ ONLY` donne le
/// message de l'export.
fn export_err(e: tokio_postgres::Error) -> CoreError {
    if e.code() == Some(&SqlState::READ_ONLY_SQL_TRANSACTION) {
        export_writes_refused()
    } else {
        run_err(e)
    }
}

/// Erreur avant la lecture : `Cancelled` si une annulation a été demandée entre-temps.
fn cancelled_or(channel: &PgChannel, e: CoreError) -> CoreError {
    if channel.cancelled.load(Ordering::SeqCst) {
        CoreError::Cancelled
    } else {
        e
    }
}

/// `Cancelled` si une annulation a été demandée pendant l'export.
fn stop_if_cancelled(channel: &PgChannel) -> Result<()> {
    if channel.cancelled.load(Ordering::SeqCst) {
        Err(CoreError::Cancelled)
    } else {
        Ok(())
    }
}
