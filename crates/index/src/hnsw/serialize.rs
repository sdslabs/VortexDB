use std::collections::HashMap;

use defs::{DbError, Dimension, PointId, Similarity};
use serde::{Deserialize, Serialize};
use storage::StorageEngine;

use crate::{
    IndexSnapshot, IndexType, SerializableIndex,
    hnsw::{
        HNSW_MAGIC_BYTES, HnswIndex,
        types::{LevelGenerator, Node, PointIndexation},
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
            for list in &node.neighbors {
                let mut ids = Vec::new();
                for &m in list {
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
        for id in &self.index.ids {
            let vec = storage
                .get_vector(*id)
                .map_err(|e| {
                    DbError::SerializationError(format!("Could not get vector from storage: {e}"))
                })?
                .ok_or_else(|| {
                    DbError::SerializationError(format!("Failed to locate vector for id: {id}"))
                })?;
            self.vectors.extend_from_slice(&vec);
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
            level_generator: LevelGenerator {
                level_scale: index_pack.level_scale,
            },
        };

        for saved in &index_pack.nodes {
            let n = hnsw_index_restored.ids.len() as u32;
            hnsw_index_restored.ids.push(saved.id);
            hnsw_index_restored.id_of.insert(saved.id, n);
        }

        for saved in index_pack.nodes {
            let mut neighbors = Vec::new();
            for list in saved.neighbors {
                let mut dense = Vec::new();
                for id in list {
                    let Some(&m) = hnsw_index_restored.id_of.get(&id) else {
                        return Err(DbError::SerializationError(format!(
                            "Unknown neighbor id: {id}"
                        )));
                    };
                    dense.push(m);
                }
                neighbors.push(dense);
            }
            hnsw_index_restored.nodes.push(Node {
                level: saved.level,
                neighbors,
                deleted: saved.deleted,
            });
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
        };

        Ok(hnsw)
    }
}
