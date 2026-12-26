//! Envoi d'un export en lots bornés, partagé par les drivers asynchrones.

use tokio::sync::mpsc::Sender;

use super::EXPORT_BATCH_ROWS;
use crate::error::{CoreError, Result};
use crate::model::{Column, ExportBatch, Value};

/// Regroupe les lignes en lots de `EXPORT_BATCH_ROWS` : jamais plus d'un lot en mémoire
/// côté lecture, `send` attend que l'écriture du fichier suive.
pub(crate) struct ExportSink {
    tx: Sender<ExportBatch>,
    batch: Vec<Vec<Value>>,
    total: u64,
}

impl ExportSink {
    pub(crate) fn new(tx: Sender<ExportBatch>) -> ExportSink {
        ExportSink {
            tx,
            batch: Vec::with_capacity(EXPORT_BATCH_ROWS),
            total: 0,
        }
    }

    pub(crate) async fn columns(&self, columns: Vec<Column>) -> Result<()> {
        send(&self.tx, ExportBatch::Columns(columns)).await
    }

    /// Ajoute une ligne ; envoie le lot quand il est plein. Récepteur déjà abandonné →
    /// `Cancelled` tout de suite, sans attendre de remplir le lot.
    pub(crate) async fn push(&mut self, row: Vec<Value>) -> Result<()> {
        if self.tx.is_closed() {
            return Err(CoreError::Cancelled);
        }
        self.batch.push(row);
        if self.batch.len() == EXPORT_BATCH_ROWS {
            self.flush().await?;
        }
        Ok(())
    }

    /// Se termine quand le récepteur est abandonné : à attendre en même temps qu'une
    /// ligne du serveur, pour arrêter l'export sans attendre la ligne suivante.
    pub(crate) async fn closed(&self) {
        self.tx.closed().await;
    }

    /// Envoie le dernier lot ; renvoie le nombre de lignes envoyées.
    pub(crate) async fn finish(mut self) -> Result<u64> {
        if !self.batch.is_empty() {
            self.flush().await?;
        }
        Ok(self.total)
    }

    async fn flush(&mut self) -> Result<()> {
        let rows = std::mem::replace(&mut self.batch, Vec::with_capacity(EXPORT_BATCH_ROWS));
        let n = rows.len() as u64;
        send(&self.tx, ExportBatch::Rows(rows)).await?;
        self.total += n;
        Ok(())
    }
}

/// Récepteur abandonné (export annulé ou écriture en échec) → `Cancelled`.
async fn send(tx: &Sender<ExportBatch>, batch: ExportBatch) -> Result<()> {
    tx.send(batch).await.map_err(|_| CoreError::Cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rows_go_out_in_full_batches_then_the_rest() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let reading = tokio::spawn(async move {
            let mut sizes = vec![];
            while let Some(b) = rx.recv().await {
                match b {
                    ExportBatch::Columns(c) => sizes.push(c.len()),
                    ExportBatch::Rows(r) => sizes.push(r.len()),
                }
            }
            sizes
        });
        let mut sink = ExportSink::new(tx);
        sink.columns(vec![]).await.unwrap();
        for i in 0..(EXPORT_BATCH_ROWS * 2 + 3) {
            sink.push(vec![Value::Int(i as i64)]).await.unwrap();
        }
        assert_eq!(
            sink.finish().await.unwrap(),
            (EXPORT_BATCH_ROWS * 2 + 3) as u64
        );
        assert_eq!(
            reading.await.unwrap(),
            [0, EXPORT_BATCH_ROWS, EXPORT_BATCH_ROWS, 3]
        );
    }

    #[tokio::test]
    async fn dropped_receiver_is_cancelled() {
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        drop(rx);
        let sink = ExportSink::new(tx);
        assert!(matches!(
            sink.columns(vec![]).await,
            Err(CoreError::Cancelled)
        ));
        let mut sink = ExportSink::new(sink.tx);
        assert!(matches!(
            sink.push(vec![Value::Null]).await,
            Err(CoreError::Cancelled)
        ));
    }
}
