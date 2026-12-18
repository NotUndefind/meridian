pub mod connect;
pub mod mysql;
pub mod postgres;
pub mod sqlite;

/// Suffixe ajouté aux erreurs TLS quand le certificat est vérifié.
pub const SELF_SIGNED_HINT: &str =
    "Si le serveur utilise un certificat auto-signé, choisis « SSL sans vérification ».";

pub use connect::{connect, Connected, Credentials};

use async_trait::async_trait;

use crate::error::Result;
use crate::model::{Page, PageQuery, RowCount, SchemaObjects, TableRef};
use crate::sql::Dialect;

/// Accès à un moteur de base de données, indépendant du moteur.
#[async_trait]
pub trait Driver: Send + Sync {
    fn dialect(&self) -> &dyn Dialect;
    async fn databases(&self) -> Result<Vec<String>>;
    async fn objects(&self, database: &str) -> Result<Vec<SchemaObjects>>;
    async fn page(&self, q: &PageQuery) -> Result<Page>;
    async fn count(&self, t: &TableRef) -> Result<RowCount>;
}
