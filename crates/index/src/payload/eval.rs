use super::index::PayloadIndexRegistry;
use super::types::IndexKey;

use defs::{FieldCondition, Filter, FilterOp, PointId};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{self, Excluded, Included, Unbounded};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateSet {
    Include(BTreeSet<PointId>),
    Exclude(BTreeSet<PointId>),
}

// to avoid dealing with constant subtraction from universal set at every NOT we use dual def of set include, exclude
impl CandidateSet {
    fn _polarity(&self) -> bool {
        matches!(self, CandidateSet::Exclude(_))
    }

    pub fn ids(&self) -> &BTreeSet<PointId> {
        match self {
            CandidateSet::Include(ids) | CandidateSet::Exclude(ids) => ids,
        }
    }

    pub fn allows(&self, id: PointId) -> bool {
        match self {
            CandidateSet::Include(ids) => ids.contains(&id),
            CandidateSet::Exclude(ids) => !ids.contains(&id),
        }
    }

    pub fn len_hint(&self, universe_size: usize) -> usize {
        match self {
            CandidateSet::Include(ids) => ids.len(),
            CandidateSet::Exclude(ids) => universe_size.saturating_sub(ids.len()),
        }
    }

    pub fn into_include(self, universe: &BTreeSet<PointId>) -> BTreeSet<PointId> {
        match self {
            CandidateSet::Include(ids) => ids,
            CandidateSet::Exclude(ids) => universe.difference(&ids).copied().collect(),
        }
    }

    fn and(self, other: Self) -> Self {
        use CandidateSet::{Exclude, Include};
        match (self, other) {
            (Include(a), Include(b)) => Include(&a & &b),
            (Include(a), Exclude(b)) => Include(&a - &b),
            (Exclude(a), Include(b)) => Include(&b - &a),
            (Exclude(a), Exclude(b)) => Exclude(&a | &b),
        }
    }

    fn or(self, other: Self) -> Self {
        use CandidateSet::{Exclude, Include};
        match (self, other) {
            (Include(a), Include(b)) => Include(&a | &b),
            (Include(a), Exclude(b)) => Exclude(&b - &a),
            (Exclude(a), Include(b)) => Exclude(&a - &b),
            (Exclude(a), Exclude(b)) => Exclude(&a & &b),
        }
    }

    fn xor(self, other: Self) -> Self {
        use CandidateSet::{Exclude, Include};
        match (self, other) {
            (Include(a), Include(b)) => Include(&a ^ &b),
            (Exclude(a), Exclude(b)) => Include(&a ^ &b),
            (Include(a), Exclude(b)) => Exclude(&a ^ &b),
            (Exclude(a), Include(b)) => Exclude(&a ^ &b),
        }
    }

    fn negate(self) -> Self {
        match self {
            CandidateSet::Include(ids) => CandidateSet::Exclude(ids),
            CandidateSet::Exclude(ids) => CandidateSet::Include(ids),
        }
    }
}

impl PayloadIndexRegistry {
    pub fn eval(&self, filter: &Filter) -> Option<CandidateSet> {
        match filter {
            Filter::Condition(condition) => self.eval_condition(condition),
            Filter::And(filters) => {
                let mut iter = filters.iter();
                let mut acc = self.eval(iter.next()?)?;
                for filter in iter {
                    acc = acc.and(self.eval(filter)?);
                }
                Some(acc)
            }
            Filter::Or(filters) => {
                let mut iter = filters.iter();
                let mut acc = self.eval(iter.next()?)?;
                for filter in iter {
                    acc = acc.or(self.eval(filter)?);
                }
                Some(acc)
            }
            Filter::Xor(filters) => {
                let mut iter = filters.iter();
                let mut acc = self.eval(iter.next()?)?;
                for filter in iter {
                    acc = acc.xor(self.eval(filter)?);
                }
                Some(acc)
            }
            Filter::Not(inner) => Some(self.eval(inner)?.negate()),
        }
    }

    fn eval_condition(&self, condition: &FieldCondition) -> Option<CandidateSet> {
        let index = self.get(&condition.key)?;
        let schema = index.schema();

        match &condition.op {
            FilterOp::Exists => return Some(CandidateSet::Include(index.all_elem_set().clone())),
            FilterOp::NotExists => {
                return Some(CandidateSet::Exclude(index.all_elem_set().clone()));
            }
            FilterOp::In => {
                let items = condition.value.as_ref()?.as_array()?;
                let mut ids = BTreeSet::new();
                for item in items {
                    if let Some(key) = schema.key(item)
                        && let Some(bucket) = index.map().get(&key)
                    {
                        ids.extend(bucket.iter().copied());
                    }
                }
                return Some(CandidateSet::Include(ids));
            }
            _ => {}
        }
        let key = schema.key(condition.value.as_ref()?)?;
        let map = index.map();

        Some(match &condition.op {
            FilterOp::Eq => CandidateSet::Include(map.get(&key).cloned().unwrap_or_default()),
            FilterOp::Neq => {
                let eq = map.get(&key).cloned().unwrap_or_default();
                CandidateSet::Include(index.all_elem_set() - &eq)
            }
            FilterOp::Lt => CandidateSet::Include(range_ids(map, Unbounded, Excluded(key))),
            FilterOp::Leq => CandidateSet::Include(range_ids(map, Unbounded, Included(key))),
            FilterOp::Gt => CandidateSet::Include(range_ids(map, Excluded(key), Unbounded)),
            FilterOp::Gteq => CandidateSet::Include(range_ids(map, Included(key), Unbounded)),
            FilterOp::Exists | FilterOp::NotExists | FilterOp::In => return None,
        })
    }

    pub fn missing_index_field(&self, filter: &Filter) -> Option<String> {
        match filter {
            Filter::Condition(condition) => {
                (!self.has_index(&condition.key)).then(|| condition.key.clone())
            }
            Filter::And(filters) | Filter::Or(filters) | Filter::Xor(filters) => {
                filters.iter().find_map(|f| self.missing_index_field(f))
            }
            Filter::Not(inner) => self.missing_index_field(inner),
        }
    }
}

fn range_ids(
    map: &BTreeMap<IndexKey, BTreeSet<PointId>>,
    lower: Bound<IndexKey>,
    upper: Bound<IndexKey>,
) -> BTreeSet<PointId> {
    let mut out = BTreeSet::new();
    for bucket in map.range((lower, upper)).map(|(_, ids)| ids) {
        out.extend(bucket.iter().copied());
    }
    out
}
