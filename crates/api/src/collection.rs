use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use defs::{Dimension, Similarity, SnapshottableDb};
use index::IndexType;
use serde::{Deserialize, Serialize};
use snapshot::{
    Snapshot,
    engine::SnapshotEngine,
    registry::{SnapshotRegistry, local::LocalRegistry},
};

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
    catalog_write_lock: Mutex<()>,
}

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
        let mut seeded = HashSet::new();
        if !specs.contains_key(DEFAULT_COLLECTION) {
            specs.insert(
                DEFAULT_COLLECTION.to_string(),
                CollectionSpec::from_defaults(&defaults),
            );
            seeded.insert(DEFAULT_COLLECTION.to_string());
            catalog_dirty = true;
        }

        let mut collections = HashMap::with_capacity(specs.len());
        for (name, spec) in &specs {
            let path = collections_root.join(name);

            // only warn for entries that came from the catalog: a new 'default' has no dir on it's first boot
            if !path.exists() && !seeded.contains(name) {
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
            catalog_write_lock: Mutex::new(()),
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

    // returns specs of a collection (without opening anything)
    pub fn describe(&self, name: &str) -> Result<CollectionSpec> {
        let key = Self::resolve(name);

        let specs = self.specs.read().map_err(|_| ApiError::LockError)?;

        specs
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

        let path = self.root.join("collections").join(&spec.id);

        // load/build config
        let cfg = DbConfig {
            data_path: path.clone(),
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

            if path.exists() {
                return Err(ApiError::CollectionDirectoryConflict {
                    name: spec.id.clone(),
                    reason: format!(
                        "a data directory exists at '{}' but the collection is not registered; \
                         it is left over from a failed create/delete or a lost catalog, so \
                         remove it manually or adopt it",
                        path.display()
                    ),
                });
            }

            // remove dir if init_api fails after dir is created
            let db = match init_api(cfg) {
                Ok(db) => Arc::new(db),
                Err(e) => {
                    if path.exists()
                        && let Err(rm) = fs::remove_dir_all(&path)
                    {
                        tracing::warn!(
                            "could not clean up partially created collection dir {}: {rm}",
                            path.display()
                        );
                    }
                    return Err(e);
                }
            };

            collections.insert(spec.id.clone(), Arc::clone(&db));
            db
        };

        let id = spec.id.clone();
        {
            let mut specs = self.specs.write().map_err(|_| ApiError::LockError)?;
            specs.insert(id.clone(), spec);

            if let Err(e) = self.write_catalog_locked(&specs) {
                specs.remove(&id);
                drop(specs);

                if let Ok(mut collections) = self.collections.write() {
                    collections.remove(&id);
                }

                drop(db);

                if path.exists()
                    && let Err(rm) = fs::remove_dir_all(&path)
                {
                    tracing::warn!(
                        "could not clean up collection dir {} after a failed persist: {rm}",
                        path.display()
                    );
                }

                return Err(e);
            }
        }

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

            // Persist under the same guard, so the removal becomes visible to readers only
            // once it is durable. A crash after this leaves an orphan directory, which is
            // recoverable, rather than an entry pointing at a directory being deleted.
            self.write_catalog_locked(&specs)?;
        }

        let path = self.root.join("collections").join(key);
        if path.exists()
            && let Err(e) = fs::remove_dir_all(&path)
        {
            return Err(ApiError::CollectionDirectoryConflict {
                name: key.to_string(),
                reason: format!(
                    "the collection was unregistered but its data directory '{}' could not be \
                     removed: {e}; remove it manually before reusing the name",
                    path.display()
                ),
            });
        }

        Ok(())
    }

    // snapshots live at <DATA_PATH>/snapshots/<collection>/
    pub fn snapshots_dir(&self, name: &str) -> Result<PathBuf> {
        let key = Self::resolve(name);
        let _spec = self.describe(key)?;
        Ok(self.root.join("snapshots").join(key))
    }

    // snapshot engine bound to one collection
    pub fn snapshot_engine(&self, name: &str, last_k: usize) -> Result<SnapshotEngine> {
        let key = Self::resolve(name);
        let spec = self.describe(key)?;
        let db = self.get(key)?;
        let dir = self.root.join("snapshots").join(key);

        let registry = LocalRegistry::new(&dir).map_err(|e| ApiError::SnapshotError {
            reason: format!("{e:?}"),
        })?;
        let registry: Arc<Mutex<dyn SnapshotRegistry>> = Arc::new(Mutex::new(registry));
        let db: Arc<dyn SnapshottableDb> = db;

        Ok(SnapshotEngine::new(
            last_k,
            spec.id,
            spec.similarity,
            db,
            registry,
        ))
    }

    // (reclaim orphan)
    pub fn restore_collection(&self, snapshot_path: &Path) -> Result<Arc<VectorDb>> {
        let manifest = Snapshot::manifest(snapshot_path).map_err(|e| ApiError::SnapshotError {
            reason: format!("{e:?}"),
        })?;

        let name = manifest.collection.clone();
        validate_name(&name)?;

        if manifest.storage_type != self.defaults.storage_type {
            return Err(ApiError::SnapshotError {
                reason: format!(
                    "snapshot was taken with storage type {:?} but this server uses {:?}",
                    manifest.storage_type, self.defaults.storage_type
                ),
            });
        }

        {
            let collections = self.collections.read().map_err(|_| ApiError::LockError)?;
            if collections.contains_key(&name) {
                return Err(ApiError::CollectionAlreadyExists { name });
            }
        }

        let data_path = self.root.join("collections").join(&name);
        let (storage, index, manifest) =
            Snapshot::load(snapshot_path, &data_path).map_err(|e| ApiError::SnapshotError {
                reason: format!("{e:?}"),
            })?;

        let db = Arc::new(VectorDb::_new(storage, index, manifest.dimensions));
        let spec = CollectionSpec {
            id: name.clone(),
            dimension: manifest.dimensions,
            similarity: manifest.similarity,
            index_type: manifest.index_type,
        };

        {
            let mut collections = self.collections.write().map_err(|_| ApiError::LockError)?;
            if collections.contains_key(&name) {
                return Err(ApiError::CollectionAlreadyExists { name });
            }
            collections.insert(name.clone(), Arc::clone(&db));
        }

        {
            let mut specs = self.specs.write().map_err(|_| ApiError::LockError)?;
            specs.insert(name.clone(), spec);

            if let Err(e) = self.write_catalog_locked(&specs) {
                specs.remove(&name);
                drop(specs);
                if let Ok(mut collections) = self.collections.write() {
                    collections.remove(&name);
                }
                return Err(e);
            }
        }

        Ok(db)
    }

    // Snapshot specs and persist. Callers that already hold the specs guard must call
    // write_catalog_locked directly - re-acquiring results in a deadlock, since RwLock is not reentrant
    fn save_catalog(&self) -> Result<()> {
        let specs = self.specs.read().map_err(|_| ApiError::LockError)?;
        self.write_catalog_locked(&specs)
    }

    // Persist the given snapshot
    // Lock order is specs (held by the caller) then catalog_write_lock
    fn write_catalog_locked(&self, specs: &HashMap<String, CollectionSpec>) -> Result<()> {
        // lock held from the snapshot through the rename
        let _catalog_guard = self
            .catalog_write_lock
            .lock()
            .map_err(|_| ApiError::LockError)?;

        let catalog = CatalogFile {
            version: CATALOG_VERSION,
            collections: specs
                .iter()
                .map(|(name, spec)| (name.clone(), spec.clone()))
                .collect(),
        };

        // serialize in mem first (serialization failure never corrupts the file)
        let json = serde_json::to_string_pretty(&catalog).map_err(|e| ApiError::CatalogError {
            reason: format!("could not serialize catalog: {e}"),
        })?;

        let path = self.root.join(CATALOG_FILE);
        let tmp = self.root.join(CATALOG_TMP_FILE);

        fs::write(&tmp, json).map_err(|e| ApiError::CatalogError {
            reason: format!("could not write {}: {e}", tmp.display()),
        })?;

        fs::File::open(&tmp)
            .and_then(|file| file.sync_all())
            .map_err(|e| ApiError::CatalogError {
                reason: format!("could not sync {}: {e}", tmp.display()),
            })?;

        fs::rename(&tmp, &path).map_err(|e| ApiError::CatalogError {
            reason: format!("could not replace {}: {e}", path.display()),
        })?;

        Ok(())
    }

    fn warn_unregistered_directories(&self, collections_root: &Path) {
        let Ok(entries) = fs::read_dir(collections_root) else {
            return;
        };

        let known: HashSet<String> = match self.specs.read() {
            Ok(specs) => specs.keys().cloned().collect(),
            Err(_) => return,
        };

        let mut orphans = Vec::new();
        for entry in entries.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !known.contains(&name) {
                orphans.push(name);
            }
        }

        for name in &orphans {
            tracing::warn!(
                "unregistered directory under collections/: '{name}' (not in {CATALOG_FILE})"
            );
        }

        if !orphans.is_empty() {
            tracing::warn!(
                "{} unregistered collection dir(s) found; nothing was deleted. Adopt or remove them manually.",
                orphans.len()
            );
        }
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

fn load_catalog(root: &Path) -> Result<Option<CatalogFile>> {
    let path = root.join(CATALOG_FILE);

    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(ApiError::CatalogError {
                reason: format!("could not read {}: {e}", path.display()),
            });
        }
    };

    let catalog: CatalogFile =
        serde_json::from_str(&contents).map_err(|e| ApiError::CatalogError {
            reason: format!("could not parse {}: {e}", path.display()),
        })?;

    if catalog.version != CATALOG_VERSION {
        return Err(ApiError::CatalogError {
            reason: format!(
                "unsupported catalog version {} (expected {})",
                catalog.version, CATALOG_VERSION
            ),
        });
    }

    Ok(Some(catalog))
}
