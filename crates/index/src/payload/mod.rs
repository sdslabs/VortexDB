pub mod constants;
pub mod eval;
pub mod index;
mod serialize;
pub mod types;

#[cfg(test)]
mod tests;

pub use constants::{PAYLOAD_FORMAT_VER, PAYLOAD_MAGIC_BYTES};
pub use eval::CandidateSet;
pub use index::{PayloadIndex, PayloadIndexRegistry};
pub use serialize::{PayloadSnapshot, SerializablePayloadIndex};
pub use types::{FieldType, FloatKey, IndexKey, PayloadIndexError};
