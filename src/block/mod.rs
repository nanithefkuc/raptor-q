//! The algebraic block codec: one source block in, encoding symbols out,
//! and back.

pub(crate) mod decoder;
pub(crate) mod encoder;

pub use decoder::{DecodeStatus, SourceBlockDecoder};
pub use encoder::{EncodingPlan, SourceBlockEncoder};
