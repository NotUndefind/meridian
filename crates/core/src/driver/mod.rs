pub mod connect;
pub mod mysql;
pub mod postgres;
mod sink;
pub mod sqlite;

/// Suffixe ajouté aux erreurs TLS quand le certificat est vérifié.
pub const SELF_SIGNED_HINT: &str =
    "Si le serveur utilise un certificat auto-signé, choisis « SSL sans vérification ».";

pub use connect::{connect, Connected, Credentials};

use async_trait::async_trait;

use crate::error::{CoreError, Result};
use crate::model::{
    Change, ExportBatch, ExportSource, Filter, Page, PageQuery, QueryChannel, QueryResult,
    RowCount, SchemaObjects, TableRef, TableStructure,
};

/// Export d'une requête qui modifierait la base. L'export relance l'instruction : un
/// `DELETE … RETURNING` effacerait une seconde fois.
pub(crate) fn export_writes_refused() -> CoreError {
    CoreError::Query(
        "L'export relance l'instruction : seules les lectures sont acceptées (SELECT, WITH…)."
            .into(),
    )
}

/// Export d'une instruction sans colonnes (`CREATE`, `INSERT` sans `RETURNING`…).
pub(crate) fn nothing_to_export() -> CoreError {
    CoreError::Query("Cette instruction ne renvoie pas de lignes : rien à exporter.".into())
}

/// Octets montrés dans l'aperçu d'une valeur binaire.
pub(crate) const PREVIEW_BYTES: usize = 32;

/// Lignes au plus par message `ExportBatch::Rows`.
pub const EXPORT_BATCH_ROWS: usize = 500;
/// Lots au plus en attente entre `Driver::export` et l'écriture du fichier.
pub const EXPORT_CHANNEL_CAPACITY: usize = 8;

/// Accès à un moteur de base de données, indépendant du moteur.
#[async_trait]
pub trait Driver: Send + Sync {
    async fn databases(&self) -> Result<Vec<String>>;
    async fn objects(&self, database: &str) -> Result<Vec<SchemaObjects>>;
    async fn page(&self, q: &PageQuery) -> Result<Page>;
    async fn count(&self, t: &TableRef, filters: &[Filter]) -> Result<RowCount>;
    /// Colonnes de la clé primaire, dans l'ordre ; vide pour une vue ou une table sans clé.
    async fn primary_key(&self, t: &TableRef) -> Result<Vec<String>>;
    /// Structure d'une table ou d'une vue (vue : `indexes`, `foreign_keys`, `constraints` vides).
    async fn structure(&self, t: &TableRef) -> Result<TableStructure>;
    /// DDL (`CREATE …`) d'une fonction ou procédure. `f.name` = nom, `detail` = `DbObject.detail`.
    async fn function_ddl(&self, f: &TableRef, detail: Option<&str>) -> Result<String>;
    /// Applique `changes` dans l'ordre, en une transaction. Update/Delete doivent
    /// toucher exactement 1 ligne, sinon rollback et `CoreError::Query`.
    async fn apply(&self, t: &TableRef, changes: &[Change]) -> Result<()>;
    /// Exécute une seule instruction sur la connexion du canal (ouverte au premier appel).
    async fn run(&self, ch: &QueryChannel, sql: &str, max_rows: u32) -> Result<QueryResult>;
    /// Interrompt l'instruction en cours du canal ; sans effet s'il n'y en a pas.
    /// N'attend jamais la fin de `run`.
    async fn cancel(&self, channel_id: &str) -> Result<()>;
    /// Ferme la connexion du canal ; sans effet si elle n'existe pas.
    async fn close_channel(&self, channel_id: &str);
    /// Ferme tous les canaux (fermeture de session) : chaque instruction en cours
    /// est interrompue, comme avec `close_channel`.
    async fn close_all_channels(&self);
    /// Lit la source en flux sur le canal `ch` (ouvert au besoin) et envoie d'abord `Columns`, puis des
    /// `Rows` d'au plus `EXPORT_BATCH_ROWS` lignes. `Bytes` porte l'hex **complet** dans `preview_hex`.
    /// Si `tx` est fermé → `Err(CoreError::Cancelled)`. Renvoie le nombre de lignes envoyées.
    async fn export(
        &self,
        ch: &QueryChannel,
        src: &ExportSource,
        tx: tokio::sync::mpsc::Sender<ExportBatch>,
    ) -> Result<u64>;
}

/// Message commun quand une ligne visée n'est pas trouvée.
pub fn row_gone_error(index: usize) -> CoreError {
    CoreError::Query(format!(
        "La ligne n° {} du lot n'existe plus ou a changé : rien n'a été enregistré.",
        index + 1
    ))
}
