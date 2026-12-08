use crate::rocks_db::RocksDbStorage;
use defs::{DenseVector, Payload, Point, PointId};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub mod checkpoint;

pub type VectorPage = (Vec<(PointId, DenseVector)>, PointId);
pub type PointPage = (Vec<Point>, PointId);

pub mod error;
pub mod in_memory;
pub mod rocks_db;
pub mod serialization;

pub use error::{Result, StorageError};

pub trait StorageEngine: Send + Sync {
    fn insert_point(
        &self,
        id: PointId,
        vector: Option<DenseVector>,
        payload: Option<Payload>,
    ) -> Result<()>;
    fn get_vector(&self, id: PointId) -> Result<Option<DenseVector>>;
    fn get_payload(&self, id: PointId) -> Result<Option<Payload>>;
    fn delete_point(&self, id: PointId) -> Result<()>;
    fn contains_point(&self, id: PointId) -> Result<bool>;
    fn list_vectors(&self, offset: PointId, limit: usize) -> Result<Option<VectorPage>>;
    fn list_points(&self, offset: PointId, limit: usize) -> Result<Option<PointPage>>;

    fn checkpoint_at(&self, path: &Path) -> Result<checkpoint::StorageCheckpoint>;
    fn restore_checkpoint(&mut self, checkpoint: &checkpoint::StorageCheckpoint) -> Result<()>;
    fn load_index_catalog(&self) -> Result<Vec<IndexCatalogEntry>>;
    fn save_index_catalog(&self, entries: &[IndexCatalogEntry]) -> Result<()>;
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum StorageType {
    InMemory,
    RocksDb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexState {
    Building,
    Ready,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexCatalogEntry {
    pub field: String,
    pub schema: String,
    pub state: IndexState,
}

pub fn create_storage_engine(
    storage_type: StorageType,
    path: impl Into<PathBuf>,
) -> Result<Arc<dyn StorageEngine>> {
    match storage_type {
        StorageType::InMemory => Ok(Arc::new(in_memory::MemoryStorage::new())),
        StorageType::RocksDb => match RocksDbStorage::new(path) {
            Ok(rocks_db) => Ok(Arc::new(rocks_db)),
            Err(e) => Err(e),
        },
    }
}
