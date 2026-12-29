use defs::{Dimension, PointId};
use snafu::prelude::*;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum ApiError {
    #[snafu(display("Vector dimension mismatch: expected {expected}, got {got}"))]
    DimensionMismatch { expected: Dimension, got: Dimension },

    #[snafu(display("Failed to acquire lock on vector index"))]
    LockError,

    #[snafu(display("Storage error: {source}"))]
    Storage {
        source: storage::error::StorageError,
    },

    #[snafu(display("Index error: {source}"))]
    Index { source: index::error::IndexError },

    #[snafu(display("Failed to create index for field '{field}' : {message}"))]
    IndexCreation { field: String, message: String },

    #[snafu(display("Failed to drop index for field '{field}' : {message}"))]
    IndexDrop { field: String, message: String },

    #[snafu(display("Point {id} not found"))]
    PointNotFound { id: PointId },

    #[snafu(display("Invalid search limit: {limit}"))]
    InvalidSearchLimit { limit: usize },

    #[snafu(display("Failed to initialize database: {reason}"))]
    InitializationFailed { reason: String },

    #[snafu(display(
        "Index for payload field '{field}' does not exist. Create an index for this field or use Post filtering (filter_mode = Post)."
    ))]
    MissingPayloadIndex { field: String },
}

pub type Result<T, E = ApiError> = std::result::Result<T, E>;

// Automatic conversion from StorageError to ApiError
impl From<storage::error::StorageError> for ApiError {
    fn from(source: storage::error::StorageError) -> Self {
        ApiError::Storage { source }
    }
}

// Automatic conversion from IndexError to ApiError
impl From<index::error::IndexError> for ApiError {
    fn from(source: index::error::IndexError) -> Self {
        ApiError::Index { source }
    }
}
