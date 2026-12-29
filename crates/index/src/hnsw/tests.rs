use super::*;
use crate::flat::index::FlatIndex;
use crate::hnsw::types::VisitedList;
use crate::{IndexError, SerializableIndex, VectorIndex};
use defs::{IndexedVector, Similarity};
use storage::StorageEngine;
use storage::in_memory::MemoryStorage;
use uuid::Uuid;

const ID1: Uuid = Uuid::from_u128(1);
const ID2: Uuid = Uuid::from_u128(2);
const ID3: Uuid = Uuid::from_u128(3);
const ID4: Uuid = Uuid::from_u128(4);
const ID5: Uuid = Uuid::from_u128(5);

#[test]
fn test_entry_point_after_first_insert() {
    let mut index = HnswIndex::new(Similarity::Euclidean, 2);
    let v1 = IndexedVector {
        id: ID1,
        vector: vec![1.0, 0.0],
    };
    assert!(index.insert(v1).is_ok());

    // Entry point should be set to the first inserted id
    assert_eq!(index.index.entry_point, Some(index.index.id_of[&ID1]));
    // Layer 0 should contain the point
    assert!(index.index.node(index.index.id_of[&ID1]).is_some());
}

#[test]
fn test_connectivity_level0_after_two_inserts() {
    let mut index = HnswIndex::new(Similarity::Euclidean, 2);

    let v1 = IndexedVector {
        id: ID1,
        vector: vec![0.0, 0.0],
    };
    let v2 = IndexedVector {
        id: ID2,
        vector: vec![1.0, 0.0],
    };

    index.insert(v1).unwrap();
    index.insert(v2).unwrap();

    assert!(index.index.id_of.contains_key(&ID1));
    assert!(index.index.id_of.contains_key(&ID2));

    let id1 = index.index.id_of[&ID1];
    let id2 = index.index.id_of[&ID2];

    // At level 0, each should have at least one neighbor; commonly connected to each other
    let nbrs1_lvl0 = index.index.links(id1, 0);
    let nbrs2_lvl0 = index.index.links(id2, 0);
    assert!(!nbrs1_lvl0.is_empty());
    assert!(!nbrs2_lvl0.is_empty());

    // This check is lenient(probabilistic): only asserts that at least one side linked to the other
    let linked = nbrs1_lvl0.contains(&id2) || nbrs2_lvl0.contains(&id1);
    assert!(linked);
}

#[test]
fn test_search_matches_flat_small() {
    let mut flat = FlatIndex::new();
    let mut hnsw = HnswIndex::new(Similarity::Euclidean, 2);

    let data = vec![
        IndexedVector {
            id: ID1,
            vector: vec![1.0, 0.0],
        },
        IndexedVector {
            id: ID2,
            vector: vec![0.0, 1.0],
        },
        IndexedVector {
            id: ID3,
            vector: vec![1.0, 1.0],
        },
        IndexedVector {
            id: ID4,
            vector: vec![0.9, 0.1],
        },
        IndexedVector {
            id: ID5,
            vector: vec![0.2, 0.8],
        },
    ];

    for v in data.clone() {
        flat.insert(v.clone()).unwrap();
        hnsw.insert(v).unwrap();
    }

    let queries = vec![vec![1.0, 0.2], vec![0.1, 0.9]];
    let k = 2;

    for q in queries {
        let flat_ids = flat.search(q.clone(), Similarity::Euclidean, k).unwrap();
        let hnsw_ids = hnsw.search(q.clone(), Similarity::Euclidean, k).unwrap();

        //both return the same number of results and that HNSW matches Flat for this tiny dataset
        assert_eq!(hnsw_ids.len(), k.min(flat_ids.len()));
        assert_eq!(hnsw_ids, flat_ids);
    }
}

#[test]
fn test_search_empty_index_returns_empty() {
    let index = HnswIndex::new(Similarity::Euclidean, 2);
    let res = index
        .search(vec![0.0, 0.0], Similarity::Euclidean, 3)
        .unwrap();
    assert!(res.is_empty());
}

#[test]
fn test_search_rejects_mismatched_similarity() {
    let index = HnswIndex::new(Similarity::Euclidean, 2);
    let res = index.search(vec![0.0, 0.0], Similarity::Manhattan, 1);
    assert!(matches!(res, Err(IndexError::UnsupportedSimilarity { .. })));
}

#[test]
fn test_search_k_zero_returns_empty() {
    let mut index = HnswIndex::new(Similarity::Euclidean, 2);
    index
        .insert(IndexedVector {
            id: ID1,
            vector: vec![0.0, 0.0],
        })
        .unwrap();
    let res = index
        .search(vec![0.0, 0.0], Similarity::Euclidean, 0)
        .unwrap();
    assert!(res.is_empty());
}

#[test]
fn test_search_cosine_normalization_basic() {
    let mut index = HnswIndex::new(Similarity::Cosine, 2);
    index
        .insert(IndexedVector {
            id: ID1,
            vector: vec![1.0, 0.0],
        })
        .unwrap();
    index
        .insert(IndexedVector {
            id: ID2,
            vector: vec![0.0, 1.0],
        })
        .unwrap();
    let res = index
        .search(vec![10.0, 0.0], Similarity::Cosine, 1)
        .unwrap();
    assert_eq!(res, vec![(ID1, 0.0)]);
}

#[test]
fn test_soft_delete_and_search_skip() {
    let mut index = HnswIndex::new(Similarity::Euclidean, 2);
    index
        .insert(IndexedVector {
            id: ID1,
            vector: vec![0.0, 0.0],
        })
        .unwrap();
    index
        .insert(IndexedVector {
            id: ID2,
            vector: vec![1.0, 0.0],
        })
        .unwrap();
    index
        .insert(IndexedVector {
            id: ID3,
            vector: vec![0.0, 1.0],
        })
        .unwrap();

    let existed = index.delete(ID2).unwrap();
    assert!(existed);
    let n2 = index
        .index
        .node(index.index.id_of[&ID2])
        .expect("node 2 must exist");
    assert!(n2.deleted);

    // Search near id=2 should not return 2
    let res = index
        .search(vec![0.9, 0.1], Similarity::Euclidean, 2)
        .unwrap();
    assert!(!res.iter().any(|(id, _)| *id == ID2));

    // Deleting a non-existent id returns false
    let existed = index.delete(ID4).unwrap();
    assert!(!existed);

    // If entry point was 2, it should be updated to a non-deleted id
    if let Some(ep) = index.index.entry_point
        && ep == index.index.id_of[&ID2]
    {
        panic!("entry point should have been moved off deleted id");
    }
}

#[test]
fn test_stats_and_deleted_ratio() {
    let mut index = HnswIndex::new(Similarity::Euclidean, 2);
    index
        .insert(IndexedVector {
            id: ID1,
            vector: vec![0.0, 0.0],
        })
        .unwrap();
    index
        .insert(IndexedVector {
            id: ID2,
            vector: vec![1.0, 0.0],
        })
        .unwrap();
    index
        .insert(IndexedVector {
            id: ID3,
            vector: vec![0.0, 1.0],
        })
        .unwrap();
    index
        .insert(IndexedVector {
            id: ID4,
            vector: vec![1.0, 1.0],
        })
        .unwrap();

    index.delete(ID2).unwrap();

    let stats = index.stats();
    assert_eq!(stats.alive + stats.deleted, index.index.nodes.len());
    assert_eq!(stats.deleted, 1);
    assert_eq!(stats.alive, index.index.nodes.len() - 1);

    // Ratio should be > 0 and <= 0.5 for 1/4 deleted
    let ratio = index.deleted_ratio();
    assert!(ratio > 0.0 && ratio <= 0.5, "ratio was {ratio}");

    // Histogram sums to alive count
    let sum_hist: usize = stats.level_histogram.values().sum();
    assert_eq!(sum_hist, stats.alive);
}

fn test_vectors(dim: usize) -> (Vec<f32>, Vec<f32>) {
    let a = (0..dim).map(|i| (i % 7) as f32 / 7.0).collect();
    let b = (0..dim).map(|i| (i % 5) as f32 / 5.0).collect();
    (a, b)
}

#[test]
fn test_l2_squared_matches_simple_loop() {
    for dim in [1, 15, 16, 17, 128, 784] {
        let (a, b) = test_vectors(dim);

        let mut expected = 0.0f32;
        for (x, y) in a.iter().zip(&b) {
            expected += (x - y) * (x - y);
        }

        let got = kernel::l2_squared(&a, &b);
        assert!((got - expected).abs() <= expected * 1e-5, "dim {dim}");
    }
}

#[test]
fn test_dot_matches_simple_loop() {
    for dim in [1, 15, 16, 17, 128, 784] {
        let (a, b) = test_vectors(dim);

        let mut expected = 0.0f32;
        for (x, y) in a.iter().zip(&b) {
            expected += x * y;
        }

        let got = kernel::dot(&a, &b);
        assert!((got - expected).abs() <= expected * 1e-5, "dim {dim}");
    }
}

fn random_vectors(count: usize, dim: usize, seed: u32) -> Vec<Vec<f32>> {
    let mut state = seed;
    let mut vectors = Vec::new();
    for _ in 0..count {
        let mut v = Vec::new();
        for _ in 0..dim {
            state = state.wrapping_mul(1103515245).wrapping_add(12345);
            v.push((state >> 16) as f32 / 65536.0);
        }
        vectors.push(v);
    }
    vectors
}

#[test]
fn test_search_matches_flat_500_points() {
    let mut flat = FlatIndex::new();
    let mut hnsw = HnswIndex::new(Similarity::Euclidean, 16);

    for (i, v) in random_vectors(500, 16, 1).into_iter().enumerate() {
        let point = IndexedVector {
            id: Uuid::from_u128(i as u128),
            vector: v,
        };
        flat.insert(point.clone()).unwrap();
        hnsw.insert(point).unwrap();
    }

    for q in random_vectors(20, 16, 2) {
        let flat_res = flat.search(q.clone(), Similarity::Euclidean, 10).unwrap();
        let hnsw_res = hnsw
            .search_with_ef(q, Similarity::Euclidean, 10, Some(500))
            .unwrap();

        let flat_ids: Vec<Uuid> = flat_res.iter().map(|(id, _)| *id).collect();
        let hnsw_ids: Vec<Uuid> = hnsw_res.iter().map(|(id, _)| *id).collect();
        assert_eq!(hnsw_ids, flat_ids);
    }
}

#[test]
fn test_same_results_after_snapshot() {
    let storage = MemoryStorage::new();
    let mut index = HnswIndex::new(Similarity::Euclidean, 16);

    for (i, v) in random_vectors(200, 16, 3).into_iter().enumerate() {
        let id = Uuid::from_u128(i as u128);
        storage.insert_point(id, Some(v.clone()), None).unwrap();
        index.insert(IndexedVector { id, vector: v }).unwrap();
    }

    let queries = random_vectors(10, 16, 4);
    let mut before = Vec::new();
    for q in &queries {
        before.push(index.search(q.clone(), Similarity::Euclidean, 5).unwrap());
    }

    let snapshot = index.snapshot().unwrap();
    let mut restored = HnswIndex::deserialize(&snapshot).unwrap();
    restored.populate_vectors(&storage).unwrap();

    for (q, expected) in queries.iter().zip(&before) {
        let got = restored
            .search(q.clone(), Similarity::Euclidean, 5)
            .unwrap();
        assert_eq!(&got, expected);
    }
}

#[test]
fn test_visited_tags_after_wrap() {
    let mut list = VisitedList::default();
    list.reset(4);
    assert!(list.insert(2));
    assert!(!list.insert(2));

    // after u16::MAX more searches the search number is back to the one that marked 2
    for _ in 0..u16::MAX {
        list.reset(4);
    }
    assert!(list.insert(2));
}

#[test]
fn test_insert_after_delete() {
    let mut index = HnswIndex::new(Similarity::Euclidean, 2);
    for i in 0..20 {
        index
            .insert(IndexedVector {
                id: Uuid::from_u128(100 + i),
                vector: vec![i as f32, 0.0],
            })
            .unwrap();
    }

    let deleted = Uuid::from_u128(110);
    index.delete(deleted).unwrap();

    // a deleted vector must never be read again, so make it unusable
    let n = index.index.id_of[&deleted] as usize;
    index.vectors[n * 2..n * 2 + 2].fill(f32::NAN);

    for i in 0..20 {
        let res = index.insert(IndexedVector {
            id: Uuid::from_u128(200 + i),
            vector: vec![i as f32 + 0.5, 0.0],
        });
        assert!(res.is_ok(), "insert {i} failed: {res:?}");
    }
}

#[test]
fn test_snapshot_after_delete() {
    let storage = MemoryStorage::new();
    let mut index = HnswIndex::new(Similarity::Euclidean, 16);

    for (i, v) in random_vectors(200, 16, 5).into_iter().enumerate() {
        let id = Uuid::from_u128(i as u128);
        storage.insert_point(id, Some(v.clone()), None).unwrap();
        index.insert(IndexedVector { id, vector: v }).unwrap();
    }

    // delete removes the point from storage too, like the api does
    for i in (0..200).step_by(20) {
        let id = Uuid::from_u128(i);
        index.delete(id).unwrap();
        storage.delete_point(id).unwrap();
    }

    let queries = random_vectors(10, 16, 6);
    let mut before = Vec::new();
    for q in &queries {
        before.push(index.search(q.clone(), Similarity::Euclidean, 5).unwrap());
    }

    let snapshot = index.snapshot().unwrap();
    let mut restored = HnswIndex::deserialize(&snapshot).unwrap();
    restored.populate_vectors(&storage).unwrap();

    for (q, expected) in queries.iter().zip(&before) {
        let got = restored
            .search(q.clone(), Similarity::Euclidean, 5)
            .unwrap();
        assert_eq!(&got, expected);
    }

    for (i, v) in random_vectors(50, 16, 7).into_iter().enumerate() {
        let id = Uuid::from_u128(1000 + i as u128);
        restored.insert(IndexedVector { id, vector: v }).unwrap();
    }
}

#[test]
fn test_cosine_snapshot_reload() {
    let storage = MemoryStorage::new();
    let mut index = HnswIndex::new(Similarity::Cosine, 16);

    // storage keeps the raw vector, like the api does
    for (i, v) in random_vectors(200, 16, 8).into_iter().enumerate() {
        let id = Uuid::from_u128(i as u128);
        storage.insert_point(id, Some(v.clone()), None).unwrap();
        index.insert(IndexedVector { id, vector: v }).unwrap();
    }

    let snapshot = index.snapshot().unwrap();
    let mut restored = HnswIndex::deserialize(&snapshot).unwrap();
    restored.populate_vectors(&storage).unwrap();

    assert_eq!(restored.vectors, index.vectors);
    for q in random_vectors(10, 16, 9) {
        let expected = index.search(q.clone(), Similarity::Cosine, 5).unwrap();
        let got = restored.search(q, Similarity::Cosine, 5).unwrap();
        assert_eq!(got, expected);
    }
}

#[test]
fn test_reload_with_wrong_vector_length() {
    let storage = MemoryStorage::new();
    let mut index = HnswIndex::new(Similarity::Euclidean, 2);
    index
        .insert(IndexedVector {
            id: ID1,
            vector: vec![1.0, 0.0],
        })
        .unwrap();
    index
        .insert(IndexedVector {
            id: ID2,
            vector: vec![0.0, 1.0],
        })
        .unwrap();

    storage
        .insert_point(ID1, Some(vec![1.0, 0.0, 0.0]), None)
        .unwrap();
    storage
        .insert_point(ID2, Some(vec![0.0, 1.0]), None)
        .unwrap();

    let snapshot = index.snapshot().unwrap();
    let mut restored = HnswIndex::deserialize(&snapshot).unwrap();
    assert!(restored.populate_vectors(&storage).is_err());
}
