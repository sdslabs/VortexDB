use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::{cmp::Ordering, collections::BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldType {
    Keyword,
    Integer,
    Float,
    Bool,
}

impl FieldType {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "keyword" => Some(Self::Keyword),
            "integer" => Some(Self::Integer),
            "float" => Some(Self::Float),
            "bool" => Some(Self::Bool),
            _ => None,
        }
    }

    pub fn key(self, value: &Json) -> Option<IndexKey> {
        match (self, value) {
            (Self::Keyword, Json::String(s)) => Some(IndexKey::Str(s.clone())),
            (Self::Bool, Json::Bool(b)) => Some(IndexKey::Bool(*b)),
            (Self::Integer, Json::Number(n)) => match n.as_i64() {
                Some(i) => Some(IndexKey::Int(i)),
                None => n.as_u64().map(IndexKey::Uint),
            },
            (Self::Float, Json::Number(n)) => {
                if n.is_f64() {
                    n.as_f64().map(|f| IndexKey::Float(FloatKey(f)))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn keys(self, value: &Json) -> BTreeSet<IndexKey> {
        match value {
            Json::Array(items) => items.iter().filter_map(|v| self.key(v)).collect(),
            other => self.key(other).into_iter().collect(),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keyword => "keyword",
            Self::Integer => "integer",
            Self::Float => "float",
            Self::Bool => "bool",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct FloatKey(pub f64);

impl PartialEq for FloatKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.total_cmp(&other.0) == Ordering::Equal
    }
}
impl Eq for FloatKey {}
impl PartialOrd for FloatKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for FloatKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum IndexKey {
    Bool(bool),
    Int(i64),
    Uint(u64),
    Str(String),
    Float(FloatKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadIndexError {
    AlreadyExists(String),
    NotFound(String),
    UnknownFieldType(String),
}

impl std::fmt::Display for PayloadIndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyExists(field) => write!(f, "index for field '{field}' already exists"),
            Self::UnknownFieldType(ty) => write!(f, "unknown field type '{ty}'"),
            Self::NotFound(field) => write!(f, "no index for field '{field}'"),
        }
    }
}
impl std::error::Error for PayloadIndexError {}
