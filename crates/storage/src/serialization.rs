use crate::error::StorageError;
use defs::{ContentType, DenseVector, Payload, Point, PointId};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct StoredPoint {
    pub id: PointId,
    pub vector: Option<DenseVector>,
    pub payload: Option<StoredPayload>,
}

#[derive(Serialize, Deserialize)]
pub struct StoredPayload {
    pub content_type: ContentType,
    pub content: String,
    pub metadata: Vec<u8>,
}

impl StoredPoint {
    pub fn from_point(point: Point) -> Result<Self, StorageError> {
        let Point {
            id,
            vector,
            payload,
        } = point;
        let payload = payload
            .map(|pl| {
                Ok(StoredPayload {
                    content_type: pl.content_type,
                    content: pl.content,
                    metadata: rmp_serde::to_vec(&pl.metadata)
                        .map_err(|source| StorageError::MetadataSerialization { id, source })?,
                })
            })
            .transpose()?;
        Ok(Self {
            id,
            vector,
            payload,
        })
    }

    pub fn into_point(self) -> Result<Point, StorageError> {
        let StoredPoint {
            id,
            vector,
            payload,
            ..
        } = self;
        let payload = payload
            .map(|pl| {
                Ok(Payload {
                    content_type: pl.content_type,
                    content: pl.content,
                    metadata: rmp_serde::from_slice(&pl.metadata)
                        .map_err(|source| StorageError::MetadataDeserialization { id, source })?,
                })
            })
            .transpose()?;
        Ok(Point {
            id,
            vector,
            payload,
        })
    }

    pub fn into_vector(self) -> Option<DenseVector> {
        self.vector
    }
}
