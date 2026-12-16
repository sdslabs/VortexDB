use super::*;

use crate::collection::{CollectionManager, CollectionSpec, DEFAULT_COLLECTION};

// TODO: Add more exhaustive tests

use std::sync::Mutex;

use defs::ContentType;
use snapshot::{engine::SnapshotEngine, registry::local::LocalRegistry};
use tempfile::{TempDir, tempdir};

// Helper function to create a test database
fn create_test_db() -> (VectorDb, TempDir) {
    create_test_db_with_storage(StorageType::RocksDb)
}

fn create_test_db_with_storage(storage_type: StorageType) -> (VectorDb, TempDir) {
    let temp_dir = tempdir().unwrap();
    let config = DbConfig {
        storage_type,
        index_type: IndexType::Flat,
        data_path: temp_dir.path().to_path_buf(),
        dimension: 3,
        similarity: Similarity::Cosine,
        hnsw_config: HnswConfig::default(),
        kd_tree_config: KDTreeConfig::default(),
    };
    (init_api(config).unwrap(), temp_dir)
}

fn test_payload(content: &str) -> Payload {
    Payload {
        content_type: ContentType::Text,
        content: content.to_string(),
    }
}

#[test]
fn test_insert_and_get() {
    let (db, _temp_dir) = create_test_db();
    let vector = vec![1.0, 2.0, 3.0];
    let payload = Payload {
        content_type: ContentType::Text,
        content: "Test content".to_string(),
    };

    // Test insert
    let id = db.insert(vector.clone(), payload.clone()).unwrap();
    assert!(id != Uuid::nil());

    // Test get
    let point = db.get(id).unwrap().unwrap();
    assert_eq!(point.id, id);
    assert_eq!(point.vector.as_ref().unwrap(), &vector);
    assert_eq!(point.payload.as_ref().unwrap(), &payload);
    assert_eq!(
        point.payload.as_ref().unwrap().content_type,
        ContentType::Text
    );
    assert_eq!(point.payload.as_ref().unwrap().content, "Test content");
}

#[test]
fn test_insert_and_get_with_in_memory_storage() {
    let (db, _temp_dir) = create_test_db_with_storage(StorageType::InMemory);
    let vector = vec![1.0, 2.0, 3.0];
    let payload = test_payload("Test content");

    let id = db.insert(vector.clone(), payload.clone()).unwrap();
    let point = db.get(id).unwrap().unwrap();

    assert_eq!(point.id, id);
    assert_eq!(point.vector, Some(vector));
    assert_eq!(point.payload, Some(payload));
}

#[test]
fn test_dimension_mismatch() {
    let (db, _temp_dir) = create_test_db();
    let v1 = vec![1.0, 2.0, 3.0];
    let v2 = vec![1.0, 2.0];
    let payload = defs::Payload {
        content_type: ContentType::Text,
        content: "tester".to_string(),
    };

    let res1 = db.insert(v1, payload.clone());
    assert!(res1.is_ok());

    // Insert vector of dimension 2 != 3
    let res2 = db.insert(v2, payload);
    assert!(res2.is_err());
    match res2.unwrap_err() {
        ApiError::DimensionMismatch { expected, got } => {
            assert_eq!(expected, 3);
            assert_eq!(got, 2);
        }
        other => panic!("Expected DimensionMismatch, got: {:?}", other),
    }
}

#[test]
fn test_delete() {
    let (db, _temp_dir) = create_test_db();
    let vector = vec![1.0, 2.0, 3.0];
    let payload = Payload {
        content_type: ContentType::Text,
        content: "Test content".to_string(),
    };

    // Insert a point
    let id = db.insert(vector, payload).unwrap();

    // try deleting a point that does not exist
    let found = db.delete(Uuid::new_v4());
    assert!(found.is_ok());
    assert!(!found.unwrap());

    // delete the point
    assert!(db.get(id).unwrap().is_some());
    db.delete(id).unwrap();
    assert!(db.get(id).unwrap().is_none());
}

#[test]
fn test_search() {
    let (db, _temp_dir) = create_test_db();

    // Insert some points
    let vectors = vec![
        vec![1.0, 0.0, 0.0],
        vec![0.0, 1.0, 0.0],
        vec![0.0, 0.0, 1.0],
    ];

    let mut ids = Vec::new();
    for vector in vectors {
        let payload = Payload {
            content_type: ContentType::Text,
            content: format!("Test content {vector:?}"),
        };
        let id = db.insert(vector, payload).unwrap();
        ids.push(id);
    }

    // Search for the closest vector to [1.0, 0.1, 0.1]
    let query = vec![1.0, 0.1, 0.1];
    let results = db
        .search(SearchQueryInput {
            vector: query,
            similarity: Similarity::Cosine,
            limit: 1,
            ef: None,
        })
        .unwrap();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, ids[0]); // The first vector should be closest
    let expected = 1.0 - 1.0 / 1.02f32.sqrt();
    assert!((results[0].1 - expected).abs() < 1e-6);
}

#[test]
fn test_search_limit() {
    let (db, _temp_dir) = create_test_db();

    // Insert 5 points
    let mut ids = Vec::new();
    for i in 0..5 {
        let vector = vec![i as f32, 0.0, 0.0];
        let id = db
            .insert(
                vector,
                Payload {
                    content_type: ContentType::Text,
                    content: format!("Test content {i}"),
                },
            )
            .unwrap();
        ids.push(id);
    }

    // Search with limit 3
    let query = vec![0.0, 0.0, 0.0];
    let results = db
        .search(SearchQueryInput {
            vector: query,
            similarity: Similarity::Euclidean,
            limit: 3,
            ef: None,
        })
        .unwrap();

    assert_eq!(results.len(), 3);
}

#[test]
fn test_search_zero_limit() {
    let (db, _temp_dir) = create_test_db();

    let query = vec![1.0, 2.0, 3.0];
    let result = db.search(SearchQueryInput {
        vector: query,
        similarity: Similarity::Cosine,
        limit: 0,
        ef: None,
    });

    assert!(result.is_err());
    match result.unwrap_err() {
        ApiError::InvalidSearchLimit { limit } => {
            assert_eq!(limit, 0);
        }
        other => panic!("Expected InvalidSearchLimit, got: {:?}", other),
    }
}

#[test]
fn test_empty_database() {
    let (db, _temp_dir) = create_test_db();

    // Get non-existent point
    assert!(db.get(Uuid::new_v4()).unwrap().is_none());

    let query = vec![1.0, 2.0, 3.0];
    let results = db
        .search(SearchQueryInput {
            vector: query,
            similarity: Similarity::Cosine,
            limit: 10,
            ef: None,
        })
        .unwrap();
    assert_eq!(results.len(), 0);
}

#[test]
fn test_list_vectors() {
    let (db, _temp_dir) = create_test_db();
    // insert some points
    let mut ids = Vec::new();
    for i in 0..10 {
        let i = i as f32;
        let vector = vec![i, i + 1.0, i + 2.0];
        let id = db
            .insert(
                vector,
                Payload {
                    content_type: ContentType::Text,
                    content: format!("Test content {i}"),
                },
            )
            .unwrap();
        ids.push(id);
    }

    // list vectors with limit 5
    // list the values as well as their length
    let (vectors, next_offset) = db.list(Uuid::nil(), 5).unwrap().unwrap();
    assert_eq!(vectors.len(), 5);

    // list next set of vectors
    // list the values as well as their length
    let (next_vectors, _) = db.list(next_offset, 5).unwrap().unwrap();
    assert_eq!(next_vectors.len(), 5);
}

#[test]
fn test_build_index() {
    let (db, _temp_dir) = create_test_db();

    // insert some points
    for i in 0..10 {
        let i = i as f32;
        let vector = vec![i, i + 1.0, i + 2.0];
        db.insert(
            vector,
            Payload {
                content_type: ContentType::Text,
                content: format!("Test content {i}"),
            },
        )
        .unwrap();
    }

    // rebuild the index
    let inserted = db.build_index().unwrap();
    assert_eq!(inserted, 10);
}

#[test]
fn test_create_and_load_snapshot() {
    let (old_db, temp_dir) = create_test_db();

    let v1 = vec![0.0, 1.0, 2.0];
    let v2 = vec![3.0, 4.0, 5.0];
    let v3 = vec![6.0, 7.0, 8.0];

    let id1 = old_db
        .insert(
            v1.clone(),
            Payload {
                content_type: ContentType::Text,
                content: "test".to_string(),
            },
        )
        .unwrap();

    let id2 = old_db
        .insert(
            v2.clone(),
            Payload {
                content_type: ContentType::Text,
                content: "test".to_string(),
            },
        )
        .unwrap();

    let temp_snapshot_dir = tempdir().unwrap();
    let snapshot_path = old_db.create_snapshot(temp_snapshot_dir.path()).unwrap();

    // insert v3 after snapshot
    let id3 = old_db
        .insert(
            v3.clone(),
            Payload {
                content_type: ContentType::Text,
                content: "test".to_string(),
            },
        )
        .unwrap();

    let reload_config = DbRestoreConfig {
        data_path: temp_dir.path().to_path_buf(),
        snapshot_path,
    };

    std::mem::drop(old_db);
    let loaded_db = restore_from_snapshot(&reload_config).unwrap();

    assert!(loaded_db.get(id1).unwrap_or(None).is_some());
    assert!(loaded_db.get(id2).unwrap_or(None).is_some());
    assert!(loaded_db.get(id3).unwrap_or(None).is_none()); // v3 was inserted after snapshot was taken

    // vector restore check
    assert!(loaded_db.get(id1).unwrap().unwrap().vector.unwrap() == v1);
    assert!(loaded_db.get(id2).unwrap().unwrap().vector.unwrap() == v2);
}

#[test]
fn test_create_and_load_snapshot_with_in_memory_storage() {
    let (old_db, temp_dir) = create_test_db_with_storage(StorageType::InMemory);

    let v1 = vec![0.0, 1.0, 2.0];
    let v2 = vec![3.0, 4.0, 5.0];
    let v3 = vec![6.0, 7.0, 8.0];

    let id1 = old_db.insert(v1.clone(), test_payload("one")).unwrap();
    let id2 = old_db.insert(v2.clone(), test_payload("two")).unwrap();

    let temp_snapshot_dir = tempdir().unwrap();
    let snapshot_path = old_db.create_snapshot(temp_snapshot_dir.path()).unwrap();

    let id3 = old_db.insert(v3, test_payload("three")).unwrap();

    let reload_config = DbRestoreConfig {
        data_path: temp_dir.path().to_path_buf(),
        snapshot_path,
    };

    let loaded_db = restore_from_snapshot(&reload_config).unwrap();

    assert_eq!(loaded_db.get(id1).unwrap().unwrap().vector, Some(v1));
    assert_eq!(loaded_db.get(id2).unwrap().unwrap().vector, Some(v2));
    assert!(loaded_db.get(id3).unwrap().is_none());
}

#[test]
fn test_snapshot_engine() {
    let (_db, _temp_dir) = create_test_db();
    let db = Arc::new(Mutex::new(_db));

    let registry_tempdir = tempdir().unwrap();

    let registry = Arc::new(Mutex::new(
        LocalRegistry::new(registry_tempdir.path()).unwrap(),
    ));

    let last_k = 4;
    let mut se = SnapshotEngine::new(last_k, db.clone(), registry.clone());

    let v1 = vec![0.0, 1.0, 2.0];
    let v2 = vec![3.0, 4.0, 5.0];
    let v3 = vec![6.0, 7.0, 8.0];

    let test_vectors = vec![v1.clone(), v2.clone(), v3.clone()];
    let mut inserted_ids = Vec::new();

    for (i, vector) in test_vectors.clone().into_iter().enumerate() {
        se.snapshot().unwrap();
        let id = db
            .lock()
            .unwrap()
            .insert(
                vector.clone(),
                Payload {
                    content_type: ContentType::Text,
                    content: format!("{}", i),
                },
            )
            .unwrap();
        inserted_ids.push(id);
    }
    se.snapshot().unwrap();
    let snapshots = se.list_alive_snapshots().unwrap();

    // asserting these cases:
    // snapshot 0 : no vectors
    // snapshot 1 : v1
    // snapshot 2 : v1, v2
    // snapshot 3 : v1, v2, v3

    std::mem::drop(db);
    std::mem::drop(se);

    for (i, snapshot) in snapshots.iter().enumerate() {
        let temp_dir = tempdir().unwrap();
        let db = restore_from_snapshot(&DbRestoreConfig {
            data_path: temp_dir.path().to_path_buf(),
            snapshot_path: snapshot.path.clone(),
        })
        .unwrap();
        for j in 0..i {
            // test if point is present
            assert!(db.get(inserted_ids[j]).unwrap_or(None).is_some());
            // test vector restore
            assert!(db.get(inserted_ids[j]).unwrap().unwrap().vector.unwrap() == test_vectors[j]);
            // test payload restore
            assert!(
                db.get(inserted_ids[j])
                    .unwrap()
                    .unwrap()
                    .payload
                    .unwrap()
                    .content
                    == format!("{}", j)
            );
        }
        for absent_id in inserted_ids.iter().skip(i) {
            assert!(db.get(*absent_id).unwrap_or(None).is_none());
        }
        std::mem::drop(db);
    }
}

fn collection_spec(name: &str) -> CollectionSpec {
    CollectionSpec {
        id: name.to_string(),
        dimension: 4,
        similarity: Similarity::Cosine,
        index_type: IndexType::Flat,
    }
}

fn create_test_manager() -> (CollectionManager, TempDir) {
    let temp_dir = tempdir().unwrap();
    let config = DbConfig {
        storage_type: StorageType::RocksDb,
        index_type: IndexType::Flat,
        data_path: temp_dir.path().to_path_buf(),
        dimension: 3,
        similarity: Similarity::Cosine,
        hnsw_config: HnswConfig::default(),
        kd_tree_config: KDTreeConfig::default(),
    };
    let manager = CollectionManager::new(temp_dir.path().to_path_buf(), config).unwrap();
    (manager, temp_dir)
}

#[test]
fn test_collection_default_resolution() {
    let (manager, _temp_dir) = create_test_manager();

    assert!(manager.get(DEFAULT_COLLECTION).is_ok());
    assert!(manager.get("").is_ok());

    // unspecified name -> "default".
    assert_eq!(
        Arc::as_ptr(&manager.get("").unwrap()),
        Arc::as_ptr(&manager.get(DEFAULT_COLLECTION).unwrap())
    );

    assert!(matches!(
        manager.get("nope"),
        Err(ApiError::CollectionNotFound { .. })
    ));
}

#[test]
fn test_create_and_fetch_collection() {
    let (manager, temp_dir) = create_test_manager();

    let created = manager.create(collection_spec("products")).unwrap();

    // collection is at <DATA_PATH>/collections/<name>
    assert!(
        temp_dir
            .path()
            .join("collections")
            .join("products")
            .is_dir()
    );

    assert_eq!(
        Arc::as_ptr(&created),
        Arc::as_ptr(&manager.get("products").unwrap())
    );

    // check if it is a different instance from the default collection or not
    assert_ne!(
        Arc::as_ptr(&created),
        Arc::as_ptr(&manager.get(DEFAULT_COLLECTION).unwrap())
    );

    // check if repeated name results in error or not
    assert!(matches!(
        manager.create(collection_spec("products")),
        Err(ApiError::CollectionAlreadyExists { .. })
    ));
}

#[test]
fn test_create_rejects_invalid_names() {
    let (manager, _temp_dir) = create_test_manager();

    let long_name = "x".repeat(200);
    for bad in ["", "../etc/passwd", "a/b", "with space", long_name.as_str()] {
        assert!(
            matches!(
                manager.create(collection_spec(bad)),
                Err(ApiError::InvalidCollectionName { .. })
            ),
            "expected {bad:?} to be rejected"
        );
    }
}

fn collection_ids(manager: &CollectionManager) -> Vec<String> {
    manager.list().unwrap().into_iter().map(|s| s.id).collect()
}

#[test]
fn test_list_collections_is_sorted() {
    let (manager, _temp_dir) = create_test_manager();

    assert_eq!(collection_ids(&manager), ["default"].map(String::from));

    manager.create(collection_spec("products")).unwrap();
    manager.create(collection_spec("analytics")).unwrap();

    assert_eq!(
        collection_ids(&manager),
        ["analytics", "default", "products"].map(String::from)
    );

    let products = manager
        .list()
        .unwrap()
        .into_iter()
        .find(|s| s.id == "products")
        .unwrap();
    assert_eq!(products.dimension, 4);
    assert_eq!(products.index_type, IndexType::Flat);
}

#[test]
fn test_delete_collection() {
    let (manager, temp_dir) = create_test_manager();

    manager.create(collection_spec("products")).unwrap();
    manager.delete("products").unwrap();

    // no longer reachable
    assert!(matches!(
        manager.get("products"),
        Err(ApiError::CollectionNotFound { .. })
    ));
    // no longer listed
    assert_eq!(collection_ids(&manager), ["default"].map(String::from));
    assert!(
        !temp_dir
            .path()
            .join("collections")
            .join("products")
            .exists()
    );
}

#[test]
fn test_delete_default_is_refused() {
    let (manager, _temp_dir) = create_test_manager();

    assert!(matches!(
        manager.delete(DEFAULT_COLLECTION),
        Err(ApiError::ReservedCollection { .. })
    ));

    // the default collection is not deleted
    assert!(manager.get(DEFAULT_COLLECTION).is_ok());
    assert!(manager.get("").is_ok());
}

#[test]
fn test_delete_unknown_collection() {
    let (manager, _temp_dir) = create_test_manager();

    assert!(matches!(
        manager.delete("nope"),
        Err(ApiError::CollectionNotFound { .. })
    ));
}

#[test]
fn test_create_refuses_existing_directory() {
    let (manager, temp_dir) = create_test_manager();

    std::fs::create_dir_all(temp_dir.path().join("collections").join("products")).unwrap();

    // refuse the name rather than silently reopening the existing RocksDB - and report the
    // actual problem (an unregistered directory) instead of "already exists", which would
    // be misleading for a collection that was never created
    assert!(matches!(
        manager.create(collection_spec("products")),
        Err(ApiError::CollectionDirectoryConflict { .. })
    ));
}

#[test]
fn test_delete_surfaces_a_directory_it_could_not_remove() {
    use std::os::unix::fs::PermissionsExt;

    let (manager, temp_dir) = create_test_manager();
    manager.create(collection_spec("products")).unwrap();

    let collections_dir = temp_dir.path().join("collections");

    // Non-writable parent: remove_dir_all can unlink the files but not rmdir the now-empty
    // directory, so cleanup fails while the catalog write (in the data root) succeeds.
    let original = std::fs::metadata(&collections_dir).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_mode(0o555);
    std::fs::set_permissions(&collections_dir, readonly).unwrap();

    let result = manager.delete("products");

    std::fs::set_permissions(&collections_dir, original).unwrap();

    // the caller is told, instead of the failure living only in the server logs
    assert!(
        matches!(result, Err(ApiError::CollectionDirectoryConflict { .. })),
        "delete should surface a cleanup failure to the caller"
    );

    // it is unregistered, so a retry of create reports the real cause rather than
    // a misleading "already exists"
    assert!(matches!(
        manager.get("products"),
        Err(ApiError::CollectionNotFound { .. })
    ));
    assert!(matches!(
        manager.create(collection_spec("products")),
        Err(ApiError::CollectionDirectoryConflict { .. })
    ));
}

#[test]
fn test_collections_survive_restart() {
    let dir = tempdir().unwrap();
    let config = || DbConfig {
        storage_type: StorageType::RocksDb,
        index_type: IndexType::Flat,
        data_path: dir.path().to_path_buf(),
        dimension: 3,
        similarity: Similarity::Cosine,
        hnsw_config: HnswConfig::default(),
        kd_tree_config: KDTreeConfig::default(),
    };

    // session A: create a collection and put a point in it
    let point_id = {
        let manager = CollectionManager::new(dir.path().to_path_buf(), config()).unwrap();
        let products = manager.create(collection_spec("products")).unwrap();
        products
            .insert(vec![1.0, 2.0, 3.0, 4.0], test_payload("old"))
            .unwrap()
    }; // process "ends"

    assert!(dir.path().join("catalog.json").is_file());

    // session B: new manager but same data path
    let manager = CollectionManager::new(dir.path().to_path_buf(), config()).unwrap();

    // the collection is registered again, with its schema intact
    let products = manager.get("products").unwrap();
    let spec = manager
        .list()
        .unwrap()
        .into_iter()
        .find(|s| s.id == "products")
        .unwrap();
    assert_eq!(spec.dimension, 4);
    assert_eq!(spec.index_type, IndexType::Flat);

    // ...and so is the data. The catalog only proves the *schema* survived; these two
    // prove the per-collection storage reopened with its points and that the index was
    // rebuilt from them rather than coming back empty.
    let point = products.get(point_id).unwrap().unwrap();
    assert_eq!(point.vector.unwrap(), vec![1.0, 2.0, 3.0, 4.0]);
    assert_eq!(point.payload.unwrap().content, "old");

    let found = products
        .search(SearchQueryInput {
            vector: vec![1.0, 2.0, 3.0, 4.0],
            similarity: Similarity::Cosine,
            limit: 1,
            ef: None,
        })
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, point_id);
    assert!(found[0].1.abs() < 1e-6);
    assert!(
        manager
            .get("default")
            .unwrap()
            .get(point_id)
            .unwrap()
            .is_none()
    );
}

#[test]
fn test_concurrent_creates_all_reach_the_catalog() {
    let temp_dir = tempdir().unwrap();

    // InMemory storage is deliberate: `create` holds the `collections` write lock across
    // `init_api`, and a RocksDB open is slow enough to stagger the creates so their
    // catalog writes never overlap - which makes the test pass even without the lock.
    // InMemory makes `init_api` effectively instant, so the writes really do race.
    let config = DbConfig {
        storage_type: StorageType::InMemory,
        index_type: IndexType::Flat,
        data_path: temp_dir.path().to_path_buf(),
        dimension: 3,
        similarity: Similarity::Cosine,
        hnsw_config: HnswConfig::default(),
        kd_tree_config: KDTreeConfig::default(),
    };

    let manager = Arc::new(CollectionManager::new(temp_dir.path().to_path_buf(), config).unwrap());

    let names: Vec<String> = (0..16).map(|i| format!("c{i}")).collect();

    let handles: Vec<_> = names
        .iter()
        .map(|name| {
            let manager = Arc::clone(&manager);
            let spec = collection_spec(name);
            std::thread::spawn(move || manager.create(spec).map(|_| ()))
        })
        .collect();

    // Every create must succeed: without the lock, concurrent writers collide on the
    // shared `catalog.json.tmp` and at least one rename fails with ENOENT.
    for handle in handles {
        handle.join().unwrap().unwrap();
    }

    // ...and the last writer must not install a snapshot taken before another's insert.
    // Both the in-memory view and the file on disk must contain everything that returned Ok.
    let listed = collection_ids(&manager);
    let catalog = std::fs::read_to_string(temp_dir.path().join("catalog.json")).unwrap();

    for name in &names {
        assert!(listed.contains(name), "{name} missing from list()");
        assert!(
            catalog.contains(name),
            "{name} missing from catalog.json after concurrent creates"
        );
    }
}

#[test]
fn test_failed_persist_rolls_back_the_create() {
    let (manager, temp_dir) = create_test_manager();
    let data = temp_dir.path().to_path_buf();

    // Making the temp path a directory forces `fs::write` to fail with EISDIR, so the
    // catalog write fails *after* the collection is registered and its directory created.
    let tmp = data.join("catalog.json.tmp");
    std::fs::create_dir(&tmp).unwrap();

    assert!(
        manager.create(collection_spec("products")).is_err(),
        "create should fail when the catalog cannot be written"
    );

    // The registration must be rolled back, not left live-but-not-durable.
    assert!(matches!(
        manager.get("products"),
        Err(ApiError::CollectionNotFound { .. })
    ));
    assert!(!data.join("collections").join("products").exists());

    // ...and the name is immediately reusable.
    std::fs::remove_dir(&tmp).unwrap();
    assert!(manager.create(collection_spec("products")).is_ok());
}
