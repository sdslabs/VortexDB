use crate::payload::{PAYLOAD_FORMAT_VER, PAYLOAD_MAGIC_BYTES};

use super::index::{PayloadIndex, PayloadIndexRegistry};
use super::types::{FieldType, IndexKey};
use defs::{DbError, Magic, PointId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
struct StoredPayloadIndex {
    field: String,
    schema: FieldType,
    entries: Vec<(IndexKey, Vec<PointId>)>,
    all: Vec<PointId>,
}

#[derive(Serialize, Deserialize)]
struct StoredPayloadRegistry {
    format_version: u16,
    indexes: Vec<StoredPayloadIndex>,
}

pub struct PayloadSnapshot {
    pub magic: Magic,
    pub version: u16,
    pub bytes: Vec<u8>,
}

pub trait SerializablePayloadIndex {
    fn serialize_payload(&self) -> Result<PayloadSnapshot, DbError>;
    fn deserialize_payload(snapshot: &PayloadSnapshot) -> Result<Self, DbError>
    where
        Self: Sized;
}

impl SerializablePayloadIndex for PayloadIndexRegistry {
    fn serialize_payload(&self) -> Result<PayloadSnapshot, DbError> {
        let mut indexes = Vec::new();
        for field in self.fields() {
            let index = self.get(field).expect("field comes from fields()");
            indexes.push(StoredPayloadIndex {
                field: index.field().to_string(),
                schema: index.schema(),
                entries: index
                    .map()
                    .iter()
                    .map(|(key, ids)| (key.clone(), ids.iter().copied().collect()))
                    .collect(),
                all: index.all_elem_set().iter().copied().collect(),
            });
        }
        let stored = StoredPayloadRegistry {
            format_version: PAYLOAD_FORMAT_VER,
            indexes,
        };
        let bytes = bincode::serialize(&stored).map_err(|e| {
            DbError::SerializationError(format!("Failed to serialize payload indexes: {e}"))
        })?;

        Ok(PayloadSnapshot {
            magic: PAYLOAD_MAGIC_BYTES,
            version: PAYLOAD_FORMAT_VER,
            bytes,
        })
    }

    fn deserialize_payload(snapshot: &PayloadSnapshot) -> Result<Self, DbError> {
        if snapshot.magic != PAYLOAD_MAGIC_BYTES {
            return Err(DbError::SerializationError(
                "Invalid payload index magic bytes".to_string(),
            ));
        }
        if snapshot.version != PAYLOAD_FORMAT_VER {
            return Err(DbError::SerializationError(format!(
                "Unsupported payload index format version: {}",
                snapshot.version
            )));
        }

        let stored: StoredPayloadRegistry = bincode::deserialize(&snapshot.bytes).map_err(|e| {
            DbError::SerializationError(format!("Failed to deserialize payload indexes: {e}"))
        })?;

        let mut registry = PayloadIndexRegistry::new();
        for entry in stored.indexes {
            let map: BTreeMap<IndexKey, BTreeSet<PointId>> = entry
                .entries
                .into_iter()
                .map(|(key, ids)| (key, ids.into_iter().collect()))
                .collect();
            let all: BTreeSet<PointId> = entry.all.into_iter().collect();
            registry.indexes.insert(
                entry.field.clone(),
                PayloadIndex::from_parts(entry.field, entry.schema, map, all),
            );
        }
        Ok(registry)
    }
}
