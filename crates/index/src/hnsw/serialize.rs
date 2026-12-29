use std::collections::HashMap;

use defs::{DbError, Dimension, PointId, Similarity};
use serde::{Deserialize, Serialize};
use storage::StorageEngine;

use crate::{
    IndexSnapshot, IndexType, SerializableIndex,
    hnsw::{
        HNSW_MAGIC_BYTES, HnswIndex,
        types::{LevelGenerator, Node, PointIndexation, VisitedPool},
    },
};

#[derive(Serialize, Deserialize)]
pub struct HnswMetadataPack {
    pub ef_construction: usize,
    pub data_dimension: Dimension,
    pub ef: usize,
    pub similarity: Similarity,
}

// same fields as the old Node, so old snapshots still load
#[derive(Serialize, Deserialize)]
pub struct SavedNode {
    pub id: PointId,
    pub level: u8,
    pub neighbors: Vec<Vec<PointId>>,
    pub deleted: bool,
}

#[derive(Serialize, Deserialize)]
pub struct HnswIndexPack {
    pub max_connections: usize,
    pub max_connections_0: usize,
    pub max_layer: usize,
    pub points_by_layer: Vec<Vec<PointId>>,
    pub nodes: Vec<SavedNode>,
    pub entry_point: Option<PointId>,
    pub level_scale: f64,
}

impl SerializableIndex for HnswIndex {
    fn serialize_topology(&self) -> Result<Vec<u8>, DbError> {
        let mut buffer = Vec::new();

        let mut nodes: Vec<SavedNode> = Vec::with_capacity(self.index.nodes.len());
        let mut points_by_layer: Vec<Vec<PointId>> = vec![Vec::new(); self.index.max_layer];
        for (n, node) in self.index.nodes.iter().enumerate() {
            for layer_ids in points_by_layer.iter_mut().take(node.level as usize + 1) {
                layer_ids.push(self.index.ids[n]);
            }

            let mut neighbors = Vec::new();
            for level in 0..=node.level as usize {
                let mut ids = Vec::new();
                for &m in self.index.links(n as u32, level) {
                    ids.push(self.index.ids[m as usize]);
                }
                neighbors.push(ids);
            }
            nodes.push(SavedNode {
                id: self.index.ids[n],
                level: node.level,
                neighbors,
                deleted: node.deleted,
            });
        }

        let index_pack = HnswIndexPack {
            max_connections: self.index.max_connections,
            max_connections_0: self.index.max_connections_0,
            max_layer: self.index.max_layer,
            points_by_layer,
            nodes,
            entry_point: self.index.entry_point.map(|n| self.index.ids[n as usize]),
            level_scale: self.index.level_generator.level_scale,
        };

        let index_bytes = bincode::serialize(&index_pack)
            .map_err(|e| DbError::SerializationError(e.to_string()))?;
        buffer.extend(index_bytes);

        Ok(buffer)
    }

    fn serialize_metadata(&self) -> Result<Vec<u8>, DbError> {
        let mut buffer = Vec::new();
        let index_pack = HnswMetadataPack {
            ef_construction: self.ef_construction,
            data_dimension: self.data_dimension,
            ef: self.ef,
            similarity: self.similarity,
        };

        let metadata_bytes = bincode::serialize(&index_pack)
            .map_err(|e| DbError::SerializationError(e.to_string()))?;
        buffer.extend(metadata_bytes);
        Ok(buffer)
    }

    fn snapshot(&self) -> Result<IndexSnapshot, DbError> {
        let topology_bytes = self.serialize_topology()?;
        let metadata_bytes = self.serialize_metadata()?;
        Ok(IndexSnapshot {
            index_type: crate::IndexType::HNSW,
            magic: HNSW_MAGIC_BYTES,
            topology_b: topology_bytes,
            metadata_b: metadata_bytes,
        })
    }

    fn populate_vectors(&mut self, storage: &dyn StorageEngine) -> Result<(), DbError> {
        // assumes index topology is restored
        for n in 0..self.index.ids.len() {
            let id = self.index.ids[n];
            // storage no longer has deleted points, and their vectors are never read
            if self.index.nodes[n].deleted {
                self.vectors
                    .resize(self.vectors.len() + self.data_dimension, 0.0);
                continue;
            }
            let mut vec = storage
                .get_vector(id)
                .map_err(|e| {
                    DbError::SerializationError(format!("Could not get vector from storage: {e}"))
                })?
                .ok_or_else(|| {
                    DbError::SerializationError(format!("Failed to locate vector for id: {id}"))
                })?;
            if vec.len() != self.data_dimension {
                return Err(DbError::SerializationError(format!(
                    "Vector for id {id} has length {}, expected {}",
                    vec.len(),
                    self.data_dimension
                )));
            }
            self.push_vector(&mut vec);
        }
        Ok(())
    }
}

impl HnswIndex {
    pub fn deserialize(
        IndexSnapshot {
            index_type,
            magic,
            topology_b,
            metadata_b,
        }: &IndexSnapshot,
    ) -> Result<HnswIndex, DbError> {
        if index_type != &IndexType::HNSW {
            return Err(DbError::SerializationError(
                "Invalid index type".to_string(),
            ));
        }

        if magic != &HNSW_MAGIC_BYTES {
            return Err(DbError::SerializationError(
                "Invalid magic bytes".to_string(),
            ));
        }

        let metadata: HnswMetadataPack = bincode::deserialize(metadata_b).map_err(|e| {
            DbError::SerializationError(format!("Failed to deserialize HNSW Metadata: {}", e))
        })?;

        let index_pack: HnswIndexPack = bincode::deserialize(topology_b).map_err(|e| {
            DbError::SerializationError(format!("Failed to deserialize HNSW Index: {}", e))
        })?;

        let mut hnsw_index_restored = PointIndexation {
            max_connections: index_pack.max_connections,
            max_connections_0: index_pack.max_connections_0,
            max_layer: index_pack.max_layer,
            entry_point: None,
            ids: Vec::new(),
            id_of: HashMap::new(),
            nodes: Vec::new(),
            links0: Vec::new(),
            counts0: Vec::new(),
            level_generator: LevelGenerator {
                level_scale: index_pack.level_scale,
            },
        };

        for saved in &index_pack.nodes {
            let n = hnsw_index_restored.ids.len() as u32;
            hnsw_index_restored.ids.push(saved.id);
            hnsw_index_restored.id_of.insert(saved.id, n);
        }

        for (n, saved) in index_pack.nodes.into_iter().enumerate() {
            hnsw_index_restored.push_node(Node {
                level: saved.level,
                neighbors: Vec::new(),
                deleted: saved.deleted,
            });
            for (level, list) in saved.neighbors.into_iter().enumerate() {
                let mut dense = Vec::new();
                for id in list {
                    let Some(&m) = hnsw_index_restored.id_of.get(&id) else {
                        return Err(DbError::SerializationError(format!(
                            "Unknown neighbor id: {id}"
                        )));
                    };
                    dense.push(m);
                }
                hnsw_index_restored.set_links(n as u32, level, dense);
            }
        }

        if let Some(id) = index_pack.entry_point {
            let Some(&n) = hnsw_index_restored.id_of.get(&id) else {
                return Err(DbError::SerializationError(format!(
                    "Unknown entry point id: {id}"
                )));
            };
            hnsw_index_restored.entry_point = Some(n);
        }

        let hnsw = HnswIndex {
            ef_construction: metadata.ef_construction,
            data_dimension: metadata.data_dimension,
            ef: metadata.ef,
            vectors: Vec::new(),
            similarity: metadata.similarity,
            index: hnsw_index_restored,
            visited: VisitedPool::default(),
        };

        Ok(hnsw)
    }
}
