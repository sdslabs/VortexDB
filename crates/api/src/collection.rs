use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use defs::{Dimension, Similarity};
use index::IndexType;
use serde::{Deserialize, Serialize};

use crate::{ApiError, DbConfig, Result, VectorDb, init_api};

pub const DEFAULT_COLLECTION: &str = "default";
const MAX_COLLECTION_NAME_LEN: usize = 64;
const CATALOG_FILE: &str = "catalog.json";
const CATALOG_TMP_FILE: &str = "catalog.json.tmp";
const CATALOG_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionSpec {
    pub id: String,
    pub dimension: Dimension,
    pub similarity: Similarity,
    pub index_type: IndexType,
}

impl CollectionSpec {
    fn from_defaults(defaults: &DbConfig) -> Self {
        Self {
            id: DEFAULT_COLLECTION.to_string(),
            dimension: defaults.dimension,
            similarity: defaults.similarity,
            index_type: defaults.index_type,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct CatalogFile {
    version: u32,
    collections: BTreeMap<String, CollectionSpec>,
}

pub struct CollectionManager {
    root: PathBuf, // DATA_PATH
    defaults: DbConfig,
    collections: RwLock<HashMap<String, Arc<VectorDb>>>,
    specs: RwLock<HashMap<String, CollectionSpec>>,
}

// TODO : rethink how to implement "default" collection (whether to have a 'default' collection or not)
impl CollectionManager {
    pub fn new(root: PathBuf, defaults: DbConfig) -> Result<Self> {
        let collections_root = root.join("collections");

        fs::create_dir_all(&collections_root).map_err(|e| ApiError::InitializationFailed {
            reason: format!(
                "could not create collections dir {}: {e}",
                collections_root.display()
            ),
        })?;

        let mut specs = match load_catalog(&root)? {
            Some(catalog) => catalog.collections,
            None => BTreeMap::new(),
        };

        // seed default whenever the catalog does not account for it
        let mut catalog_dirty = false;
        if !specs.contains_key(DEFAULT_COLLECTION) {
            specs.insert(
                DEFAULT_COLLECTION.to_string(),
                CollectionSpec::from_defaults(&defaults),
            );
            catalog_dirty = true;
        }

        let mut collections = HashMap::with_capacity(specs.len());
        for (name, spec) in &specs {
            let path = collections_root.join(name);

            if !path.exists() {
                tracing::warn!(
                    "collection '{name}' is registered but {} is missing; creating it empty",
                    path.display()
                );
            }

            let cfg = DbConfig {
                data_path: path,
                dimension: spec.dimension,
                similarity: spec.similarity,
                index_type: spec.index_type,
                ..defaults.clone()
            };

            collections.insert(name.clone(), Arc::new(init_api(cfg)?));
        }

        let manager = Self {
            root,
            defaults,
            collections: RwLock::new(collections),
            specs: RwLock::new(specs.into_iter().collect()),
        };

        if catalog_dirty {
            manager.save_catalog()?;
        }

        manager.warn_unregistered_directories(&collections_root);

        Ok(manager)
    }

    pub fn get(&self, name: &str) -> Result<Arc<VectorDb>> {
        let key = Self::resolve(name);

        let collections = self.collections.read().map_err(|_| ApiError::LockError)?;

        collections
            .get(key)
            .cloned()
            .ok_or_else(|| ApiError::CollectionNotFound {
                name: key.to_string(),
            })
    }

    fn resolve(name: &str) -> &str {
        if name.is_empty() {
            DEFAULT_COLLECTION
        } else {
            name
        }
    }

    pub fn create(&self, spec: CollectionSpec) -> Result<Arc<VectorDb>> {
        validate_name(&spec.id)?;

        // dimension check
        if spec.dimension == 0 {
            return Err(ApiError::InitializationFailed {
                reason: "collection dimension must be greater than zero".to_string(),
            });
        }

        // Check for existing dir/collection of the same name in root/collections dir
        // (as the 'collections' HashMap may not contain the collection which have been created during previous startups)
        // This may lead to opening of existing RocksDB and the new collection (acc. to the user)
        // would inherit the points of the already exisiting collection
        let path = self.root.join("collections").join(&spec.id);
        if path.exists() {
            return Err(ApiError::CollectionAlreadyExists {
                name: spec.id.clone(),
            });
        }

        // load/build config
        let cfg = DbConfig {
            data_path: path,
            dimension: spec.dimension,
            similarity: spec.similarity,
            index_type: spec.index_type,
            ..self.defaults.clone()
        };

        let db = {
            let mut collections = self.collections.write().map_err(|_| ApiError::LockError)?;

            if collections.contains_key(&spec.id) {
                return Err(ApiError::CollectionAlreadyExists {
                    name: spec.id.clone(),
                });
            }

            let db = Arc::new(init_api(cfg)?);
            collections.insert(spec.id.clone(), Arc::clone(&db));
            db
        };

        {
            let mut specs = self.specs.write().map_err(|_| ApiError::LockError)?;
            specs.insert(spec.id.clone(), spec);
        }

        // Persist last: if this fails the collection is live but not durable, so a
        // restart discards it and leaves its directory as an orphan - never the other
        // way round, where the registry points at something unrecoverable.
        self.save_catalog()?;

        Ok(db)
    }

    pub fn list(&self) -> Result<Vec<CollectionSpec>> {
        let mut specs = {
            let specs = self.specs.read().map_err(|_| ApiError::LockError)?;
            specs.values().cloned().collect::<Vec<_>>()
        };

        // random thing added : sort HashMap for better visiblitiy for the usr
        specs.sort_by(|a, b| a.id.cmp(&b.id));

        Ok(specs)
    }

    pub fn delete(&self, name: &str) -> Result<()> {
        let key = Self::resolve(name);

        if key == DEFAULT_COLLECTION {
            return Err(ApiError::ReservedCollection {
                name: key.to_string(),
            });
        }

        {
            let collections = self.collections.read().map_err(|_| ApiError::LockError)?;
            if !collections.contains_key(key) {
                return Err(ApiError::CollectionNotFound {
                    name: key.to_string(),
                });
            }
        }

        // unregister first - dropping the last Arc<VectorDb> releases the storage engine's directory handle so that the cleanup works
        {
            let mut collections = self.collections.write().map_err(|_| ApiError::LockError)?;
            collections.remove(key);
        }
        {
            let mut specs = self.specs.write().map_err(|_| ApiError::LockError)?;
            specs.remove(key);
        }

        // a crash here leaves an orphan directory, which is recoverable,
        // rather than an entry pointing at a directory being deleted
        self.save_catalog()?;

        // an ongoing request may still hold this collection open, so in this case the
        // directory survives and is reported on a future startup
        let path = self.root.join("collections").join(key);
        if path.exists()
            && let Err(e) = fs::remove_dir_all(&path)
        {
            tracing::warn!("could not remove collection dir {}: {e}", path.display());
        }

        Ok(())
    }
}

fn validate_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= MAX_COLLECTION_NAME_LEN
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');

    if valid {
        Ok(())
    } else {
        Err(ApiError::InvalidCollectionName {
            name: name.to_string(),
        })
    }
}
