use std::collections::BTreeSet;

use defs::{FieldCondition, Filter, FilterOp, Metadata, PointId};
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;

fn meta(v: Value) -> Metadata {
    v.as_object().unwrap().clone()
}

fn id() -> PointId {
    Uuid::new_v4()
}

fn set(ids: &[PointId]) -> BTreeSet<PointId> {
    ids.iter().copied().collect()
}

fn cond(key: &str, op: FilterOp, value: Option<Value>) -> Filter {
    Filter::Condition(FieldCondition {
        key: key.to_string(),
        op,
        value,
    })
}

fn include_ids(set: CandidateSet) -> BTreeSet<PointId> {
    match set {
        CandidateSet::Include(ids) => ids,
        CandidateSet::Exclude(_) => panic!("expected Include"),
    }
}

fn registry_with_age() -> PayloadIndexRegistry {
    let mut r = PayloadIndexRegistry::new();
    r.create_index("age", FieldType::Integer).unwrap();
    r
}

#[test]
fn field_type_parse_and_as_str() {
    for (s, t) in [
        ("keyword", FieldType::Keyword),
        ("integer", FieldType::Integer),
        ("float", FieldType::Float),
        ("bool", FieldType::Bool),
    ] {
        assert_eq!(FieldType::parse(s), Some(t));
        assert_eq!(FieldType::parse(&s.to_uppercase()), Some(t));
        assert_eq!(t.as_str(), s);
    }
    assert_eq!(FieldType::parse("nope"), None);
}

#[test]
fn field_type_key_is_strict_about_numeric_types() {
    assert_eq!(FieldType::Integer.key(&json!(42)), Some(IndexKey::Int(42)));
    assert_eq!(FieldType::Integer.key(&json!(-5)), Some(IndexKey::Int(-5)));
    assert_eq!(
        FieldType::Integer.key(&json!(u64::MAX)),
        Some(IndexKey::Uint(u64::MAX))
    );
    assert_eq!(FieldType::Integer.key(&json!(42.0)), None);

    assert_eq!(
        FieldType::Float.key(&json!(42.0)),
        Some(IndexKey::Float(FloatKey(42.0)))
    );
    assert_eq!(FieldType::Float.key(&json!(42)), None);

    assert_eq!(
        FieldType::Keyword.key(&json!("abc")),
        Some(IndexKey::Str("abc".into()))
    );
    assert_eq!(
        FieldType::Bool.key(&json!(true)),
        Some(IndexKey::Bool(true))
    );
    assert_eq!(FieldType::Keyword.key(&json!(1)), None);
}

#[test]
fn keys_flattens_arrays_and_ignores_wrong_types() {
    let keys = FieldType::Integer.keys(&json!([1, "x", 2.5, 3]));
    assert_eq!(keys, BTreeSet::from([IndexKey::Int(1), IndexKey::Int(3)]));
    assert!(FieldType::Integer.keys(&json!([])).is_empty());
    assert_eq!(
        FieldType::Keyword.keys(&json!(["a", 1, "b"])),
        BTreeSet::from([IndexKey::Str("a".into()), IndexKey::Str("b".into())])
    );
}

#[test]
fn payload_index_insert_duplicate_is_idempotent_and_delete_removes() {
    let mut index = PayloadIndex::new("age", FieldType::Integer);
    let a = id();
    let b = id();

    index.insert(a, &meta(json!({"age": 10})));
    index.insert(a, &meta(json!({"age": 10}))); // duplicate
    index.insert(b, &meta(json!({"age": [10, 20]})));

    assert_eq!(index.total_nodes(), 2);
    assert_eq!(index.map().get(&IndexKey::Int(10)).unwrap().len(), 2);
    assert!(index.map().get(&IndexKey::Int(20)).unwrap().contains(&b));

    index.delete(a, &meta(json!({"age": 10})));
    assert!(!index.all_elem_set().contains(&a));
    assert!(!index.map().get(&IndexKey::Int(10)).unwrap().contains(&a));

    index.delete(b, &meta(json!({"age": [10, 20]})));
    assert!(index.is_empty());
    assert!(index.map().is_empty());
}

#[test]
fn registry_create_drop_and_list() {
    let mut r = PayloadIndexRegistry::new();
    assert!(r.is_empty());
    r.create_index("b", FieldType::Integer).unwrap();
    r.create_index("a", FieldType::Keyword).unwrap();
    assert!(matches!(
        r.create_index("a", FieldType::Bool),
        Err(PayloadIndexError::AlreadyExists(f)) if f == "a"
    ));
    assert_eq!(r.fields(), vec!["a", "b"]);
    assert!(r.has_index("a"));
    assert_eq!(r.get("b").map(|i| i.schema()), Some(FieldType::Integer));
    r.drop_index("a").unwrap();
    assert!(!r.has_index("a"));
    assert!(matches!(
        r.drop_index("a"),
        Err(PayloadIndexError::NotFound(_))
    ));
}

#[test]
fn registry_insert_and_delete_fan_out() {
    let mut r = PayloadIndexRegistry::new();
    r.create_index("age", FieldType::Integer).unwrap();
    r.create_index("name", FieldType::Keyword).unwrap();
    let a = id();
    let m = meta(json!({"age": 10, "name": "x"}));
    r.insert(a, &m);
    for field in ["age", "name"] {
        assert!(r.get(field).unwrap().all_elem_set().contains(&a));
    }
    r.delete(a, &m);
    for field in ["age", "name"] {
        assert!(r.get(field).unwrap().is_empty());
    }
}

#[test]
fn eval_eq_neq_ordered_in() {
    let mut r = registry_with_age();
    let (a, b, c, d) = (id(), id(), id(), id());
    r.insert(a, &meta(json!({"age": 10})));
    r.insert(b, &meta(json!({"age": 20})));
    r.insert(c, &meta(json!({"age": [20, 30]})));
    r.insert(d, &meta(json!({"other": 1})));

    let eq = |v: Value| r.eval(&cond("age", FilterOp::Eq, Some(v))).unwrap();
    assert_eq!(include_ids(eq(json!(20))), set(&[b, c]));

    let neq = r
        .eval(&cond("age", FilterOp::Neq, Some(json!(20))))
        .unwrap();
    assert_eq!(include_ids(neq), set(&[a]));

    let lt = r.eval(&cond("age", FilterOp::Lt, Some(json!(20)))).unwrap();
    assert_eq!(include_ids(lt), set(&[a]));
    let leq = r
        .eval(&cond("age", FilterOp::Leq, Some(json!(20))))
        .unwrap();
    assert_eq!(include_ids(leq), set(&[a, b, c]));
    let gt = r.eval(&cond("age", FilterOp::Gt, Some(json!(20)))).unwrap();
    assert_eq!(include_ids(gt), set(&[c]));
    let gteq = r
        .eval(&cond("age", FilterOp::Gteq, Some(json!(20))))
        .unwrap();
    assert_eq!(include_ids(gteq), set(&[b, c]));

    let inn = r
        .eval(&cond("age", FilterOp::In, Some(json!([10, 30]))))
        .unwrap();
    assert_eq!(include_ids(inn), set(&[a, c]));

    // wrong-typed query / unindexed field -> None (falls back to postfilter)
    assert!(
        r.eval(&cond("age", FilterOp::Eq, Some(json!(20.0))))
            .is_none()
    );
    assert!(
        r.eval(&cond("other", FilterOp::Eq, Some(json!(1))))
            .is_none()
    );
}

#[test]
fn eval_exists_and_not_exists() {
    let mut r = registry_with_age();
    let a = id();
    r.insert(a, &meta(json!({"age": 10})));

    let exists = r.eval(&cond("age", FilterOp::Exists, None)).unwrap();
    assert_eq!(include_ids(exists), set(&[a]));

    match r.eval(&cond("age", FilterOp::NotExists, None)).unwrap() {
        CandidateSet::Exclude(ids) => assert_eq!(ids, set(&[a])),
        other => panic!("expected Exclude, got {other:?}"),
    }
}

#[test]
fn eval_not_produces_exclude_and_double_negation() {
    let mut r = registry_with_age();
    let (a, b) = (id(), id());
    r.insert(a, &meta(json!({"age": 10})));
    r.insert(b, &meta(json!({"age": 20})));

    let not_ten = Filter::Not(Box::new(cond("age", FilterOp::Eq, Some(json!(10)))));
    match r.eval(&not_ten).unwrap() {
        CandidateSet::Exclude(ids) => assert_eq!(ids, set(&[a])),
        other => panic!("expected Exclude, got {other:?}"),
    }

    let not_not = Filter::Not(Box::new(not_ten));
    assert_eq!(include_ids(r.eval(&not_not).unwrap()), set(&[a]));
}

#[test]
fn payload_registry_serialize_roundtrip() {
    let mut r = PayloadIndexRegistry::new();
    r.create_index("age", FieldType::Integer).unwrap();
    r.create_index("name", FieldType::Keyword).unwrap();
    let (a, b) = (id(), id());
    r.insert(a, &meta(json!({"age": 10, "name": "x"})));
    r.insert(b, &meta(json!({"age": 20, "name": "y"})));

    let snap = r.serialize_payload().unwrap();
    assert_eq!(snap.magic, PAYLOAD_MAGIC_BYTES);
    assert_eq!(snap.version, PAYLOAD_FORMAT_VER);

    let restored = PayloadIndexRegistry::deserialize_payload(&snap).unwrap();
    assert_eq!(restored.fields(), r.fields());
    for field in r.fields() {
        let orig = r.get(field).unwrap();
        let back = restored.get(field).unwrap();
        assert_eq!(back.schema(), orig.schema());
        assert_eq!(back.map(), orig.map());
        assert_eq!(back.all_elem_set(), orig.all_elem_set());
    }
}

#[test]
fn payload_deserialize_rejects_bad_magic_and_version() {
    let snap = PayloadIndexRegistry::new().serialize_payload().unwrap();

    let bad_magic = PayloadSnapshot {
        magic: [9, 9, 9, 9],
        version: snap.version,
        bytes: snap.bytes.clone(),
    };
    assert!(PayloadIndexRegistry::deserialize_payload(&bad_magic).is_err());

    let bad_version = PayloadSnapshot {
        magic: snap.magic,
        version: PAYLOAD_FORMAT_VER.wrapping_add(1),
        bytes: snap.bytes.clone(),
    };
    assert!(PayloadIndexRegistry::deserialize_payload(&bad_version).is_err());
}
