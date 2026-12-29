use defs::{
    DbError, DenseVector, Dimension, Filter, FilterMode, IndexedVector, Payload, Point, PointId,
    PointInput, SearchQueryInput, Similarity, SnapshottableDb,
};
use index::hnsw::{HnswConfig, HnswIndex};
use index::kd_tree::{KDTree, KDTreeConfig};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use tempfile::tempdir;
// use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use index::flat::index::FlatIndex;
use index::payload::{
    CandidateSet, FieldType, PayloadIndexRegistry, PayloadSnapshot, SerializablePayloadIndex,
};
use index::{IndexType, VectorIndex, distance};
use snapshot::Snapshot;
use storage::{
    IndexCatalogEntry, IndexState, StorageEngine, StorageType, VectorPage, create_storage_engine,
};

use uuid::Uuid;

pub mod constants;
pub mod error;
pub use constants::{POST_FILTER_OVERFETCH, POST_FILTER_OVERFETCH_MAX};
pub use error::{ApiError, Result};
// static NEXT_ID: AtomicU64 = AtomicU64::new(1);

// fn generate_point_id() -> u64 {
//     NEXT_ID.fetch_add(1, Ordering::Relaxed)
// }

fn generate_point_id() -> PointId {
    Uuid::new_v4()
}

pub struct VectorDb {
    storage: Arc<dyn StorageEngine>,
    index: Arc<RwLock<dyn VectorIndex>>, // Using a RwLock instead of Mutex to improve concurrency
    payload_indexes: RwLock<PayloadIndexRegistry>,
    dimension: usize,
}

impl VectorDb {
    fn _new(
        storage: Arc<dyn StorageEngine>,
        index: Arc<RwLock<dyn VectorIndex>>,
        payload_indexes: PayloadIndexRegistry,
        dimension: usize,
    ) -> Self {
        Self {
            storage,
            index,
            payload_indexes: RwLock::new(payload_indexes),
            dimension,
        }
    }

    //TODO: Make this an atomic operation
    pub fn insert(&self, vector: DenseVector, payload: Payload) -> Result<PointId> {
        if vector.len() != self.dimension {
            return Err(ApiError::DimensionMismatch {
                expected: self.dimension,
                got: vector.len(),
            });
        }
        // Generate a new point id
        let point_id = generate_point_id();
        let metadata = payload.metadata.clone();

        self.storage
            .insert_point(point_id, Some(vector.clone()), Some(payload))?;

        {
            let mut payload_indexes = self
                .payload_indexes
                .write()
                .map_err(|_| ApiError::LockError)?;
            payload_indexes.insert(point_id, &metadata);
        }
        // Get write lock on the index
        let mut index = self.index.write().map_err(|_| ApiError::LockError)?;
        index.insert(IndexedVector {
            vector,
            id: point_id,
        })?;

        Ok(point_id)
    }

    pub fn insert_batch(&self, points: Vec<PointInput>) -> Result<Vec<PointId>> {
        let mut ids = Vec::with_capacity(points.len());

        for point in points {
            let id = point.id.unwrap_or_else(Uuid::new_v4);
            let vector = point.vector;
            let payload = point.payload;

            if let Some(ref v) = vector
                && v.len() != self.dimension
            {
                return Err(ApiError::DimensionMismatch {
                    expected: self.dimension,
                    got: v.len(),
                });
            }

            let previous = if self.storage.contains_point(id)? {
                self.get(id)?
            } else {
                None
            };
            let old_metadata = previous
                .as_ref()
                .and_then(|p| p.payload.as_ref())
                .map(|p| p.metadata.clone());
            let had_vector = previous.as_ref().is_some_and(|p| p.vector.is_some());

            let metadata = payload.as_ref().map(|p| p.metadata.clone());
            self.storage.insert_point(id, vector.clone(), payload)?;

            {
                let mut payload_indexes = self
                    .payload_indexes
                    .write()
                    .map_err(|_| ApiError::LockError)?;
                if let Some(old) = &old_metadata {
                    payload_indexes.delete(id, old);
                }
                if let Some(new) = &metadata {
                    payload_indexes.insert(id, new);
                }
            }

            {
                let mut index = self.index.write().map_err(|_| ApiError::LockError)?;
                if had_vector {
                    index.delete(id)?;
                }
                if let Some(v) = vector {
                    let indexed = IndexedVector { id, vector: v };
                    index.insert(indexed)?;
                }
            }
            ids.push(id);
        }

        Ok(ids)
    }

    //TODO: Make this an atomic operation
    pub fn delete(&self, id: PointId) -> Result<bool> {
        // Remove from storage
        let payload = self.storage.get_payload(id)?;

        self.storage.delete_point(id)?;

        if let Some(payload) = payload {
            let mut payload_indexes = self
                .payload_indexes
                .write()
                .map_err(|_| ApiError::LockError)?;
            payload_indexes.delete(id, &payload.metadata);
        }
        // Remove from index
        let mut index = self.index.write().map_err(|_| ApiError::LockError)?;
        let point_found = index.delete(id)?;
        Ok(point_found)
    }

    pub fn get(&self, id: PointId) -> Result<Option<Point>> {
        // Search for the Point with given id in storage
        let payload = self.storage.get_payload(id)?;
        let vector = self.storage.get_vector(id)?;
        if payload.is_some() || vector.is_some() {
            Ok(Some(Point {
                id,
                payload,
                vector,
            }))
        } else {
            Ok(None)
        }
    }

    pub fn search(&self, query: SearchQueryInput) -> Result<Vec<(PointId, f32)>> {
        // Validate search limit
        if query.limit == 0 {
            return Err(ApiError::InvalidSearchLimit { limit: query.limit });
        }

        // Validate query dimension
        if query.vector.len() != self.dimension {
            return Err(ApiError::DimensionMismatch {
                expected: self.dimension,
                got: query.vector.len(),
            });
        }

        if matches!(query.filter_mode, FilterMode::NoFilter) || query.filter.is_none() {
            return self.search_plain(query);
        }

        // The user's mode is honoured as-is; nothing is silently downgraded.
        match query.filter_mode {
            FilterMode::NoFilter => self.search_plain(query),
            FilterMode::Post => self.search_post(query),
            FilterMode::Pre => self.search_pre(query),
            FilterMode::Inline => self.search_inline(query),
        }
    }

    pub fn search_batch(&self, queries: Vec<SearchQueryInput>) -> Result<Vec<Vec<(PointId, f32)>>> {
        let mut results = Vec::with_capacity(queries.len());

        for query in queries {
            results.push(self.search(query)?);
        }
        Ok(results)
    }

    fn search_plain(&self, query: SearchQueryInput) -> Result<Vec<(PointId, f32)>> {
        // Use vector index to find similar vectors
        let index = self.index.read().map_err(|_| ApiError::LockError)?;
        let vectors =
            index.search_with_ef(query.vector, query.similarity, query.limit, query.ef, None)?;

        Ok(vectors)
    }

    fn search_post(&self, query: SearchQueryInput) -> Result<Vec<(PointId, f32)>> {
        let Some(filter) = query.filter.clone() else {
            return self.search_plain(query);
        };

        let fetch = query
            .limit
            .saturating_mul(POST_FILTER_OVERFETCH)
            .min(POST_FILTER_OVERFETCH_MAX);

        let index = self.index.read().map_err(|_| ApiError::LockError)?;
        let candidates =
            index.search_with_ef(query.vector, query.similarity, fetch, query.ef, None)?;

        let mut out = Vec::with_capacity(query.limit);
        for (id, score) in candidates {
            let matched = self
                .storage
                .get_payload(id)?
                .map(|payload| payload.metadata)
                .unwrap_or_default();
            if filter.matches(&matched) {
                out.push((id, score));
                if out.len() == query.limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn search_pre(&self, query: SearchQueryInput) -> Result<Vec<(PointId, f32)>> {
        let Some(filter) = query.filter.clone() else {
            return self.search_plain(query);
        };

        let candidates = {
            let registry = self
                .payload_indexes
                .read()
                .map_err(|_| ApiError::LockError)?;

            if let Some(field) = registry.missing_index_field(&filter) {
                return Err(ApiError::MissingPayloadIndex { field });
            }
            registry.eval(&filter)
        };

        let candidates = match candidates {
            Some(CandidateSet::Include(ids)) => ids,
            Some(excluded) => {
                let universe = {
                    let index = self.index.read().map_err(|_| ApiError::LockError)?;
                    index.point_ids()
                };
                excluded.into_include(&universe)
            }

            None => return self.search_post(query),
        };

        self.score_candidates(&query, &candidates)
    }

    fn search_inline(&self, query: SearchQueryInput) -> Result<Vec<(PointId, f32)>> {
        let Some(filter) = query.filter.clone() else {
            return self.search_plain(query);
        };

        let mask = {
            let registry = self
                .payload_indexes
                .read()
                .map_err(|_| ApiError::LockError)?;

            if let Some(field) = registry.missing_index_field(&filter) {
                return Err(ApiError::MissingPayloadIndex { field });
            }

            registry.eval(&filter)
        };

        let Some(mask) = mask else {
            return self.search_post(query);
        };

        let index = self.index.read().map_err(|_| ApiError::LockError)?;
        let vectors = index.search_with_ef(
            query.vector,
            query.similarity,
            query.limit,
            query.ef,
            Some(&mask),
        )?;

        Ok(vectors)
    }

    fn score_candidates(
        &self,
        query: &SearchQueryInput,
        candidates: &BTreeSet<PointId>,
    ) -> Result<Vec<(PointId, f32)>> {
        let mut scored: Vec<(PointId, f32)> = Vec::with_capacity(candidates.len());

        for id in candidates {
            let Some(vector) = self.storage.get_vector(*id)? else {
                continue;
            };
            scored.push((*id, distance(&query.vector, &vector, query.similarity)));
        }

        scored.sort_by(|a, b| a.1.total_cmp(&b.1));
        scored.truncate(query.limit);
        Ok(scored)
    }

    pub fn list(&self, offset: PointId, limit: usize) -> Result<Option<VectorPage>> {
        let page = self.storage.list_vectors(offset, limit)?;
        Ok(page)
    }

    // populates the current index with vectors from the storage
    pub fn build_index(&self) -> Result<usize> {
        // start from the minimal UUID and fetch in bounded batches and insert
        let mut offset = Uuid::nil();
        let page_size: usize = 1000;
        let mut inserted: usize = 0;

        let mut index = self.index.write().map_err(|_| ApiError::LockError)?;

        while let Some((batch, next_offset)) = self.storage.list_vectors(offset, page_size)? {
            if batch.is_empty() || next_offset == offset {
                break;
            }

            for (id, vector) in batch {
                index.insert(IndexedVector { id, vector })?;
                inserted += 1;
            }

            offset = next_offset;
        }

        Ok(inserted)
    }

    // create index for payload
    pub fn create_index(&self, field: &str, schema: FieldType) -> Result<()> {
        if self
            .payload_indexes
            .read()
            .map_err(|_| ApiError::LockError)?
            .has_index(field)
        {
            return Err(ApiError::IndexCreation {
                field: field.to_string(),
                message: "index already exists".to_string(),
            });
        }

        let mut catalog = self.storage.load_index_catalog()?;
        catalog.push(IndexCatalogEntry {
            field: field.to_string(),
            schema: schema.as_str().to_string(),
            state: IndexState::Building,
        });

        self.storage.save_index_catalog(&catalog)?;

        self.payload_indexes
            .write()
            .map_err(|_| ApiError::LockError)?
            .create_index(field, schema)
            .map_err(|e| ApiError::IndexCreation {
                field: field.to_string(),
                message: e.to_string(),
            })?;

        self.backfill_all_indexes()?;

        let mut catalog = self.storage.load_index_catalog()?;
        if let Some(entry) = catalog.iter_mut().find(|entry| entry.field == field) {
            entry.state = IndexState::Ready;
        }
        self.storage.save_index_catalog(&catalog)?;

        Ok(())
    }

    fn backfill_all_indexes(&self) -> Result<()> {
        const PAGE_SIZE: usize = 1000;

        let mut offset = Uuid::nil();
        while let Some((points, next_offset)) = self.storage.list_points(offset, PAGE_SIZE)? {
            if points.is_empty() || next_offset == offset {
                break;
            }
            {
                let mut payload_indexes = self
                    .payload_indexes
                    .write()
                    .map_err(|_| ApiError::LockError)?;
                for point in points {
                    if let Some(payload) = point.payload {
                        payload_indexes.insert(point.id, &payload.metadata);
                    }
                }
            }

            offset = next_offset;
        }
        Ok(())
    }

    // remove payload index
    pub fn drop_index(&self, field: &str) -> Result<()> {
        let mut catalog = self.storage.load_index_catalog()?;
        catalog.retain(|entry| entry.field != field);
        self.storage.save_index_catalog(&catalog)?;

        self.payload_indexes
            .write()
            .map_err(|_| ApiError::LockError)?
            .drop_index(field)
            .map_err(|e| ApiError::IndexDrop {
                field: field.to_string(),
                message: e.to_string(),
            })?;

        Ok(())
    }

    fn replay_index_catalog(&self) -> Result<()> {
        let catalog = self.storage.load_index_catalog()?;
        if catalog.is_empty() {
            return Ok(());
        }

        for entry in &catalog {
            let Some(schema) = FieldType::parse(&entry.schema) else {
                continue;
            };

            self.payload_indexes
                .write()
                .map_err(|_| ApiError::LockError)?
                .create_index(&entry.field, schema)
                .map_err(|e| ApiError::IndexCreation {
                    field: entry.field.clone(),
                    message: e.to_string(),
                })?;
        }

        self.backfill_all_indexes()?;

        let mut catalog = self.storage.load_index_catalog()?;
        let mut changed = false;
        for entry in catalog.iter_mut() {
            if entry.state != IndexState::Ready {
                entry.state = IndexState::Ready;
                changed = true;
            }
        }
        if changed {
            self.storage.save_index_catalog(&catalog)?;
        }

        Ok(())
    }

    pub fn list_indexes(&self) -> Result<Vec<String>> {
        Ok(self
            .payload_indexes
            .read()
            .map_err(|_| ApiError::LockError)?
            .fields()
            .into_iter()
            .map(String::from)
            .collect())
    }

    pub fn index_schema(&self, field: &str) -> Result<Option<FieldType>> {
        Ok(self
            .payload_indexes
            .read()
            .map_err(|_| ApiError::LockError)?
            .get(field)
            .map(|index| index.schema()))
    }

    pub fn index_len(&self, field: &str) -> Result<Option<usize>> {
        Ok(self
            .payload_indexes
            .read()
            .map_err(|_| ApiError::LockError)?
            .get(field)
            .map(|index| index.total_nodes()))
    }

    // not used currently, was used before not now
    pub fn filter_candidates(&self, filter: &Filter) -> Result<Option<BTreeSet<PointId>>> {
        use index::payload::CandidateSet;

        let registry = self
            .payload_indexes
            .read()
            .map_err(|_| ApiError::LockError)?;

        match registry.eval(filter) {
            Some(CandidateSet::Include(ids)) => Ok(Some(ids)),
            Some(CandidateSet::Exclude(_)) => Ok(None),

            None => Ok(None),
        }
    }
}

impl SnapshottableDb for VectorDb {
    fn create_snapshot(&self, dir_path: &Path) -> Result<PathBuf, DbError> {
        if !dir_path.is_dir() {
            return Err(DbError::SnapshotError(format!(
                "Invalid path: {}",
                dir_path.display()
            )));
        }

        let index_snapshot = self
            .index
            .read()
            .map_err(|_| DbError::LockError)?
            .snapshot()?;

        let payload_snapshot: PayloadSnapshot = self
            .payload_indexes
            .read()
            .map_err(|_| DbError::LockError)?
            .serialize_payload()?;

        let tempdir = tempdir().unwrap();
        let storage_checkpoint = self.storage.checkpoint_at(tempdir.path()).map_err(|e| {
            DbError::StorageCheckpointError(format!("Could not create storage checkpoint: {e}"))
        })?;

        let snapshot = Snapshot::new(
            index_snapshot,
            payload_snapshot,
            storage_checkpoint,
            self.dimension,
        )?;
        let snapshot_path = snapshot.save(dir_path)?;

        Ok(snapshot_path)
    }
}

#[derive(Debug)]
pub struct DbConfig {
    pub storage_type: StorageType,
    pub index_type: IndexType,
    pub data_path: PathBuf,
    pub dimension: Dimension,
    pub similarity: Similarity,
    pub hnsw_config: HnswConfig,
    pub kd_tree_config: KDTreeConfig,
}

#[derive(Debug)]
pub struct DbRestoreConfig {
    pub data_path: PathBuf,
    pub snapshot_path: PathBuf,
}

impl DbRestoreConfig {
    pub fn new(data_path: PathBuf, snapshot_path: PathBuf) -> Self {
        Self {
            data_path,
            snapshot_path,
        }
    }
}

pub fn restore_from_snapshot(config: &DbRestoreConfig) -> Result<VectorDb, DbError> {
    // restore the index from the snapshot
    let (storage_engine, index, payload_indexes, dimension) =
        Snapshot::load(&config.snapshot_path, &config.data_path)?;
    Ok(VectorDb::_new(
        storage_engine,
        index,
        payload_indexes,
        dimension,
    ))
}

pub fn init_api(config: DbConfig) -> Result<VectorDb> {
    // Initialize the storage engine
    let storage = create_storage_engine(config.storage_type, config.data_path)?;

    // Initialize the vector index
    let index: Arc<RwLock<dyn VectorIndex>> = match config.index_type {
        IndexType::Flat => Arc::new(RwLock::new(FlatIndex::new())),
        IndexType::KDTree => Arc::new(RwLock::new(KDTree::build_empty_with_config(
            config.dimension,
            config.kd_tree_config,
        ))),
        IndexType::HNSW => Arc::new(RwLock::new(HnswIndex::with_config(
            config.similarity,
            config.dimension,
            config.hnsw_config,
        ))),
    };

    let payload_indexes = PayloadIndexRegistry::new();

    // Init the db
    let db = VectorDb::_new(storage, index, payload_indexes, config.dimension);

    // populate the current index with vectors from the storage
    db.build_index()?;

    // rebuild payload indexes from the persisted catalog
    db.replay_index_catalog()?;

    Ok(db)
}

#[cfg(test)]
mod tests;
