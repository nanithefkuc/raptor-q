//! The RFC 6330 object-delivery layer: OTI geometry in, packets out, and
//! back to exactly `F` octets.

pub(crate) mod decoder;
pub(crate) mod encoder;

pub use decoder::{ObjectDecodeError, ObjectDecoder};
pub use encoder::{ObjectEncodeError, ObjectEncoder};
