use super::types::{FieldType, IndexKey, PayloadIndexError};
use defs::{Metadata, PointId};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug)]
pub struct PayloadIndex {
    field: String,
    schema: FieldType,
    map: BTreeMap<IndexKey, BTreeSet<PointId>>, // hashmap of sorted values to pointid
    all: BTreeSet<PointId>,                     // set of all pointids here
}

impl PayloadIndex {
    pub fn new(field: impl Into<String>, schema: FieldType) -> Self {
        Self {
            field: field.into(),
            schema,
            map: BTreeMap::new(),
            all: BTreeSet::new(),
        }
    }

    pub fn field(&self) -> &str {
        &self.field
    }

    pub fn schema(&self) -> FieldType {
        self.schema
    }

    pub fn total_nodes(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
    pub fn map(&self) -> &BTreeMap<IndexKey, BTreeSet<PointId>> {
        &self.map
    }
    pub fn all_elem_set(&self) -> &BTreeSet<PointId> {
        &self.all
    }

    pub fn insert(&mut self, id: PointId, metadata: &Metadata) {
        let Some(value) = resolve_path(metadata, &self.field) else {
            return;
        };
        let keys = self.schema.keys(value);
        if keys.is_empty() {
            return;
        }
        for key in keys {
            self.map.entry(key).or_default().insert(id);
        }
        self.all.insert(id);
    }

    pub fn delete(&mut self, id: PointId, metadata: &Metadata) {
        let Some(value) = resolve_path(metadata, &self.field) else {
            self.all.remove(&id);
            return;
        };
        for key in self.schema.keys(value) {
            if let Some(ids) = self.map.get_mut(&key) {
                ids.remove(&id);
                if ids.is_empty() {
                    self.map.remove(&key);
                }
            }
        }
        self.all.remove(&id);
    }

    pub fn from_parts(
        field: String,
        schema: FieldType,
        map: BTreeMap<IndexKey, BTreeSet<PointId>>,
        all: BTreeSet<PointId>,
    ) -> Self {
        Self {
            field,
            schema,
            map,
            all,
        }
    }
}

#[derive(Debug, Default)]
pub struct PayloadIndexRegistry {
    pub(super) indexes: HashMap<String, PayloadIndex>,
}

impl PayloadIndexRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_index(
        &mut self,
        field: impl Into<String>,
        schema: FieldType,
    ) -> Result<(), PayloadIndexError> {
        let field = field.into();
        if self.indexes.contains_key(&field) {
            return Err(PayloadIndexError::AlreadyExists(field));
        }
        self.indexes
            .insert(field.clone(), PayloadIndex::new(field, schema));
        Ok(())
    }

    pub fn drop_index(&mut self, field: &str) -> Result<(), PayloadIndexError> {
        if self.indexes.remove(field).is_none() {
            return Err(PayloadIndexError::NotFound(field.to_string()));
        }
        Ok(())
    }

    pub fn has_index(&self, field: &str) -> bool {
        self.indexes.contains_key(field)
    }

    pub fn get(&self, field: &str) -> Option<&PayloadIndex> {
        self.indexes.get(field)
    }

    pub fn fields(&self) -> Vec<&str> {
        let mut fields: Vec<&str> = self.indexes.keys().map(String::as_str).collect();
        fields.sort_unstable();
        fields
    }

    pub fn is_empty(&self) -> bool {
        self.indexes.is_empty()
    }

    pub fn insert(&mut self, id: PointId, metadata: &Metadata) {
        for index in self.indexes.values_mut() {
            index.insert(id, metadata);
        }
    }

    pub fn delete(&mut self, id: PointId, metadata: &Metadata) {
        for index in self.indexes.values_mut() {
            index.delete(id, metadata);
        }
    }
}

fn resolve_path<'a>(metadata: &'a Metadata, key: &str) -> Option<&'a Json> {
    let mut segments = key.split('.');
    let first = segments.next()?;
    let mut current = metadata.get(first)?;
    for segment in segments {
        current = current.get(segment)?;
    }
    Some(current)
}
